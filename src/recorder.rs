//! Recording a Tolk program: compile it, execute it on tycho-vm while
//! observing every step, and write the trace of that execution.
//!
//! The output format is fixed to CTFS — see `Recorder-CLI-Conventions.md` §4
//! in `codetracer-specs`. Use `ct print` (from `codetracer-trace-format-nim`)
//! for a human-readable rendering of the produced bundle.

use std::path::Path;

use codetracer_trace_types::{Line, NONE_VALUE};
use codetracer_trace_writer_nim::{create_trace_writer, TraceEventsFileFormat};
use eyre::{eyre, Result};
use num_bigint::BigInt;

use crate::compile::{compile, CompiledTolk};
use crate::execution::{execute, CollectSteps, ExecParams, Inbound, StepObserver, VmStep};
use crate::tracer::TraceBuilder;

/// How to record a program.
#[derive(Debug, Clone)]
pub struct RecordOptions {
    /// The entry method, by name (`main` when absent, else method id 0).
    pub method: Option<String>,
    /// Integer arguments for the entry method, in declaration order.
    pub args: Vec<BigInt>,
    /// Whether the execution is observed. With `false` the program is
    /// compiled and executed exactly the same way, but no step is observed,
    /// so the trace holds no program steps: everything a trace shows comes
    /// from the observed execution.
    pub capture: bool,
    /// An inbound message for the contract's entry point
    /// (`onInternalMessage` / `onExternalMessage`). Exclusive with `method`
    /// and `args`.
    pub inbound: Option<Inbound>,
}

impl Default for RecordOptions {
    fn default() -> Self {
        Self {
            method: None,
            args: Vec::new(),
            capture: true,
            inbound: None,
        }
    }
}

/// What a recording observed.
#[derive(Debug, Clone, Default)]
pub struct RecordOutcome {
    /// The TVM exit code (0 or 1 for success).
    pub exit_code: i32,
    /// Number of steps the VM took.
    pub vm_steps: usize,
    /// Source-level steps written to the trace.
    pub trace_steps: usize,
    /// Gas the run used.
    pub gas_used: u64,
}

struct Unobserved;

impl StepObserver for Unobserved {
    fn on_step(&mut self, _step: &VmStep) {}
}

/// The method id `options` selects in `compiled`.
pub fn entry_method(compiled: &CompiledTolk, options: &RecordOptions) -> Result<i64> {
    match &options.method {
        Some(name) => match name.parse::<i64>() {
            Ok(id) => Ok(id),
            Err(_) => compiled
                .method_id(name)
                .ok_or_else(|| eyre!("the program has no method `{name}`")),
        },
        None => Ok(compiled.method_id("main").unwrap_or(0)),
    }
}

/// The execution `options` ask for on `compiled`.
pub fn exec_params(compiled: &CompiledTolk, options: &RecordOptions) -> Result<ExecParams> {
    match &options.inbound {
        Some(inbound) => {
            if options.method.is_some() || !options.args.is_empty() {
                return Err(eyre!(
                    "an inbound message goes to the contract's entry point: \
                     no method or arguments can be given with it"
                ));
            }
            Ok(ExecParams::with_inbound(
                compiled.code.clone(),
                inbound.clone(),
            ))
        }
        None => Ok(ExecParams::new(
            compiled.code.clone(),
            entry_method(compiled, options)?,
            options.args.clone(),
        )),
    }
}

/// Record a Tolk execution trace with the default options (method `main`,
/// no arguments).
pub fn record(source_path: &Path, out_dir: &Path) -> Result<()> {
    record_with(source_path, out_dir, &RecordOptions::default()).map(|_| ())
}

/// Record a Tolk execution trace into `out_dir`.
pub fn record_with(
    source_path: &Path,
    out_dir: &Path,
    options: &RecordOptions,
) -> Result<RecordOutcome> {
    let compiled = compile(source_path)?;
    let params = exec_params(&compiled, options)?;

    let mut observed = CollectSteps::default();
    let run = if options.capture {
        execute(&params, &mut observed)?
    } else {
        execute(&params, &mut Unobserved)?
    };

    std::fs::create_dir_all(out_dir)?;
    let program = compiled.entry.to_string_lossy().into_owned();
    let recorded_args: Vec<String> = options.args.iter().map(|a| a.to_string()).collect();
    let mut writer = create_trace_writer(&program, &recorded_args, TraceEventsFileFormat::Ctfs);
    writer
        .begin_writing_trace_events(&out_dir.join("trace.bin"))
        .map_err(|e| eyre!("{e}"))?;
    writer.start(&compiled.entry, Line(1));
    let summary = TraceBuilder::new(&mut *writer, &compiled.debug).build(
        &observed.steps,
        &observed.exceptions,
        &run,
    );
    // Close the <toplevel> frame `start` opened.
    writer.register_return(NONE_VALUE);
    writer
        .finish_writing_trace_events()
        .map_err(|e| eyre!("{e}"))?;
    writer
        .write_meta_dat("codetracer-ton-recorder")
        .map_err(|e| eyre!("{e}"))?;
    writer.close().map_err(|e| eyre!("{e}"))?;

    Ok(RecordOutcome {
        exit_code: run.exit_code,
        vm_steps: run.steps,
        trace_steps: summary.steps,
        gas_used: run.gas_used,
    })
}
