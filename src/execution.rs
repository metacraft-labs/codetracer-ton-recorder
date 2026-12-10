//! Executing compiled code on tycho-vm and observing every step.
//!
//! This is the capture path. `tycho-vm`'s `VmState::step` executes exactly
//! one instruction (or one implicit `JMPREF`/`RET`), so the recorder drives
//! the VM's run loop itself and hands each step to a [`StepObserver`] before
//! executing it: the code position the VM is at (the cell, the bit and
//! reference offsets, and the bounds of the continuation being executed), the
//! instruction there, the whole stack and the remaining gas. The loop is the
//! VM's own `run_inner` — step, route a failed step through
//! `throw_exception`, stop on a non-zero result, commit on a normal exit —
//! with the observation added and nothing else changed. Calls into child VMs
//! (`RUNVM`) are not supported: the VM's parent-state restoration is private,
//! and a program that reaches one stops with an error rather than a partial
//! trace.
//!
//! Nothing here knows the source language. Source locations and variables
//! are mapped from these positions by [`crate::tracer`].

use eyre::{eyre, Result};
use num_bigint::BigInt;
use tycho_types::cell::{Cell, CellFamily, CellSlice, HashBytes};
use tycho_types::models::{CurrencyCollection, IntAddr, StdAddr};
use tycho_vm::{
    DumpOutput, DumpResult, GasParams, NoLibraries, RcStackValue, SafeRc, SmcInfoBase, VmState,
};

/// The inputs of one execution: a get-method call (or entry point) on a code
/// cell, with the context the oracle reproduces exactly.
#[derive(Debug, Clone)]
pub struct ExecParams {
    pub code: Cell,
    /// Persistent storage (`c4`).
    pub data: Cell,
    pub method_id: i64,
    /// Integer arguments, pushed in order before the method id.
    pub args: Vec<BigInt>,
    pub gas_limit: u64,
    pub unix_time: u32,
    pub balance: u128,
    pub address: [u8; 32],
}

impl ExecParams {
    /// A get-method call with the recorder's fixed, reproducible context.
    pub fn new(code: Cell, method_id: i64, args: Vec<BigInt>) -> Self {
        Self {
            code,
            data: Cell::empty_cell(),
            method_id,
            args,
            gas_limit: 10_000_000,
            unix_time: 1_700_000_000,
            balance: 1_000_000_000,
            address: [0u8; 32],
        }
    }
}

/// The code position of one VM step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodePos {
    /// The cell the VM is executing.
    pub cell: Cell,
    /// Bit and reference offsets of the next instruction in `cell`.
    pub bits: u16,
    pub refs: u8,
    /// Where the current continuation's code ends in `cell`.
    pub end_bits: u16,
    pub end_refs: u8,
}

impl CodePos {
    pub fn cell_hash(&self) -> &HashBytes {
        self.cell.repr_hash()
    }
}

/// One observed VM step, taken just before the VM executes it.
#[derive(Debug, Clone)]
pub struct VmStep {
    /// 0-based step number.
    pub index: usize,
    pub pos: CodePos,
    /// The instruction at `pos`, as the VM's disassembler spells it
    /// (`implicit RET` / `implicit JMPREF` at the end of a continuation).
    pub instruction: String,
    /// The whole stack, bottom first.
    pub stack: Vec<RcStackValue>,
    pub gas_remaining: i64,
}

/// A TVM exception raised during execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaisedException {
    /// The step that raised it.
    pub step: usize,
    pub code: i32,
}

/// The result of an execution.
#[derive(Debug, Clone)]
pub struct Execution {
    /// The TVM exit code (0 or 1 for success).
    pub exit_code: i32,
    pub gas_used: u64,
    /// Number of steps the VM took.
    pub steps: usize,
    /// The stack after the run, bottom first.
    pub final_stack: Vec<RcStackValue>,
    pub exceptions: Vec<RaisedException>,
    /// Persistent storage committed by the run, if any.
    pub committed_data: Option<Cell>,
}

/// Receives every VM step as it happens.
pub trait StepObserver {
    fn on_step(&mut self, step: &VmStep);
    /// Called after a step that raised an exception.
    fn on_exception(&mut self, _exception: &RaisedException) {}
}

/// Collects every step.
#[derive(Debug, Default)]
pub struct CollectSteps {
    pub steps: Vec<VmStep>,
    pub exceptions: Vec<RaisedException>,
}

impl StepObserver for CollectSteps {
    fn on_step(&mut self, step: &VmStep) {
        self.steps.push(step.clone());
    }
    fn on_exception(&mut self, exception: &RaisedException) {
        self.exceptions.push(exception.clone());
    }
}

struct MnemonicOut(String);

impl DumpOutput for MnemonicOut {
    fn record_gas(&mut self, _gas: u64) -> DumpResult {
        Ok(())
    }
    fn record_opcode(&mut self, value: &dyn std::fmt::Display) -> DumpResult {
        self.0 = value.to_string();
        Ok(())
    }
    fn record_cell(&mut self, _value: Cell) -> DumpResult {
        Ok(())
    }
    fn record_slice(&mut self, _value: CellSlice<'_>) -> DumpResult {
        Ok(())
    }
    fn record_cont(&mut self, _cont: Cell) -> DumpResult {
        Ok(())
    }
    fn record_cont_slice(&mut self, _cont: CellSlice<'_>) -> DumpResult {
        Ok(())
    }
    fn record_dict(&mut self, _n: u16, _slice: CellSlice<'_>) -> DumpResult {
        Ok(())
    }
}

fn mnemonic(vm: &VmState<'_>) -> String {
    let range = vm.code.range();
    if range.size_bits() == 0 {
        return if range.size_refs() > 0 {
            "implicit JMPREF".into()
        } else {
            "implicit RET".into()
        };
    }
    let mut code = vm.code.apply();
    let mut out = MnemonicOut(String::new());
    match vm.cp.dispatch_dump(&mut code, &mut out) {
        Ok(()) => out.0,
        Err(_) => "<undecodable>".into(),
    }
}

fn c2_ptr(vm: &VmState<'_>) -> Option<*const ()> {
    vm.cr.c[2].as_ref().map(|c| SafeRc::as_ptr(c) as *const ())
}

/// Execute `params` on tycho-vm, reporting every step to `observer`.
pub fn execute(params: &ExecParams, observer: &mut dyn StepObserver) -> Result<Execution> {
    let mut stack: Vec<RcStackValue> = params
        .args
        .iter()
        .map(|a| SafeRc::new_dyn_value(a.clone()))
        .collect();
    stack.push(SafeRc::new_dyn_value(BigInt::from(params.method_id)));

    let addr = IntAddr::Std(StdAddr::new(0, HashBytes(params.address)));
    let smc_info = SmcInfoBase::new()
        .with_now(params.unix_time)
        .with_block_lt(0)
        .with_tx_lt(0)
        .with_raw_rand_seed(HashBytes::ZERO)
        .with_account_balance(CurrencyCollection::new(params.balance))
        .with_account_addr(addr)
        .require_ton_v4()
        .with_code(params.code.clone());

    let mut vm = VmState::builder()
        .with_code(params.code.clone())
        .with_data(params.data.clone())
        .with_stack(stack)
        .with_init_selector(false)
        .with_smc_info(smc_info)
        .with_gas(GasParams {
            max: params.gas_limit,
            limit: params.gas_limit,
            credit: 0,
            ..GasParams::getter()
        })
        .with_libraries(&NoLibraries)
        .build();

    let mut exceptions = Vec::new();
    let mut index = 0usize;
    let mut res = 0;
    while res == 0 {
        let range = vm.code.range();
        let step = VmStep {
            index,
            pos: CodePos {
                cell: vm.code.cell().clone(),
                bits: range.offset_bits(),
                refs: range.offset_refs(),
                end_bits: range.offset_bits() + range.size_bits(),
                end_refs: range.offset_refs() + range.size_refs(),
            },
            instruction: mnemonic(&vm),
            stack: vm.stack.items.clone(),
            gas_remaining: vm.gas.remaining(),
        };
        observer.on_step(&step);
        let is_throw = step.instruction.starts_with("THROW");
        let c2_before = c2_ptr(&vm);

        if vm.parent.is_some() {
            return Err(eyre!(
                "the program ran a child VM (RUNVM) at step {index}, which the recorder does not trace"
            ));
        }
        let mut raised = None;
        res = match vm.step() {
            Ok(r) => {
                if is_throw && (r != 0 || c2_ptr(&vm) != c2_before) {
                    // An explicit THROW* that fired: the VM put [arg, code] on
                    // the stack and jumped to the handler.
                    let code = vm
                        .stack
                        .items
                        .last()
                        .and_then(|v| v.as_int())
                        .and_then(|i| i32::try_from(i).ok())
                        .unwrap_or(!r);
                    raised = Some(code);
                }
                r
            }
            Err(e) if e.is_out_of_gas() => {
                raised = Some(tycho_vm::VmException::OutOfGas as i32);
                vm.steps += 1;
                vm.throw_out_of_gas()
            }
            Err(e) => {
                let exception = e.as_exception();
                raised = Some(exception as i32);
                vm.steps += 1;
                match vm.throw_exception(exception as i32) {
                    Ok(r) => r,
                    Err(e) if e.is_out_of_gas() => {
                        vm.steps += 1;
                        vm.throw_out_of_gas()
                    }
                    Err(_) => exception.as_exit_code(),
                }
            }
        };
        if let Some(code) = raised {
            let ex = RaisedException { step: index, code };
            observer.on_exception(&ex);
            exceptions.push(ex);
        }
        index += 1;
    }

    if res | 1 == -1 && !vm.try_commit() {
        return Err(eyre!(
            "the run ended normally but its c4/c5 could not be committed"
        ));
    }

    Ok(Execution {
        exit_code: !res,
        gas_used: vm.gas.consumed(),
        steps: index,
        final_stack: vm.stack.items.clone(),
        exceptions,
        committed_data: vm.committed_state.as_ref().map(|s| s.c4.clone()),
    })
}
