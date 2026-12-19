//! Recording logic for Tolk execution traces.
//!
//! This module provides the top-level `record` function that reads a Tolk
//! source file, evaluates function bodies, captures the trace, and writes
//! a CodeTracer CTFS multi-stream `.ct` bundle.
//!
//! The output format is fixed to CTFS — see
//! `Recorder-CLI-Conventions.md` §4 in `codetracer-specs`.  Use
//! `ct print` (from `codetracer-trace-format-nim`) for human-readable
//! conversion of the produced bundle.

use std::path::Path;

use eyre::{Context, Result};

use crate::tracer::TolkTracer;
use crate::tvm::ContractContext;

/// Record a Tolk execution trace.
///
/// Reads the Tolk source file at `source_path`, parses function definitions,
/// variable declarations, and return statements, evaluates them, captures
/// the trace, and writes a CodeTracer CTFS trace bundle to `out_dir`.  The
/// program runs in the recorder's default contract context (see
/// [`ContractContext::default`]).
pub fn record(source_path: &Path, out_dir: &Path) -> Result<()> {
    record_with_context(source_path, out_dir, ContractContext::default())
}

/// [`record`], with `context` installed in TVM's c7 register as the
/// contract context the program's `now()` / `myBalance()` /
/// `myAddress()` / `msgSender()` read.
pub fn record_with_context(
    source_path: &Path,
    out_dir: &Path,
    context: ContractContext,
) -> Result<()> {
    let source_code = std::fs::read_to_string(source_path)
        .with_context(|| format!("failed to read source file: {}", source_path.display()))?;

    TolkTracer::trace_program_with_context(source_path, &source_code, out_dir, context)
}
