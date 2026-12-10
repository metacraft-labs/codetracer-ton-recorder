//! CLI entry point for the CodeTracer Tolk/TON recorder.
//!
//! Supports the `record`, `check`, `trace-sandbox`, and `replay`
//! subcommands. `record`, `trace-sandbox` and `replay` each take a Tolk
//! source / sandbox log / on-chain transaction, produce a CodeTracer trace,
//! and write it to `--out-dir`; `check` runs the differential oracle.
//!
//! # Usage
//!
//! ```text
//! codetracer-ton-recorder record <tolk-file> [--arg N]... --out-dir <output-dir>
//! codetracer-ton-recorder check <tolk-file> [--arg N]...
//! codetracer-ton-recorder trace-sandbox --vm-log <log> --out-dir <output-dir>
//! codetracer-ton-recorder replay --tx-hash <hash> --address <addr> --out-dir <output-dir>
//! ```
//!
//! The recorder always writes traces in the canonical CodeTracer
//! multi-stream CTFS format (see `Recorder-CLI-Conventions.md` §4 in
//! `codetracer-specs`).  No `--format` flag is exposed: human-readable
//! conversion is handled out-of-band by `ct print` (shipped with
//! `codetracer-trace-format-nim`).
//!
//! # Environment variables
//!
//! * `CODETRACER_TON_RECORDER_OUT_DIR` — fallback for `--out-dir` when the
//!   flag is not given. The CLI flag always wins.
//! * `CODETRACER_TON_RECORDER_DISABLED` — set to `1` or `true` to skip
//!   recording entirely. The recorder still validates its inputs (where
//!   applicable) and propagates a clean exit code.
//! * `CODETRACER_TON_RECORDER_LOG_LEVEL` — recorder log verbosity
//!   (advisory; the TON recorder currently logs to stderr unconditionally).

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use eyre::{Context, Result};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Environment variable used as a fallback for `--out-dir` when the CLI
/// flag is omitted.  Convention: see `Recorder-CLI-Conventions.md` §5.
const ENV_OUT_DIR: &str = "CODETRACER_TON_RECORDER_OUT_DIR";

/// Environment variable that, when set to `1`/`true`, disables tracing
/// entirely — the recorder runs as a transparent pass-through.
const ENV_DISABLED: &str = "CODETRACER_TON_RECORDER_DISABLED";

/// Default output directory used when neither `--out-dir` nor
/// `CODETRACER_TON_RECORDER_OUT_DIR` is set.
const DEFAULT_OUT_DIR: &str = "./ct-traces/";

// ---------------------------------------------------------------------------
// CLI definition
// ---------------------------------------------------------------------------

/// CodeTracer Tolk/TON recorder — record Tolk program execution traces.
///
/// Traces are always written in the canonical CTFS multi-stream format.
/// To convert a recorded `.ct` bundle to JSON / text for inspection, use
/// `ct print` from `codetracer-trace-format-nim`.
#[derive(Debug, Parser)]
#[command(
    name = "codetracer-ton-recorder",
    version,
    about = "Record Tolk/TON program execution traces for CodeTracer (CTFS-only). \
             Use `ct print` from codetracer-trace-format-nim for human-readable conversion.",
    long_about = "Record Tolk/TON program execution traces for CodeTracer.\n\
                  \n\
                  Output is always written in the canonical CodeTracer CTFS\n\
                  multi-stream format. Use `ct print` (shipped with the\n\
                  codetracer-trace-format-nim sibling) to convert a recorded\n\
                  `.ct` bundle to JSON or other human-readable forms.\n\
                  \n\
                  Environment variables:\n\
                    CODETRACER_TON_RECORDER_OUT_DIR    fallback for --out-dir\n\
                    CODETRACER_TON_RECORDER_DISABLED   set to 1/true to skip recording\n\
                    CODETRACER_TON_RECORDER_LOG_LEVEL  log verbosity (advisory)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Record execution of a Tolk program.
    ///
    /// Compiles the given .tolk file with the Tolk compiler, executes the
    /// compiled code on the TVM (tycho-vm) while observing every step, and
    /// writes the trace of that execution as a CTFS bundle to `--out-dir`.
    Record(RecordArgs),

    /// Parse @ton/sandbox vm_logs_full output into an instruction listing.
    ///
    /// Not a source-level trace: the log carries no source positions, so
    /// step N is placed on line N of the given file, one step per logged
    /// instruction, with the top of the stack as `tos`.
    TraceSandbox(TraceSandboxArgs),

    /// Replay an on-chain TON transaction (not implemented).
    ///
    /// Fetching a transaction from a Liteserver is not implemented, so this
    /// always fails without writing a trace.
    Replay(ReplayArgs),

    /// Check a Tolk program's execution against the TON node's own VM.
    ///
    /// Compiles the program, executes it on tycho-vm (the recorder's
    /// capture path) and on the node's emulator from @ton/sandbox, and
    /// compares the two step by step: code position, stack, gas, then step
    /// count, exit code and gas used. Exits non-zero on any disagreement.
    Check(CheckArgs),

    /// Print version information.
    Version,
}

#[derive(Debug, clap::Args)]
struct RecordArgs {
    /// Path to the Tolk source (.tolk) file.
    program: PathBuf,

    #[command(flatten)]
    call: CallArgs,

    /// Directory where the trace files will be written.
    ///
    /// The directory will be created if it does not exist.  Falls back to
    /// the `CODETRACER_TON_RECORDER_OUT_DIR` environment variable when
    /// the flag is omitted.
    #[arg(short = 'o', long)]
    out_dir: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
struct CheckArgs {
    /// Path to the Tolk source (.tolk) file.
    program: PathBuf,

    #[command(flatten)]
    call: CallArgs,

    /// Print every step of both runs (instruction, position, stack).
    #[arg(long)]
    steps: bool,
}

/// What to run: a method with integer arguments, or the contract's entry
/// point with an inbound message.
#[derive(Debug, clap::Args)]
struct CallArgs {
    /// The method to run: a get-method name or a method id. Defaults to
    /// `main` (method id 0).
    #[arg(long, conflicts_with_all = ["internal_message", "external_message"])]
    method: Option<String>,

    /// An integer argument for the method, in declaration order; repeat for
    /// several (`--arg 20 --arg 3`).
    #[arg(long = "arg", allow_negative_numbers = true,
          conflicts_with_all = ["internal_message", "external_message"])]
    args: Vec<String>,

    /// Run the entry point for an internal message (`onInternalMessage`,
    /// method 0) carrying `--msg-value` and `--msg-body-hex`.
    #[arg(long, conflicts_with = "external_message")]
    internal_message: bool,

    /// Run the entry point for an external message (`onExternalMessage`,
    /// method -1) carrying `--msg-body-hex`.
    #[arg(long)]
    external_message: bool,

    /// The internal message's value in nanotons.
    #[arg(long, default_value_t = 0, requires = "internal_message")]
    msg_value: u128,

    /// The message body, as hex bytes (`0000000100000007`).
    #[arg(long, default_value = "")]
    msg_body_hex: String,
}

impl CallArgs {
    fn into_options(self) -> Result<codetracer_ton_recorder::recorder::RecordOptions> {
        use codetracer_ton_recorder::{execution, recorder, tracer};
        let inbound = if self.internal_message || self.external_message {
            Some(execution::Inbound {
                external: self.external_message,
                value: self.msg_value,
                body: execution::cell_from_hex(&self.msg_body_hex)?,
            })
        } else {
            if !self.msg_body_hex.is_empty() {
                eyre::bail!("--msg-body-hex needs --internal-message or --external-message");
            }
            None
        };
        Ok(recorder::RecordOptions {
            method: self.method,
            args: self
                .args
                .iter()
                .map(|a| tracer::parse_int_arg(a))
                .collect::<Result<_>>()?,
            capture: true,
            inbound,
        })
    }
}

#[derive(Debug, clap::Args)]
struct ReplayArgs {
    /// Transaction hash to replay (hex-encoded).
    #[arg(long)]
    tx_hash: String,

    /// Contract address that executed the transaction.
    #[arg(long)]
    address: String,

    /// Liteserver endpoint for fetching chain data.
    #[arg(long, default_value = "https://ton.org/global-config.json")]
    endpoint: String,

    /// Optional path to the contract source directory (for source mapping).
    #[arg(long)]
    source_dir: Option<PathBuf>,

    /// Directory where the trace files will be written.
    ///
    /// Falls back to the `CODETRACER_TON_RECORDER_OUT_DIR` environment
    /// variable when the flag is omitted.
    #[arg(short = 'o', long)]
    out_dir: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
struct TraceSandboxArgs {
    /// Path to the vm_logs_full output file from @ton/sandbox.
    #[arg(long)]
    vm_log: PathBuf,

    /// Path to the Tolk source file (for source mapping).
    #[arg(long, default_value = "contract.tolk")]
    source: PathBuf,

    /// Directory where the trace files will be written.
    ///
    /// Falls back to the `CODETRACER_TON_RECORDER_OUT_DIR` environment
    /// variable when the flag is omitted.
    #[arg(short = 'o', long)]
    out_dir: Option<PathBuf>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Resolve the effective output directory:
///   1. `--out-dir` if given on the CLI.
///   2. `CODETRACER_TON_RECORDER_OUT_DIR` env var.
///   3. `DEFAULT_OUT_DIR` ("./ct-traces/").
fn resolve_out_dir(cli_out_dir: Option<PathBuf>) -> PathBuf {
    if let Some(path) = cli_out_dir {
        return path;
    }
    if let Some(value) = std::env::var_os(ENV_OUT_DIR) {
        if !value.is_empty() {
            return PathBuf::from(value);
        }
    }
    PathBuf::from(DEFAULT_OUT_DIR)
}

/// Whether the recorder is disabled via env var.  When true, the CLI
/// must execute its target operation in pass-through mode without
/// emitting any trace artefacts.
fn recording_disabled() -> bool {
    match std::env::var(ENV_DISABLED) {
        Ok(value) => {
            let v = value.trim();
            v == "1" || v.eq_ignore_ascii_case("true")
        }
        Err(_) => false,
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Record(args) => record(args),
        Commands::TraceSandbox(args) => trace_sandbox(args),
        Commands::Replay(args) => replay(args),
        Commands::Check(args) => check(args),
        Commands::Version => {
            println!("codetracer-ton-recorder {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// `record` implementation
// ---------------------------------------------------------------------------

/// Execute the `record` subcommand.
fn record(args: RecordArgs) -> Result<()> {
    // 1. Validate the source file exists
    let source_path = args
        .program
        .canonicalize()
        .with_context(|| format!("source file not found: {}", args.program.display()))?;

    eprintln!("Source file: {}", source_path.display());

    if recording_disabled() {
        // Pass-through: the TON recorder doesn't run a separate target
        // process — it compiles and executes the program itself — so
        // disabling recording simply means "don't emit any trace artefacts".
        eprintln!("{ENV_DISABLED} is set; skipping trace recording (no output written).");
        return Ok(());
    }

    // 2. Resolve and create the output directory
    let out_dir = resolve_out_dir(args.out_dir);
    std::fs::create_dir_all(&out_dir)
        .with_context(|| format!("cannot create output dir: {}", out_dir.display()))?;

    // 3. Run the recorder (CTFS only)
    let options = args.call.into_options()?;
    let outcome = codetracer_ton_recorder::recorder::record_with(&source_path, &out_dir, &options)?;
    eprintln!(
        "TVM exit code {}, {} VM steps, {} gas, {} source steps",
        outcome.exit_code, outcome.vm_steps, outcome.gas_used, outcome.trace_steps
    );

    eprintln!("Trace files written to {}", out_dir.display());

    Ok(())
}

/// Execute the `check` subcommand.
fn check(args: CheckArgs) -> Result<()> {
    use codetracer_ton_recorder::{compile, execution, oracle, recorder};
    let compiled = compile::compile(&args.program)?;
    let params = recorder::exec_params(&compiled, &args.call.into_options()?)?;
    let mut observed = execution::CollectSteps::default();
    let run = execution::execute(&params, &mut observed)?;
    let node = oracle::run_on_node(&params)?;
    let report = oracle::compare(&observed.steps, &run, &node);
    if args.steps {
        for i in 0..observed.steps.len().max(node.steps.len()) {
            if let Some(ours) = observed.steps.get(i) {
                let stack: Vec<String> = ours.stack.iter().map(oracle::normalize_ours).collect();
                println!(
                    "{i:>5} tycho {} @{}:{} gas {} [ {} ]",
                    ours.instruction,
                    &ours.pos.cell_hash().to_string()[..8],
                    ours.pos.bits,
                    ours.gas_remaining,
                    stack.join(" ")
                );
            }
            if let Some(n) = node.steps.get(i) {
                let pos = n
                    .pos
                    .as_ref()
                    .map(|(h, o)| format!("{}:{o}", &h[..8]))
                    .unwrap_or_else(|| "-".into());
                println!(
                    "{i:>5} node  {} @{pos} gas-after {:?} [ {} ]",
                    n.instruction,
                    n.gas_after,
                    n.stack.join(" ")
                );
            }
        }
    }
    println!("{report}");
    if report.agrees() {
        Ok(())
    } else {
        Err(eyre::eyre!("tycho-vm and the node's VM disagree"))
    }
}

/// Execute the `replay` subcommand.
fn replay(args: ReplayArgs) -> Result<()> {
    let config = codetracer_ton_recorder::replay::ReplayConfig {
        tx_hash: args.tx_hash,
        address: args.address,
        endpoint: args.endpoint,
        source_dir: args.source_dir,
    };

    if recording_disabled() {
        eprintln!("{ENV_DISABLED} is set; skipping replay recording (no output written).");
        return Ok(());
    }

    let out_dir = resolve_out_dir(args.out_dir);
    std::fs::create_dir_all(&out_dir)
        .with_context(|| format!("cannot create output dir: {}", out_dir.display()))?;

    codetracer_ton_recorder::replay::replay_transaction(&config, &out_dir)?;

    eprintln!("Replay trace files written to {}", out_dir.display());
    Ok(())
}

/// Execute the `trace-sandbox` subcommand.
fn trace_sandbox(args: TraceSandboxArgs) -> Result<()> {
    let vm_log_path = args
        .vm_log
        .canonicalize()
        .with_context(|| format!("vm_log file not found: {}", args.vm_log.display()))?;

    eprintln!("VM log file: {}", vm_log_path.display());

    if recording_disabled() {
        eprintln!("{ENV_DISABLED} is set; skipping trace recording (no output written).");
        return Ok(());
    }

    let source_path = &args.source;
    let out_dir = resolve_out_dir(args.out_dir);
    std::fs::create_dir_all(&out_dir)
        .with_context(|| format!("cannot create output dir: {}", out_dir.display()))?;

    codetracer_ton_recorder::sandbox::trace_sandbox(&vm_log_path, source_path, &out_dir)?;

    eprintln!("Trace files written to {}", out_dir.display());

    Ok(())
}
