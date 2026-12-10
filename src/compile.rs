//! Compiling Tolk with the language's own compiler.
//!
//! The recorder does not parse Tolk. It hands the entry file to the pinned
//! Tolk compiler (`tolk-js`, run under Node by `js/tolk-compile.mjs`) and
//! takes back the compiled code cell, the compiler's debug marks and its
//! symbol table. Everything the trace shows is then derived from executing
//! that code cell (see [`crate::execution`]) and mapping the positions the
//! VM visits through those debug marks (see [`crate::debug_info`]).
//!
//! A program the compiler rejects is an error, never a trace.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use base64::Engine;
use eyre::{eyre, Context, Result};
use tycho_types::boc::Boc;
use tycho_types::cell::Cell;

use crate::debug_info::{DebugInfo, MarkPositions};

/// Overrides the directory holding the Node helpers (`tolk-compile.mjs`,
/// `node-oracle.mjs`) and their `node_modules`.
pub const ENV_JS_DIR: &str = "CODETRACER_TON_RECORDER_JS_DIR";

/// Overrides the Node executable (default: `node` on `PATH`).
pub const ENV_NODE: &str = "CODETRACER_TON_RECORDER_NODE";

/// A Tolk program compiled by the Tolk compiler.
#[derive(Debug, Clone)]
pub struct CompiledTolk {
    /// Absolute path of the entry file.
    pub entry: PathBuf,
    /// The compiler's version string, e.g. `1.5.0`.
    pub tolk_version: String,
    /// The contract's code cell, exactly as the compiler produced it.
    pub code: Cell,
    /// The debug marks and symbol table the compiler emitted for it.
    pub debug: DebugInfo,
    /// The compiler's ABI document (get-methods and their ids).
    pub abi: serde_json::Value,
}

impl CompiledTolk {
    /// The method id of a get-method or entry point named in the ABI.
    pub fn method_id(&self, name: &str) -> Option<i64> {
        self.abi["get_methods"]
            .as_array()?
            .iter()
            .find(|m| m["name"] == name)
            .and_then(|m| m["tvm_method_id"].as_i64())
    }
}

/// The directory holding the Node helpers.
///
/// `CODETRACER_TON_RECORDER_JS_DIR` wins; otherwise `share/codetracer-ton-recorder/js`
/// next to an installed binary, then the source tree's `js/`.
pub fn js_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(ENV_JS_DIR).filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(prefix) = exe.parent().and_then(Path::parent) {
            let installed = prefix.join("share/codetracer-ton-recorder/js");
            if installed.join("node_modules").is_dir() {
                return installed;
            }
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("js")
}

fn node() -> PathBuf {
    std::env::var_os(ENV_NODE)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("node"))
}

/// Run one of the Node helpers with `args`, feeding `stdin`, and return its
/// stdout. A missing Node, a missing `node_modules` or a helper that exits
/// non-zero without a JSON answer is an error naming the fix.
pub(crate) fn run_helper(script: &str, args: &[&std::ffi::OsStr], stdin: &[u8]) -> Result<Vec<u8>> {
    let dir = js_dir();
    if !dir.join("node_modules").is_dir() {
        return Err(eyre!(
            "the Tolk toolchain is not installed: {} has no node_modules; run \
             `npm ci --prefix {}` (or set {ENV_JS_DIR})",
            dir.display(),
            dir.display()
        ));
    }
    let mut child = Command::new(node())
        .arg(dir.join(script))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| {
            format!(
                "cannot start Node ({}) for {script}; set {ENV_NODE}",
                node().display()
            )
        })?;
    {
        use std::io::Write;
        let mut input = child.stdin.take().expect("piped stdin");
        input.write_all(stdin)?;
    }
    let out = child.wait_with_output()?;
    if out.stdout.is_empty() {
        return Err(eyre!(
            "{script} exited with {} and no output; stderr: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(out.stdout)
}

pub(crate) fn decode_boc_base64(b64: &str) -> Result<Cell> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| eyre!("invalid base64 BoC: {e}"))?;
    Boc::decode(bytes).map_err(|e| eyre!("invalid BoC: {e}"))
}

/// Compile the Tolk program whose entry file is `entry`.
pub fn compile(entry: &Path) -> Result<CompiledTolk> {
    let entry = entry
        .canonicalize()
        .with_context(|| format!("source file not found: {}", entry.display()))?;
    let stdout = run_helper("tolk-compile.mjs", &[entry.as_os_str()], b"")?;
    let doc: serde_json::Value =
        serde_json::from_slice(&stdout).context("tolk-compile.mjs did not print JSON")?;
    if doc["status"] != "ok" {
        return Err(eyre!(
            "the Tolk compiler rejected {}: {}",
            entry.display(),
            doc["message"].as_str().unwrap_or("(no message)")
        ));
    }
    let str_field = |k: &str| -> Result<&str> {
        doc[k]
            .as_str()
            .ok_or_else(|| eyre!("tolk-compile.mjs output lacks `{k}`"))
    };
    let code = decode_boc_base64(str_field("codeBoc64")?)?;
    let positions = MarkPositions::decode(&decode_boc_base64(str_field("debugMarksBase64")?)?)?;
    let debug = DebugInfo::from_json(
        entry.parent().unwrap_or(Path::new(".")),
        &doc["debugMarksJson"],
        &doc["symbolTypesJson"],
        positions,
    )?;
    Ok(CompiledTolk {
        entry,
        tolk_version: str_field("tolkVersion")?.to_string(),
        code,
        debug,
        abi: doc["abiJson"].clone(),
    })
}
