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
use tycho_types::cell::{Cell, CellBuilder, CellFamily, CellSlice, HashBytes};
use tycho_types::models::{
    CurrencyCollection, ExtInMsgInfo, IntAddr, IntMsgInfo, MsgInfo, OwnedMessage, StdAddr,
};
use tycho_types::num::Tokens;
use tycho_vm::{
    DumpOutput, DumpResult, GasParams, NoLibraries, OwnedCellSlice, RcStackValue, SafeRc,
    SmcInfoBase, VmState, VmVersion,
};

/// The TVM version both the recorder's VM and the oracle's node VM run
/// under: the newest tycho-vm implements (the node's own default config is
/// newer, so the oracle lowers it to this one).
pub const TVM_VERSION: u32 = 12;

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
    /// An inbound message for an entry point. When set, the stack is the
    /// one the node gives `recv_internal` / `recv_external` (`args` must be
    /// empty) and `method_id` must be 0 (internal) or -1 (external).
    pub inbound: Option<Inbound>,
}

/// An inbound message handed to a contract's entry point.
///
/// The stack carries the message as a transaction would (balance, message
/// value, the whole message cell, its body). The inbound-message parameters
/// in `c7` (`INMSG_VALUE`, `INMSG_SRC`, ...) are those of a get-method run —
/// all zero, source `addr_none` — because that is what the oracle's node
/// emulator sets for a get-method call; a full transaction is not emulated.
#[derive(Debug, Clone)]
pub struct Inbound {
    /// External (`recv_external`, selector -1) rather than internal.
    pub external: bool,
    /// The message value in nanotons (internal messages only).
    pub value: u128,
    pub body: Cell,
}

impl Inbound {
    /// The message cell: an internal message from `addr_std 0:00..00` with
    /// bounce set, or an external inbound message, addressed to `dst`.
    pub fn message_cell(&self, dst: &IntAddr) -> Result<Cell> {
        let info = if self.external {
            MsgInfo::ExtIn(ExtInMsgInfo {
                src: None,
                dst: dst.clone(),
                import_fee: Tokens::ZERO,
            })
        } else {
            MsgInfo::Int(IntMsgInfo {
                ihr_disabled: true,
                bounce: true,
                bounced: false,
                src: StdAddr::default().into(),
                dst: dst.clone(),
                value: CurrencyCollection::new(self.value),
                extra_flags: Default::default(),
                fwd_fee: Tokens::ZERO,
                created_lt: 0,
                created_at: 0,
            })
        };
        CellBuilder::build_from(OwnedMessage {
            info,
            init: None,
            body: self.body.clone().into(),
            layout: None,
        })
        .map_err(|e| eyre!("cannot build the inbound message: {e}"))
    }
}

/// A cell holding the bytes `hex` spells (an empty cell for `""`).
pub fn cell_from_hex(hex_bytes: &str) -> Result<Cell> {
    let bytes = hex::decode(hex_bytes.trim())
        .map_err(|e| eyre!("not a hex byte string: `{hex_bytes}`: {e}"))?;
    if bytes.len() > 127 {
        return Err(eyre!(
            "a message body of more than 127 bytes does not fit one cell"
        ));
    }
    let mut b = CellBuilder::new();
    b.store_raw(&bytes, (bytes.len() * 8) as u16)
        .and_then(|_| b.build())
        .map_err(|e| eyre!("cannot build the message body: {e}"))
}

/// One item of the initial stack, as both tycho-vm and the oracle see it.
#[derive(Debug, Clone)]
pub enum StackArg {
    Int(BigInt),
    Cell(Cell),
    /// A slice over the whole cell.
    Slice(Cell),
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
            inbound: None,
        }
    }

    /// A call of an entry point with an inbound message: `recv_internal`
    /// (method 0) or, for an external message, `recv_external` (method -1).
    pub fn with_inbound(code: Cell, inbound: Inbound) -> Self {
        let method_id = if inbound.external { -1 } else { 0 };
        Self {
            inbound: Some(inbound),
            ..Self::new(code, method_id, Vec::new())
        }
    }

    pub fn account_addr(&self) -> IntAddr {
        IntAddr::Std(StdAddr::new(0, HashBytes(self.address)))
    }

    /// The stack the call starts with, bottom first, method id last.
    pub fn initial_stack(&self) -> Result<Vec<StackArg>> {
        let mut stack = Vec::new();
        match &self.inbound {
            Some(inbound) => {
                if !self.args.is_empty() {
                    return Err(eyre!(
                        "an entry point takes the inbound message, not arguments"
                    ));
                }
                let expected = if inbound.external { -1 } else { 0 };
                if self.method_id != expected {
                    return Err(eyre!(
                        "an {} message goes to method {expected}, not {}",
                        if inbound.external {
                            "external"
                        } else {
                            "internal"
                        },
                        self.method_id
                    ));
                }
                let value = if inbound.external { 0 } else { inbound.value };
                stack.push(StackArg::Int(BigInt::from(self.balance)));
                stack.push(StackArg::Int(BigInt::from(value)));
                stack.push(StackArg::Cell(inbound.message_cell(&self.account_addr())?));
                stack.push(StackArg::Slice(inbound.body.clone()));
            }
            None => stack.extend(self.args.iter().cloned().map(StackArg::Int)),
        }
        stack.push(StackArg::Int(BigInt::from(self.method_id)));
        Ok(stack)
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
    /// Whether it ended the run (nothing caught it).
    pub ended_run: bool,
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
    /// The run ended normally but its c4/c5 could not be committed, so it
    /// ended with a cell overflow instead.
    pub commit_failed: bool,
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
    let stack: Vec<RcStackValue> = params
        .initial_stack()?
        .into_iter()
        .map(|item| match item {
            StackArg::Int(i) => SafeRc::new_dyn_value(i),
            StackArg::Cell(c) => SafeRc::new_dyn_value(c),
            StackArg::Slice(c) => SafeRc::new_dyn_value(OwnedCellSlice::new_allow_exotic(c)),
        })
        .collect();

    let addr = params.account_addr();
    let smc_info = SmcInfoBase::new()
        .with_now(params.unix_time)
        .with_block_lt(0)
        .with_tx_lt(0)
        .with_raw_rand_seed(HashBytes::ZERO)
        .with_account_balance(CurrencyCollection::new(params.balance))
        .with_account_addr(addr)
        .require_ton_v4()
        .with_code(params.code.clone())
        // The node's get-method context: the TVM v11 layout of c7, with the
        // empty inbound-message parameters a get-method call has.
        .require_ton_v6()
        .require_ton_v11();

    let mut vm = VmState::builder()
        .with_code(params.code.clone())
        .with_data(params.data.clone())
        .with_stack(stack)
        .with_init_selector(false)
        .with_smc_info(smc_info)
        .with_version(VmVersion::Ton(TVM_VERSION))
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
        let mut while_handling = None;
        res = match vm.step() {
            Ok(r) => {
                if is_throw && r != 0 {
                    // An explicit THROW* that nothing caught: the run ends
                    // with its code.
                    raised = Some(!r);
                } else if is_throw && c2_ptr(&vm) != c2_before {
                    // An explicit THROW* that a handler caught: the VM put
                    // [arg, code] on the stack and jumped to the handler.
                    raised = vm
                        .stack
                        .items
                        .last()
                        .and_then(|v| v.as_int())
                        .and_then(|i| i32::try_from(i).ok());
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
                    // A second exception while jumping to the handler (a
                    // double exception) ends the run. The node's VM ends it
                    // with the second exception's code; tycho-vm's own run
                    // loop returns the first's. The node is the reference.
                    Err(second) => {
                        let second = second.as_exception();
                        while_handling = Some(second as i32);
                        second.as_exit_code()
                    }
                }
            }
        };
        if let Some(code) = raised {
            let ex = RaisedException {
                step: index,
                code,
                ended_run: res != 0 && while_handling.is_none(),
            };
            observer.on_exception(&ex);
            exceptions.push(ex);
        }
        if let Some(code) = while_handling {
            let ex = RaisedException {
                step: index,
                code,
                ended_run: true,
            };
            observer.on_exception(&ex);
            exceptions.push(ex);
        }
        index += 1;
    }

    let commit_failed = res | 1 == -1 && !vm.try_commit();
    if commit_failed {
        // As tycho-vm's own run loop does: a run whose c4/c5 cannot be
        // committed ends with a cell overflow and a stack of one zero.
        vm.stack = tycho_vm::SafeRc::new(tycho_vm::Stack {
            items: vec![tycho_vm::Stack::make_zero()],
        });
        res = tycho_vm::VmException::CellOverflow.as_exit_code();
    }

    Ok(Execution {
        exit_code: !res,
        gas_used: vm.gas.consumed(),
        steps: index,
        final_stack: vm.stack.items.clone(),
        exceptions,
        commit_failed,
        committed_data: vm.committed_state.as_ref().map(|s| s.c4.clone()),
    })
}
