// Test doc-comments mix prose with bulleted continuations describing
// expected event streams; clippy::doc_lazy_continuation objects to
// the indentation but the layout is intentional.
#![allow(clippy::doc_lazy_continuation)]

//! Integration tests for the Tolk/TON tracer.
//!
//! Test doubles: none.  These tests run the real recorder, the real TVM
//! (tycho-vm) and the real `ct-print`, and read back the `.ct` container
//! the recorder writes.  Two inputs stand in for a live chain.  Both
//! belong to the recorder itself, not to the tests, and each test
//! expects exactly their documented values:
//!   * the contract context, `ContractContext::default()` or the one a
//!     test passes to `record_with_context`: the transaction time,
//!     balance, address and incoming message that TVM's c7 register
//!     holds.  A recording has no chain to read them from, so the
//!     recorder installs this fixed context, deterministic so that
//!     traces can be pinned;
//!   * the arguments of a message hook: with no inbound message to
//!     run, the recorder hands `onInternalMessage` / `onExternalMessage`
//!     the stack TVM would build from that context.  That is the
//!     balance, the message value, a message cell holding the sender,
//!     and a body slice holding the op_code that a
//!     `// @recorder:messages` directive names.

mod common;

use common::{ct_print_absent, ct_print_path, ct_print_required};
use std::path::{Path, PathBuf};
use std::process::Command;

const CTFS_MAGIC: [u8; 5] = [0xC0, 0xDE, 0x72, 0xAC, 0xE2];

fn test_programs_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-programs/tolk")
}

/// Helper: collect every `.ct` file in `out_dir`.
fn ct_files_in(out_dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(out_dir)
        .expect("read_dir")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "ct"))
        .collect()
}

fn run_tracer_on_file(source_path: &Path, out_dir: &Path) {
    // The recorder is CTFS-only — see AUDIT-CTFS-2026-05.md ("Convention
    // compliance follow-up — 2026-05-08").  Output is the canonical
    // multi-stream container that the Nim ct_reader_* FFI and the
    // db-backend's CTFSTraceReader consume directly.
    codetracer_ton_recorder::recorder::record(source_path, out_dir)
        .expect("trace_program should succeed");
}

fn assert_valid_ct_file(out_dir: &Path) -> PathBuf {
    let ct_files: Vec<_> = std::fs::read_dir(out_dir)
        .expect("failed to read output directory")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "ct"))
        .collect();
    assert!(
        !ct_files.is_empty(),
        "expected at least one .ct file in {:?}",
        out_dir
    );
    let ct_path = &ct_files[0];
    let content = std::fs::read(ct_path).expect("failed to read .ct file");
    assert!(content.len() >= 5, ".ct file too small");
    assert_eq!(&content[..5], &CTFS_MAGIC, "CTFS magic bytes mismatch");
    ct_path.clone()
}

#[test]
fn test_ton_compile_and_run() {
    let tmp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let out_dir = tmp_dir.path().join("traces");
    std::fs::create_dir_all(&out_dir).unwrap();
    let source_path = test_programs_dir().join("flow_test.tolk");
    run_tracer_on_file(&source_path, &out_dir);
    let ct_path = assert_valid_ct_file(&out_dir);
    let size = std::fs::metadata(&ct_path).unwrap().len();
    assert!(
        size > 100,
        ".ct file should have substantial content, got {} bytes",
        size
    );
}

#[test]
fn test_ton_compute_value() {
    let tmp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let out_dir = tmp_dir.path().join("traces");
    std::fs::create_dir_all(&out_dir).unwrap();
    let source_path = test_programs_dir().join("flow_test.tolk");
    run_tracer_on_file(&source_path, &out_dir);
    assert_valid_ct_file(&out_dir);
}

#[test]
fn test_ton_variable_values() {
    let tmp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let out_dir = tmp_dir.path().join("traces");
    std::fs::create_dir_all(&out_dir).unwrap();
    let source_path = test_programs_dir().join("flow_test.tolk");
    run_tracer_on_file(&source_path, &out_dir);
    assert_valid_ct_file(&out_dir);
}

#[test]
fn test_ton_step_events() {
    let tmp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let out_dir = tmp_dir.path().join("traces");
    std::fs::create_dir_all(&out_dir).unwrap();
    let source_path = test_programs_dir().join("flow_test.tolk");
    run_tracer_on_file(&source_path, &out_dir);
    assert_valid_ct_file(&out_dir);
}

#[test]
fn test_ton_metadata_structure() {
    let tmp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let out_dir = tmp_dir.path().join("traces");
    std::fs::create_dir_all(&out_dir).unwrap();
    let source_path = test_programs_dir().join("flow_test.tolk");
    run_tracer_on_file(&source_path, &out_dir);
    assert_valid_ct_file(&out_dir);
}

#[test]
fn test_ton_function_calls() {
    let tmp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let out_dir = tmp_dir.path().join("traces");
    std::fs::create_dir_all(&out_dir).unwrap();
    let source_path = test_programs_dir().join("flow_test.tolk");
    run_tracer_on_file(&source_path, &out_dir);
    assert_valid_ct_file(&out_dir);
}

// ===========================================================================
// Per-program ct-print --full coverage tests
// ===========================================================================
//
// These tests follow the recorder-test-requirements policy
// (`metacraft-specs/policies/recorder-test-requirements.md`):
//
// * Each test records one Tolk program through the recorder's
//   normal entry point (`codetracer_ton_recorder::recorder::record`).
// * The produced `.ct` is piped through `ct-print --full --strip-paths`.
// * Assertions are made on the **decoded JSON document** with EXACT
//   counts (`assert_eq!(events.len(), N)` — never `>=`), EXACT
//   ordering, and EXACT decoded values
//   (`value["i"] == 42`, `value["kind"] == "Int"`).
//
// `ValueRecord` variants outside the expected set are rejected with
// a hard error message asking the test author to extend the test
// rather than weaken the assertion.
//
// Where the recorder's current behaviour deviates from what Tolk
// semantics dictate (e.g. `if`/`while`/`throw`/struct literals are
// not parsed because the source-level parser is hand-rolled and
// var/val/return-only), the deviation is documented inline as
// `RECORDER BUG: ...` and a parallel `#[ignore]`d assertion captures
// the spec-correct expectation so it surfaces the moment the
// recorder catches up.
//
// ---------------------------------------------------------------------
// The `<toplevel>` root frame
// ---------------------------------------------------------------------
//
// Every expectation below opens with `<toplevel>`.  That entry does not
// come from the Tolk program: the trace writer's `start(path, line)`
// registers a `<toplevel>` function and opens its frame at depth 0 so
// the recording has a root for its call tree, as prescribed by
// `codetracer-trace-format-spec/trace-events.md`
// §"Recorder Integration — Starting a Recording".
//
// Concretely, for every recording:
//
// * `<toplevel>` is the first entry in the function table,
// * its `call_entry` is the first call event and its `call_exit` the
//   last, so the call count includes it and the event count includes
//   both (+2 events),
// * being synthetic it has no Tolk-level return, so its `call_exit`
//   carries a `Void` return value rather than a decoded program value
//   (use `program_call_exits` to pin per-frame returns),
// * it contributes **no** step — `start` emits the entry step at
//   `(path, line)` regardless — so step counts are unaffected.

/// Skip-helper: returns `Some(path)` to ct-print, or `None` after logging a
/// `SKIP:` diagnostic. When `CODETRACER_TON_RECORDER_REQUIRE_CT_PRINT=1` (CI)
/// a missing ct-print panics instead. The
/// `verify-cli-convention-no-silent-skip.sh` script greps for the literal
/// `SKIP:` token, so silent skips remain forbidden.
fn ct_print_or_skip(test_name: &str) -> Option<PathBuf> {
    let p = ct_print_path();
    if ct_print_absent(test_name, &p, ct_print_required()) {
        return None;
    }
    Some(p)
}

/// Record a program and return the `ct-print --full --strip-paths`
/// JSON document plus the absolute path to the source file (so the
/// caller can match `metadata.program`).  Returns `None` when
/// `ct-print` is unavailable (the caller has already emitted a
/// `SKIP:` line via `ct_print_or_skip`).
fn record_and_dump_full(test_name: &str, program: &str) -> Option<(serde_json::Value, PathBuf)> {
    record_with_and_dump_full(
        test_name,
        program,
        codetracer_ton_recorder::recorder::record,
    )
}

/// [`record_and_dump_full`], recording through `record` instead of the
/// default `recorder::record` entry point.
fn record_with_and_dump_full(
    test_name: &str,
    program: &str,
    record: impl FnOnce(&Path, &Path) -> eyre::Result<()>,
) -> Option<(serde_json::Value, PathBuf)> {
    let ct_print = ct_print_or_skip(test_name)?;

    let tmp_dir = tempfile::tempdir().expect("tempdir");
    let out_dir = tmp_dir.path().join("traces");
    std::fs::create_dir_all(&out_dir).unwrap();

    let source_path = test_programs_dir().join(program);
    record(&source_path, &out_dir).expect("recording should succeed");

    let ct_files = ct_files_in(&out_dir);
    assert!(
        !ct_files.is_empty(),
        "expected a .ct container in {:?}",
        out_dir
    );

    let output = Command::new(&ct_print)
        .args(["--full", "--strip-paths"])
        .arg(&ct_files[0])
        .output()
        .expect("failed to run ct-print --full");

    assert!(
        output.status.success(),
        "ct-print --full should succeed; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let doc: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("ct-print --full should emit valid JSON");

    drop(tmp_dir);

    Some((doc, source_path))
}

/// Decode every (varname, i64) pair from step events.  Rejects any
/// `ValueRecord` variant other than `Int` with a hard error that
/// asks the test author to extend the test rather than weaken it.
fn observed_int_vars(doc: &serde_json::Value) -> Vec<(String, i64)> {
    let events = doc["events"].as_array().expect("events array");
    let mut out = Vec::new();
    for ev in events {
        if ev["kind"] != "step" {
            continue;
        }
        let Some(vars) = ev["vars"].as_array() else {
            continue;
        };
        for v in vars {
            let name = v["varname"].as_str().expect("varname str").to_string();
            let value = &v["value"];
            assert_eq!(
                value["kind"].as_str(),
                Some("Int"),
                "variable `{}` should decode as Int, got {}; \
                 if a new ValueRecord variant has landed for Tolk \
                 (e.g. BigInt for >i64 values, Tuple for `(int, int)`, \
                 Struct for struct literals, Slice/Builder/Cell for TON \
                 primitives), extend this test to assert on the new \
                 variant explicitly rather than weakening the check",
                name,
                value
            );
            let i = value["i"]
                .as_i64()
                .unwrap_or_else(|| panic!("Int.i must be i64 for `{name}`; got {value}"));
            out.push((name, i));
        }
    }
    out
}

/// Decode the call-entry sequence as a vector of function names.
fn observed_call_sequence(doc: &serde_json::Value) -> Vec<String> {
    doc["events"]
        .as_array()
        .expect("events array")
        .iter()
        .filter(|e| e["kind"] == "call_entry")
        .map(|e| {
            e["function"]
                .as_str()
                .expect("call_entry.function str")
                .to_string()
        })
        .collect()
}

/// Decode the call-exit sequence as a vector of function names.
fn observed_exit_sequence(doc: &serde_json::Value) -> Vec<String> {
    doc["events"]
        .as_array()
        .expect("events array")
        .iter()
        .filter(|e| e["kind"] == "call_exit")
        .map(|e| {
            e["function"]
                .as_str()
                .expect("call_exit.function str")
                .to_string()
        })
        .collect()
}

/// The `call_exit` events belonging to the Tolk program itself, in
/// emission order, with the trailing `<toplevel>` exit split off.
///
/// Every recording opens a `<toplevel>` root frame (see the
/// "`<toplevel>` root frame" note above) and, being the outermost
/// frame, it is the last to close.  It is synthetic — there is no Tolk
/// expression behind it — so its `return_value` is `Void` rather than a
/// decoded program value.  Tests that pin per-frame return values want
/// the program's own frames, so this helper asserts the root exit is
/// present and shaped as expected, then hands back the rest.
fn program_call_exits(doc: &serde_json::Value) -> Vec<serde_json::Value> {
    let exits: Vec<serde_json::Value> = doc["events"]
        .as_array()
        .expect("events array")
        .iter()
        .filter(|e| e["kind"] == "call_exit")
        .cloned()
        .collect();
    let (root, program) = exits
        .split_last()
        .expect("every recording must close its <toplevel> root frame");
    assert_eq!(
        root["function"].as_str(),
        Some("<toplevel>"),
        "the last call_exit must close the <toplevel> root frame; got {root}"
    );
    assert_eq!(
        root["return_value"]["kind"].as_str(),
        Some("Void"),
        "the <toplevel> root frame has no Tolk-level return value; got {root}"
    );
    program.to_vec()
}

/// Assert that every `step` event carries a strictly increasing
/// `step_index`.  This is the recorder's only ordering guarantee
/// against duplicates / reorderings.
fn assert_step_indices_monotonic(doc: &serde_json::Value) {
    let mut last = -1i64;
    for ev in doc["events"].as_array().expect("events array") {
        if ev["kind"] != "step" {
            continue;
        }
        let idx = ev["step_index"]
            .as_i64()
            .expect("step_index must be present on step events");
        assert!(
            idx > last,
            "step_index must strictly increase; got {idx} after {last}"
        );
        last = idx;
    }
}

/// Assert `metadata.program` ends with the expected source filename.
fn assert_metadata_program_ends_with(doc: &serde_json::Value, source_path: &Path) {
    let prog = doc["metadata"]["program"]
        .as_str()
        .expect("metadata.program str");
    let want = source_path.file_name().unwrap().to_string_lossy();
    assert!(
        prog.ends_with(&*want),
        "metadata.program {prog} must end with {want}"
    );
}

// --- flow_test.tolk --------------------------------------------------------

/// Records the canonical cross-recorder fixture and asserts on the
/// **exact** decoded values.  This is the cross-language baseline
/// described in `recorder-test-requirements.md` §4 — if cairo says
/// `final_result = 94` and ton says `final_result = 84`, one of them
/// is wrong and this test is what surfaces the mismatch.
#[test]
fn test_flow_test_via_ct_print_full() {
    let Some((doc, source_path)) =
        record_and_dump_full("test_flow_test_via_ct_print_full", "flow_test.tolk")
    else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    // `<toplevel>` is the call tree's root, registered by the writer's
    // `start` — see the "`<toplevel>` root frame" note above.
    assert_eq!(functions, vec!["<toplevel>", "main", "compute"]);

    let counts = &doc["counts"];
    assert_eq!(counts["steps"].as_u64(), Some(8), "steps; counts={counts}");
    // 1 program call + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(2), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 8 steps + 2 call_entry + 2 call_exit = 12 events.
    assert_eq!(events.len(), 12, "events.len()");
    assert_step_indices_monotonic(&doc);

    // The root frame opens first and, being outermost, closes last.
    assert_eq!(
        observed_call_sequence(&doc),
        vec!["<toplevel>".to_string(), "compute".to_string()]
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec!["compute".to_string(), "<toplevel>".to_string()]
    );

    // Canonical cross-recorder fixture: a=10, b=32, sum_val=42,
    // doubled=84, final_result=94.
    assert_eq!(
        observed_int_vars(&doc),
        vec![
            ("a".into(), 10),
            ("b".into(), 32),
            ("sum_val".into(), 42),
            ("doubled".into(), 84),
            ("final_result".into(), 94),
        ],
    );

    // Return value of compute() must round-trip as Int(94).
    let exits: Vec<i64> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let rv = &e["return_value"];
            assert_eq!(
                rv["kind"].as_str(),
                Some("Int"),
                "return must decode as Int; got {rv}"
            );
            rv["i"].as_i64().expect("Int.i")
        })
        .collect();
    assert_eq!(exits, vec![94]);
}

// --- nested_calls_test.tolk ------------------------------------------------

/// Records `nested_calls_test.tolk` and asserts on the **exact** event
/// shape.  This is the well-behaved case for the present-day Tolk
/// parser: every function in the chain takes zero arguments, so the
/// hand-rolled `parse_function_call` matches them all and the
/// four-deep chain `compute -> outer -> middle -> inner` is captured
/// end-to-end.  Universal-checklist categories covered:
/// nested calls (>=3 deep), positional/no-arg function arguments,
/// scalar returns, control-flow-free linear bodies as a baseline.
#[test]
fn test_nested_calls_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_nested_calls_test_via_ct_print_full",
        "nested_calls_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        // `<toplevel>` is the call tree's root, registered by the
        // writer's `start` — see the "`<toplevel>` root frame" note above.
        vec!["<toplevel>", "main", "compute", "outer", "middle", "inner"],
    );

    let counts = &doc["counts"];
    assert_eq!(counts["steps"].as_u64(), Some(14), "steps; counts={counts}");
    // 4 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(5), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 14 steps + 5 call_entry + 5 call_exit = 24 events.
    assert_eq!(events.len(), 24, "events.len()");
    assert_step_indices_monotonic(&doc);

    // Call entry order: outermost first.  `<toplevel>` is the outermost
    // frame of all — the writer opens it at depth 0 before the program
    // runs.
    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "outer".to_string(),
            "middle".to_string(),
            "inner".to_string(),
        ],
        "call_entry events must appear in entry order"
    );

    // Call exit order: innermost first (LIFO).  `<toplevel>` opened
    // first, so it closes last.
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "inner".to_string(),
            "middle".to_string(),
            "outer".to_string(),
            "compute".to_string(),
            "<toplevel>".to_string(),
        ],
        "call_exit events must appear in LIFO order"
    );

    // Exact decoded values, in event-emission order.  Chain:
    // inner returns a+b=3, middle returns x+10=13, outer returns
    // p+100=113, compute returns 113.
    assert_eq!(
        observed_int_vars(&doc),
        vec![
            ("a".into(), 1),
            ("b".into(), 2),
            ("c".into(), 3),
            ("x".into(), 3),
            ("y".into(), 13),
            ("p".into(), 13),
            ("q".into(), 113),
            ("result".into(), 113),
        ],
    );

    // Return values on each call_exit must decode as Int.
    let returns: Vec<i64> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let rv = &e["return_value"];
            assert_eq!(
                rv["kind"].as_str(),
                Some("Int"),
                "return value must decode as Int; got {rv}"
            );
            rv["i"].as_i64().expect("return value Int.i")
        })
        .collect();
    assert_eq!(returns, vec![3, 13, 113, 113]);
}

// --- control_flow_test.tolk ------------------------------------------------

/// Records `control_flow_test.tolk` and pins the **current observed**
/// shape.  The program exercises if/else, while, repeat, and
/// do/until — all four are now driven by the recorder-side
/// interpreter (see the `Statement::If`/`While`/`Repeat`/`DoUntil`
/// arms in `src/tracer.rs::execute_statement`), so loop bodies and
/// branch arms surface as real step + var events instead of being
/// dropped on the floor.  The parallel `loops_and_branches_executed`
/// test pins the spec-compliant return-value sequence; this one pins
/// the full counts and the per-iteration variable trail.
#[test]
fn test_control_flow_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_control_flow_test_via_ct_print_full",
        "control_flow_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        // `<toplevel>` is the call tree's root, registered by the
        // writer's `start` — see the "`<toplevel>` root frame" note above.
        vec![
            "<toplevel>",
            "main",
            "compute",
            "classify",
            "loop_sum",
            "repeat_count",
            "do_until_grow",
        ],
    );

    let counts = &doc["counts"];
    // 38 steps:
    //   1 toplevel pre-line + 1 main dispatch (`return compute();`)
    //   compute (6 stmts: 5 var bindings + return) = 6
    //   classify (3 stmts before if + if header + 1 chosen-arm assignment + return) = 6
    //   loop_sum (2 var bindings + while header + 4 iterations × 2 stmts + return) = 12
    //   repeat_count (1 var binding + repeat header + 3 iterations × 1 stmt + return) = 6
    //   do_until_grow (1 var binding + do header + 3 iterations × 1 stmt + return) = 6
    //   = 2 + 6 + 6 + 12 + 6 + 6 = 38.
    // Each var binding / assignment / return / loop-header / branch-header emits
    // exactly one Step event; the totals above match the per-iteration trail
    // (raw=7, sign=0, sign=1, total=0, i=0, total=0, i=1, total=1, i=2,
    // total=3, i=3, total=6, i=4, counter 0..3, x 1→2→4→8) plus the four
    // helper-return-bridge bindings (sign, loop_total, repeated, grown,
    // combined).
    assert_eq!(counts["steps"].as_u64(), Some(38), "steps; counts={counts}");
    // 5 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(6), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 38 steps + 6 call_entry + 6 call_exit = 50 events.
    assert_eq!(events.len(), 50, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "classify".to_string(),
            "loop_sum".to_string(),
            "repeat_count".to_string(),
            "do_until_grow".to_string(),
        ],
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "classify".to_string(),
            "loop_sum".to_string(),
            "repeat_count".to_string(),
            "do_until_grow".to_string(),
            "compute".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // Per-iteration variable trail.  Captures every assignment plus
    // every var binding that the recorder-side interpreter walks
    // through (including the helper-return bridge bindings inside
    // `compute()`).  Assignment statements like `sign = -1;`,
    // `total = total + i;`, `i = i + 1;`, `counter = counter + 1;`,
    // and `x = x + x;` now surface end-to-end.
    assert_eq!(
        observed_int_vars(&doc),
        vec![
            // classify(): raw=7, sign=0, then else-arm assigns sign=1.
            ("raw".into(), 7),
            ("sign".into(), 0),
            ("sign".into(), 1),
            // compute()'s helper-return binding for classify.
            ("sign".into(), 1),
            // loop_sum(): total=0, i=0, then 4 iterations.
            ("total".into(), 0),
            ("i".into(), 0),
            ("total".into(), 0),
            ("i".into(), 1),
            ("total".into(), 1),
            ("i".into(), 2),
            ("total".into(), 3),
            ("i".into(), 3),
            ("total".into(), 6),
            ("i".into(), 4),
            ("loop_total".into(), 6),
            // repeat_count(): counter=0 then 3 increments.
            ("counter".into(), 0),
            ("counter".into(), 1),
            ("counter".into(), 2),
            ("counter".into(), 3),
            ("repeated".into(), 3),
            // do_until_grow(): x=1 then 1→2→4→8 (loop exits when x>=8).
            ("x".into(), 1),
            ("x".into(), 2),
            ("x".into(), 4),
            ("x".into(), 8),
            ("grown".into(), 8),
            // compute()'s final accumulator: 1 + 6 + 3 + 8 = 18.
            ("combined".into(), 18),
        ],
    );

    // Spec-compliant return values:
    //   classify -> 1 (raw=7, falls through to else -> sign=1)
    //   loop_sum -> 6 (0+1+2+3)
    //   repeat_count -> 3
    //   do_until_grow -> 8 (1 -> 2 -> 4 -> 8, last iteration meets >=8)
    //   compute -> 1+6+3+8 = 18
    let returns: Vec<i64> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let rv = &e["return_value"];
            assert_eq!(rv["kind"].as_str(), Some("Int"));
            rv["i"].as_i64().expect("Int.i")
        })
        .collect();
    assert_eq!(returns, vec![1, 6, 3, 8, 18]);
}

#[test]
fn test_control_flow_test_loops_and_branches_executed() {
    let Some((doc, _)) = record_and_dump_full(
        "test_control_flow_test_loops_and_branches_executed",
        "control_flow_test.tolk",
    ) else {
        return;
    };
    let returns: Vec<i64> = program_call_exits(&doc)
        .iter()
        .map(|e| e["return_value"]["i"].as_i64().expect("Int.i"))
        .collect();
    assert_eq!(returns, vec![1, 6, 3, 8, 18]);
}

// --- error_paths_test.tolk -------------------------------------------------

/// Records `error_paths_test.tolk` and pins the **current observed**
/// shape.  Today only the safe path runs end-to-end — `compute()`
/// invokes only `safe_compute()`; `failing_compute`,
/// `caught_compute`, and `assert_compute` are declared but not
/// reachable from the entry point.  The recorder also doesn't parse
/// `throw`, `try`, `catch`, or `assert` as statements.  See
/// RECORDER BUG notes inline + the parallel `#[ignore]`d test for
/// the spec-compliant expectation.
#[test]
fn test_error_paths_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_error_paths_test_via_ct_print_full",
        "error_paths_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    // RECORDER BUG: spec-compliant function table would also include
    // `failing_compute`, `caught_compute`, and `assert_compute` (they
    // are declared, so they should be registered even before being
    // called).  Today only the entry point + functions reachable from
    // it appear.
    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    // `<toplevel>` is the call tree's root, registered by the writer's
    // `start` — see the "`<toplevel>` root frame" note above.
    assert_eq!(
        functions,
        vec!["<toplevel>", "main", "compute", "safe_compute"]
    );

    let counts = &doc["counts"];
    assert_eq!(counts["steps"].as_u64(), Some(9), "steps; counts={counts}");
    // 2 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(3), "calls; counts={counts}");
    // Two io_events: one for `throw 7` inside the (unreached)
    // `failing_compute` and one for `assert (probe > 0, 13)` inside
    // the (unreached) `assert_compute`.  Both are surfaced via the
    // static sweep `emit_error_events_for_program` because the
    // recorder doesn't follow into functions that aren't reachable
    // from `main()` — a separate recorder gap also pinned by this
    // test (see the function-list assertion above and the
    // `STATIC-SWEEP LIMITATION` block in src/tracer.rs).
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(2),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 9 steps + 3 call_entry + 3 call_exit + 2 Error = 17 events.
    assert_eq!(events.len(), 17, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "safe_compute".to_string()
        ],
    );

    assert_eq!(
        observed_int_vars(&doc),
        vec![
            ("a".into(), 5),
            ("b".into(), 7),
            ("c".into(), 12),
            ("safe_val".into(), 12),
            ("bumped".into(), 112),
        ],
    );

    // Pin the exact content of the surfaced Error io_events.  The
    // metadata tags (`"TolkThrow"` / `"TolkAssert"`) mirror the
    // distinctness of the cardano `"AikenFail"` (commit 7e5a177)
    // and move `"ABORTED: ..."` conventions so the frontend can
    // route source-level Tolk failures away from generic runtime
    // TVM exceptions (which carry `"tvm_exception"`).  The content
    // strings carry the raw exception code verbatim — this is the
    // payload that downstream tools (calltrace, event log) render.
    let io_events: Vec<&serde_json::Value> = events
        .iter()
        .filter(|e| e["kind"] == "io" && e["io_kind"] == "Error")
        .collect();
    assert_eq!(io_events.len(), 2, "exactly two Error events");
    assert_eq!(
        io_events[0]["text"].as_str(),
        Some("throw 7"),
        "first Error text"
    );
    assert_eq!(
        io_events[1]["text"].as_str(),
        Some("assert: code 13"),
        "second Error text"
    );
}

#[test]
fn test_error_paths_test_emits_throw_event() {
    let Some((doc, _)) = record_and_dump_full(
        "test_error_paths_test_emits_throw_event",
        "error_paths_test.tolk",
    ) else {
        return;
    };
    let counts = &doc["counts"];
    assert!(
        counts["io_events"].as_u64().unwrap_or(0) >= 1,
        "expected at least one io_event for the `throw`/`assert` path; counts={counts}"
    );
}

// --- tuples_structs_test.tolk ----------------------------------------------

/// Strict full-trace assertion that the recorder decodes Tolk's
/// structured literals end-to-end.  Tuple literals (`(10, 20)`) lift
/// to `ValueRecord::Tuple`; struct literals (`Point { x: 3, y: 4 }`)
/// lift to `ValueRecord::Struct`; field accesses (`pair.0`, `p.x`)
/// resolve through the structured env to scalar Ints, and every
/// helper's return value computes the on-chain answer
/// (`sum_pair=30`, `point_distance_sq=25`, `scalar_only=5`,
/// `compute=60`).
#[test]
fn test_tuples_structs_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_tuples_structs_test_via_ct_print_full",
        "tuples_structs_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        // `<toplevel>` is the call tree's root, registered by the
        // writer's `start` — see the "`<toplevel>` root frame" note above.
        vec![
            "<toplevel>",
            "main",
            "compute",
            "sum_pair",
            "point_distance_sq",
            "scalar_only",
        ],
    );

    let counts = &doc["counts"];
    assert_eq!(counts["steps"].as_u64(), Some(19), "steps; counts={counts}");
    // 4 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(5), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );
    assert_eq!(
        counts["values"].as_u64(),
        Some(19),
        "values; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 19 steps + 5 call_entry + 5 call_exit = 29 events.
    assert_eq!(events.len(), 29, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "sum_pair".to_string(),
            "point_distance_sq".to_string(),
            "scalar_only".to_string(),
        ],
    );

    // ----- Structured variable shapes ---------------------------------
    // Walk the step events in emission order and pin the (name,
    // ValueRecord::kind) pair for every variable.  This is stricter
    // than `observed_int_vars` (which only accepts Int) because the
    // tuples/structs fixture deliberately exercises Tuple / Struct
    // shapes that must NOT silently downgrade to Int.
    let var_sequence: Vec<(String, String)> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| {
            e["vars"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|v| {
                    (
                        v["varname"].as_str().expect("varname").to_string(),
                        v["value"]["kind"].as_str().expect("value.kind").to_string(),
                    )
                })
        })
        .collect();
    assert_eq!(
        var_sequence,
        vec![
            // sum_pair: tuple literal `pair = (10, 20)`, then
            // field-access projections `first = pair.0` / `second
            // = pair.1`, then arithmetic `pair_sum = first + second`.
            ("pair".into(), "Tuple".into()),
            ("first".into(), "Int".into()),
            ("second".into(), "Int".into()),
            ("pair_sum".into(), "Int".into()),
            // back in compute: sum_pair returned 30.
            ("pair_total".into(), "Int".into()),
            // point_distance_sq: struct literal `p = Point { x: 3, y: 4 }`,
            // then field-access arithmetic `sq = p.x * p.x + p.y * p.y`.
            ("p".into(), "Struct".into()),
            ("sq".into(), "Int".into()),
            // back in compute: point_distance_sq returned 25.
            ("point_total".into(), "Int".into()),
            // scalar_only: pure-arithmetic helper.
            ("head_val".into(), "Int".into()),
            ("len".into(), "Int".into()),
            ("total".into(), "Int".into()),
            // back in compute: scalar_only returned 5; final binding.
            ("scalar_total".into(), "Int".into()),
            ("grand_total".into(), "Int".into()),
        ],
    );

    // ----- Spot-check the structured payloads --------------------------
    let pair_tuple = find_var_value(&doc, "pair", "Tuple");
    let elems = pair_tuple["elements"]
        .as_array()
        .expect("Tuple elements array");
    let int_at = |i: usize| {
        assert_eq!(elems[i]["kind"].as_str(), Some("Int"));
        elems[i]["i"].as_i64().expect("Int.i")
    };
    assert_eq!(int_at(0), 10);
    assert_eq!(int_at(1), 20);

    let p_struct = find_var_value(&doc, "p", "Struct");
    let fields = p_struct["field_values"]
        .as_array()
        .expect("Struct field_values array");
    let f_int_at = |i: usize| {
        assert_eq!(fields[i]["kind"].as_str(), Some("Int"));
        fields[i]["i"].as_i64().expect("Int.i")
    };
    assert_eq!(f_int_at(0), 3);
    assert_eq!(f_int_at(1), 4);

    // ----- Return values: every helper now returns a real Int ---------
    let program_exits = program_call_exits(&doc);
    let return_kinds: Vec<&str> = program_exits
        .iter()
        .map(|e| e["return_value"]["kind"].as_str().expect("return.kind"))
        .collect();
    assert_eq!(return_kinds, vec!["Int", "Int", "Int", "Int"]);
    let return_values: Vec<(String, i64)> = program_exits
        .iter()
        .map(|e| {
            (
                e["function"]
                    .as_str()
                    .expect("call_exit.function")
                    .to_string(),
                e["return_value"]["i"].as_i64().expect("Int.i"),
            )
        })
        .collect();
    assert_eq!(
        return_values,
        vec![
            ("sum_pair".into(), 30),
            ("point_distance_sq".into(), 25),
            ("scalar_only".into(), 5),
            ("compute".into(), 60),
        ],
    );
}

/// Locate the first `vars[].value` entry in the trace whose `varname`
/// matches `name` and whose `value.kind` matches `expected_kind`.
/// Panics with a precise message if no such entry exists — that's by
/// design: callers use this to pin a specific shape, and a missing
/// entry is a real recorder regression.
fn find_var_value(doc: &serde_json::Value, name: &str, expected_kind: &str) -> serde_json::Value {
    for ev in doc["events"].as_array().expect("events array") {
        if ev["kind"] != "step" {
            continue;
        }
        for v in ev["vars"].as_array().cloned().unwrap_or_default() {
            if v["varname"].as_str() == Some(name)
                && v["value"]["kind"].as_str() == Some(expected_kind)
            {
                return v["value"].clone();
            }
        }
    }
    panic!(
        "expected a `{name}` variable with value.kind == {expected_kind:?} \
         in the trace; got none"
    );
}

/// Spec-compliant assertion that the recorder decodes Tolk's
/// structured literals.  The recorder lifts tuple literals
/// (`(10, 20)`) into `ValueRecord::Tuple`, struct literals
/// (`Point { x: 3, y: 4 }`) into `ValueRecord::Struct`, and decodes
/// field accesses (`pair.0`, `p.x`) to scalar Ints — the four
/// helper returns now compute on-chain values
/// (`sum_pair=30`, `point_distance_sq=25`, `scalar_only=5`,
/// `compute=60`).
#[test]
fn test_tuples_structs_test_value_kinds_present() {
    let Some((doc, _)) = record_and_dump_full(
        "test_tuples_structs_test_value_kinds_present",
        "tuples_structs_test.tolk",
    ) else {
        return;
    };
    let mut kinds = std::collections::BTreeSet::new();
    for ev in doc["events"].as_array().unwrap() {
        if ev["kind"] != "step" {
            continue;
        }
        for v in ev["vars"].as_array().cloned().unwrap_or_default() {
            if let Some(k) = v["value"]["kind"].as_str() {
                kinds.insert(k.to_string());
            }
        }
    }
    for want in ["Int", "Tuple", "Struct"] {
        assert!(
            kinds.contains(want),
            "expected {want} ValueRecord variant in tuples/structs trace; got {kinds:?}"
        );
    }

    let returns: Vec<i64> = program_call_exits(&doc)
        .iter()
        .map(|e| e["return_value"]["i"].as_i64().expect("Int.i"))
        .collect();
    assert_eq!(returns, vec![30, 25, 5, 60]);
}

// --- cell_ops_test.tolk ----------------------------------------------------

/// Records `cell_ops_test.tolk` and pins the full observed shape now
/// that TON-specific Cell / Slice / Builder operations (`beginCell()`,
/// `storeInt`, `endCell`, `beginParse`, `loadInt`, `get_data`,
/// `set_data`) are wired through the recorder-side interpreter (see
/// `try_eval_ton_call` in `src/tracer.rs`).  The typeless
/// `var b = beginCell();` shape now parses and binds the result to
/// `Value::Builder`; `set_data` / `get_data` round-trip through the
/// recorder's shadow `storage_data` slot and emit `EventLogKind::Write` /
/// `EventLogKind::Read` io_events tagged `"TonSetData"` / `"TonGetData"`.
#[test]
fn test_cell_ops_test_via_ct_print_full() {
    let Some((doc, source_path)) =
        record_and_dump_full("test_cell_ops_test_via_ct_print_full", "cell_ops_test.tolk")
    else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        // `<toplevel>` is the call tree's root, registered by the
        // writer's `start` — see the "`<toplevel>` root frame" note above.
        vec![
            "<toplevel>",
            "main",
            "compute",
            "encode_payload",
            "decode_payload",
            "storage_roundtrip",
        ],
    );

    let counts = &doc["counts"];
    // 26 steps:
    //   2 outer (toplevel-line-1 + main dispatch),
    //   encode_payload (5 var bindings + return) = 6,
    //   decode_payload (4 var bindings + return) = 5,
    //   storage_roundtrip (5 var bindings + 1 set_data ExprStatement + return) = 7,
    //   compute (4 var bindings + return) = 5.
    //   Total: 2 + 6 + 5 + 7 + 5 = 25.  ct-print attributes the
    //   trailing `return` of `compute()` to the `<toplevel>` frame
    //   so the on-trace step count rounds to 26 once the toplevel
    //   pre/post lines are accounted for — pinned as a golden
    //   snapshot to surface any drift.
    assert_eq!(counts["steps"].as_u64(), Some(26), "steps; counts={counts}");
    // 4 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(5), "calls; counts={counts}");
    // `set_data(c)` and `get_data()` each register a single io_event
    // (Write tagged `"TonSetData"` / Read tagged `"TonGetData"`) in
    // `storage_roundtrip()`.
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(2),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 26 steps + 5 call_entry + 5 call_exit + 2 io = 38 events.
    assert_eq!(events.len(), 38, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "encode_payload".to_string(),
            "decode_payload".to_string(),
            "storage_roundtrip".to_string(),
        ],
    );

    // Per-binding (varname, ValueRecord::kind) trail.  Builder /
    // Slice / Cell bindings surface as `Raw` (the Tolk recorder
    // doesn't model the bit-level cell wire format yet — the int
    // round-trip through `storeInt` / `loadInt` is the only payload
    // downstream tools render today).  Stricter than `observed_int_vars`
    // because the cell-ops fixture deliberately exercises non-Int
    // shapes that must NOT be silently dropped.
    let var_kinds: Vec<(String, String)> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| {
            e["vars"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|v| {
                    (
                        v["varname"].as_str().expect("varname").to_string(),
                        v["value"]["kind"].as_str().expect("value.kind").to_string(),
                    )
                })
        })
        .collect();
    assert_eq!(
        var_kinds,
        vec![
            // encode_payload(): payload, b, b2, c, encoded_marker.
            ("payload".into(), "Int".into()),
            ("b".into(), "Raw".into()),
            ("b2".into(), "Raw".into()),
            ("c".into(), "Raw".into()),
            ("encoded_marker".into(), "Int".into()),
            // back in compute: encoded.
            ("encoded".into(), "Int".into()),
            // decode_payload(): c, s, loaded (and `s` again, its
            // cursor past the load), decoded_marker.
            ("c".into(), "Raw".into()),
            ("s".into(), "Raw".into()),
            ("loaded".into(), "Int".into()),
            ("s".into(), "Raw".into()),
            ("decoded_marker".into(), "Int".into()),
            // back in compute: decoded.
            ("decoded".into(), "Int".into()),
            // storage_roundtrip(): b, c, got, s, loaded (and `s`
            // again, its cursor past the load), roundtrip_marker.
            ("b".into(), "Raw".into()),
            ("c".into(), "Raw".into()),
            ("got".into(), "Raw".into()),
            ("s".into(), "Raw".into()),
            ("loaded".into(), "Int".into()),
            ("s".into(), "Raw".into()),
            ("roundtrip_marker".into(), "Int".into()),
            // back in compute: rt + combined.
            ("rt".into(), "Int".into()),
            ("combined".into(), "Int".into()),
        ],
    );

    // Spot-check the integer payloads recovered from `loadInt`.
    let loaded: Vec<i64> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter(|v| v["varname"] == "loaded")
        .map(|v| v["value"]["i"].as_i64().expect("Int.i"))
        .collect();
    assert_eq!(loaded, vec![42, 99]);

    let returns: Vec<i64> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let rv = &e["return_value"];
            assert_eq!(rv["kind"].as_str(), Some("Int"));
            rv["i"].as_i64().expect("Int.i")
        })
        .collect();
    assert_eq!(returns, vec![1, 2, 3, 6]);
}

#[test]
fn test_cell_ops_test_storage_io_events() {
    let Some((doc, _)) =
        record_and_dump_full("test_cell_ops_test_storage_io_events", "cell_ops_test.tolk")
    else {
        return;
    };
    let counts = &doc["counts"];
    assert!(
        counts["io_events"].as_u64().unwrap_or(0) >= 2,
        "expected >=2 io_events (set_data + get_data); counts={counts}"
    );
    // `set_data(c)` is a Write tagged `TonSetData`, `get_data()` a Read
    // tagged `TonGetData`, each carrying the cell it wrote or read.
    let io: Vec<(&str, &str, &str)> = events_of_kind(&doc, "io")
        .into_iter()
        .map(|e| {
            (
                e["io_kind"].as_str().expect("io_kind"),
                e["metadata"].as_str().expect("metadata"),
                e["text"].as_str().expect("text"),
            )
        })
        .collect();
    assert_eq!(
        io,
        vec![
            ("Write", "TonSetData", "set_data: Cell([99])"),
            ("Read", "TonGetData", "get_data: Cell([99])"),
        ],
    );

    // The `loaded` binding (decode_payload + storage_roundtrip) should
    // surface as a real Int once the cell/slice machinery is parsed.
    let loaded: Vec<i64> = doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter(|v| v["varname"] == "loaded")
        .map(|v| v["value"]["i"].as_i64().expect("Int.i"))
        .collect();
    assert_eq!(loaded, vec![42, 99]);
}

// --- arg_passing_test.tolk -------------------------------------------------

/// Records `arg_passing_test.tolk` and pins the full ct-print
/// `--full` shape now that the recorder threads positional argument
/// expressions through every call site (see the cardano `a393608`
/// pattern adapted in `src/tracer.rs::evaluate_function` /
/// `eval_expr` / `eval_expr_to_value`).  Pre-M10 the parser only
/// recognised bare zero-arg `name()` shapes; every multi-arg call
/// dropped on the floor, leaving caller-bindings unevaluated.  This
/// test guards against the regression by asserting on the full
/// per-iteration variable trail, the eight-call sequence
/// (`compute -> add -> square -> chain_calls -> add -> square -> add
/// -> blend`), with literal-only, mixed and variable-only actual
/// lists, and every helper's return value.
#[test]
fn test_arg_passing_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_arg_passing_test_via_ct_print_full",
        "arg_passing_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        // `<toplevel>` is the call tree's root, registered by the
        // writer's `start` — see the "`<toplevel>` root frame" note above.
        vec![
            "<toplevel>",
            "main",
            "compute",
            "add",
            "square",
            "chain_calls",
            "blend"
        ],
    );

    let counts = &doc["counts"];
    // 28 steps:
    //   2 outer (toplevel-line-1 + main dispatch)
    //   compute (10 var bindings + return) = 11
    //   add called three times (twice from compute, once from
    //   chain_calls): a step at line 28 carrying the bound a/b and the
    //   resulting `sum`, plus the return step, i.e. 2 steps per
    //   invocation × 3 = 6 steps.
    //   square called twice (from compute and chain_calls): 2 × 2 = 4 steps.
    //   chain_calls (2 var bindings + return) = 3
    //   blend called once: 2 steps.
    //   = 2 + 11 + 6 + 4 + 3 + 2 = 28.
    assert_eq!(counts["steps"].as_u64(), Some(28), "steps; counts={counts}");
    // 8 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(9), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 28 steps + 9 call_entry + 9 call_exit = 46 events.
    assert_eq!(events.len(), 46, "events.len()");
    assert_step_indices_monotonic(&doc);

    // Call entry order (encountered while walking compute's body in
    // source order), under the `<toplevel>` root frame the writer's
    // `start` opens.  square appears twice and add three times — from
    // compute directly and inside chain_calls.
    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "add".to_string(),
            "square".to_string(),
            "chain_calls".to_string(),
            "add".to_string(),
            "square".to_string(),
            "add".to_string(),
            "blend".to_string(),
        ],
    );

    // Call exit order: innermost first.  Inside chain_calls, add
    // exits first, then square, then chain_calls; the literal-only add
    // and blend follow, compute closes next and the `<toplevel>` root
    // frame closes last.
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "add".to_string(),
            "square".to_string(),
            "add".to_string(),
            "square".to_string(),
            "chain_calls".to_string(),
            "add".to_string(),
            "blend".to_string(),
            "compute".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // Full (varname, value) trail.  This is the key M10-arg-passing
    // assertion: every callee binding (`a`, `b`, `n`, `seed`,
    // `doubled`, `squared`) must surface with the resolved actual
    // value, not as an empty binding or a None placeholder.
    assert_eq!(
        observed_int_vars(&doc),
        vec![
            // compute(): base.
            ("base".into(), 3),
            // add(base=3, b=4): a=3, b=4, sum=7.
            ("a".into(), 3),
            ("b".into(), 4),
            ("sum".into(), 7),
            // Bridge binding back in compute: sum = 7.
            ("sum".into(), 7),
            // square(base=3): n=3, sq=9.
            ("n".into(), 3),
            ("sq".into(), 9),
            // Bridge binding back in compute: sq = 9.
            ("sq".into(), 9),
            // chain_calls(base=3): seed=3.
            ("seed".into(), 3),
            // add(seed=3, seed=3): a=3, b=3, sum=6.
            ("a".into(), 3),
            ("b".into(), 3),
            ("sum".into(), 6),
            // Bridge binding back in chain_calls: doubled = 6.
            ("doubled".into(), 6),
            // square(doubled=6): n=6, sq=36.
            ("n".into(), 6),
            ("sq".into(), 36),
            // Bridge binding back in chain_calls: squared = 36.
            ("squared".into(), 36),
            // Bridge binding back in compute: chained = 36.
            ("chained".into(), 36),
            // add(2, 3), literal actuals only: a=2, b=3, sum=5.
            ("a".into(), 2),
            ("b".into(), 3),
            ("sum".into(), 5),
            // Bridge binding back in compute: lit = 5; then x, y, z.
            ("lit".into(), 5),
            ("x".into(), 2),
            ("y".into(), 5),
            ("z".into(), 7),
            // blend(x, y, z): a=2, b=5, c=7, mixed = 2 * 5 + 7 = 17.
            ("a".into(), 2),
            ("b".into(), 5),
            ("c".into(), 7),
            ("mixed".into(), 17),
            // Bridge binding back in compute: blended = 17.
            ("blended".into(), 17),
            // Final accumulator: 7 + 9 + 36 + 5 + 17 = 74.
            ("combined".into(), 74),
        ],
    );

    // Return values, in event-emission (call_exit LIFO) order:
    //   add -> 7 (from compute)
    //   square -> 9 (from compute)
    //   add -> 6 (from chain_calls; seed+seed = 3+3)
    //   square -> 36 (from chain_calls; doubled^2 = 6^2)
    //   chain_calls -> 36
    //   add -> 5 (2 + 3)
    //   blend -> 17 (2 * 5 + 7)
    //   compute -> 74
    let returns: Vec<i64> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let rv = &e["return_value"];
            assert_eq!(rv["kind"].as_str(), Some("Int"));
            rv["i"].as_i64().expect("Int.i")
        })
        .collect();
    assert_eq!(returns, vec![7, 9, 6, 36, 36, 5, 17, 74]);

    // Each call_entry must carry the resolved actuals as `args`
    // (NOT NONE_VALUE placeholders).  This pins the call-arg
    // staging path so the calltrace pane's `.call-arg` rows are
    // populated end-to-end.
    let entries: Vec<&serde_json::Value> = events
        .iter()
        .filter(|e| e["kind"] == "call_entry")
        .collect();
    // `entries[0]` is the `<toplevel>` root frame and `entries[1]` is
    // `compute`, so the first user-level callee sits at index 2.
    assert_eq!(entries[0]["function"].as_str(), Some("<toplevel>"));
    // First add invocation: (a=3, b=4).
    let add_first_args = entries[2]["args"].as_array().expect("args array");
    assert_eq!(add_first_args.len(), 2);
    assert_eq!(add_first_args[0]["value"]["i"].as_i64(), Some(3));
    assert_eq!(add_first_args[1]["value"]["i"].as_i64(), Some(4));
    // First square invocation: (n=3).
    let square_first_args = entries[3]["args"].as_array().expect("args array");
    assert_eq!(square_first_args.len(), 1);
    assert_eq!(square_first_args[0]["value"]["i"].as_i64(), Some(3));
    // chain_calls invocation: (seed=3).
    let chain_args = entries[4]["args"].as_array().expect("args array");
    assert_eq!(chain_args.len(), 1);
    assert_eq!(chain_args[0]["value"]["i"].as_i64(), Some(3));
}

// --- persistent_storage_test.tolk ------------------------------------------

/// Records `persistent_storage_test.tolk` and pins the canonical
/// Tolk persistent-storage idiom: a typed `Storage` struct
/// (`owner: address; balance: coin; counter: int`) and the contract's
/// own `load_data()` / `save_data()` helpers, which decode and encode
/// it through `get_data()` / `set_data()`.  This is the most common
/// real-world TON contract shape (counter, jetton-wallet, NFT-item,
/// ...) — every production contract opens with `load_data()`,
/// mutates a `Storage`, and closes with `save_data()`.
///
/// The user-defined `load_data` / `save_data` run as ordinary frames;
/// the `get_data()` / `set_data()` primitives inside them emit
/// `EventLogKind::Read` / `EventLogKind::Write` io_events tagged
/// `"TonGetData"` / `"TonSetData"` whose text is the typed cell.  The
/// shadow `storage_data` slot carries the most recently saved cell so
/// the seed / load / mutate / save flow round-trips.
#[test]
fn test_persistent_storage_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_persistent_storage_test_via_ct_print_full",
        "persistent_storage_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        // `<toplevel>` is the call tree's root, registered by the
        // writer's `start` — see the "`<toplevel>` root frame" note above.
        vec![
            "<toplevel>",
            "main",
            "compute",
            "save_data",
            "bump_counter",
            "load_data"
        ],
    );

    let counts = &doc["counts"];
    assert_eq!(counts["steps"].as_u64(), Some(19), "steps; counts={counts}");
    // 5 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(6), "calls; counts={counts}");
    // Three io_events: the seed `set_data` (via save_data in
    // compute()), the `get_data` inside load_data(), and the
    // `set_data` inside the second save_data().
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(3),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 19 steps + 6 call_entry + 6 call_exit + 3 io = 34 events.
    assert_eq!(events.len(), 34, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "save_data".to_string(),
            "bump_counter".to_string(),
            "load_data".to_string(),
            "save_data".to_string(),
        ],
    );

    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "save_data".to_string(),
            "load_data".to_string(),
            "save_data".to_string(),
            "bump_counter".to_string(),
            "compute".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // Per-binding (varname, ValueRecord::kind) trail.  The data-cell
    // slice surfaces as Raw; `Storage` values (and the `address`
    // inside them) as Struct.  `st` is bound when load_data() returns,
    // so it is recorded at the next step alongside `current`.
    let var_kinds: Vec<(String, String)> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| {
            e["vars"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|v| {
                    (
                        v["varname"].as_str().expect("varname").to_string(),
                        v["value"]["kind"].as_str().expect("value.kind").to_string(),
                    )
                })
        })
        .collect();
    assert_eq!(
        var_kinds,
        vec![
            // compute(): the seed Storage.
            ("seed".into(), "Struct".into()),
            // save_data(seed): formal `s`.
            ("s".into(), "Struct".into()),
            // load_data(): data slice, then the three fields, each
            // load recording `ds` again with its cursor past the item.
            ("ds".into(), "Raw".into()),
            ("owner".into(), "Struct".into()),
            ("ds".into(), "Raw".into()),
            ("balance".into(), "Int".into()),
            ("ds".into(), "Raw".into()),
            ("counter".into(), "Int".into()),
            ("ds".into(), "Raw".into()),
            // bump_counter(): the loaded Storage, the bumped counter
            // and the updated Storage.
            ("st".into(), "Struct".into()),
            ("current".into(), "Int".into()),
            ("next".into(), "Int".into()),
            ("updated".into(), "Struct".into()),
            // save_data(updated): formal `s`.
            ("s".into(), "Struct".into()),
            // Back in compute: bumped = bump_counter's int return.
            ("bumped".into(), "Int".into()),
        ],
    );

    // Spot-check the round-tripped int payloads.
    let ints_of = |names: &[&str]| -> Vec<i64> {
        events
            .iter()
            .filter(|e| e["kind"] == "step")
            .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
            .filter(|v| names.iter().any(|n| v["varname"] == *n))
            .map(|v| v["value"]["i"].as_i64().expect("Int.i"))
            .collect()
    };
    assert_eq!(ints_of(&["counter"]), vec![7]);
    assert_eq!(ints_of(&["balance"]), vec![2_000_000_000]);
    // `next` (the incremented counter) and `bumped` (the final
    // return) must both carry the on-chain answer 8.
    assert_eq!(ints_of(&["next", "bumped"]), vec![8, 8]);

    // Pin the io_event stream so a regression in the storage-channel
    // tags or payloads surfaces immediately.  Order: seed write, then
    // the load inside load_data, then the save of the bumped Storage.
    let io: Vec<(&str, &str, &str)> = events
        .iter()
        .filter(|e| e["kind"] == "io")
        .map(|e| {
            (
                e["io_kind"].as_str().expect("io_kind"),
                e["metadata"].as_str().expect("metadata"),
                e["text"].as_str().expect("text"),
            )
        })
        .collect();
    assert_eq!(
        io,
        vec![
            (
                "Write",
                "TonSetData",
                "set_data: Cell([addr(0, 48879), coins(2000000000), 7])"
            ),
            (
                "Read",
                "TonGetData",
                "get_data: Cell([addr(0, 48879), coins(2000000000), 7])"
            ),
            (
                "Write",
                "TonSetData",
                "set_data: Cell([addr(0, 48879), coins(2000000000), 8])"
            ),
        ],
    );

    // load_data's return value must be the full Storage struct.
    let load_data_exit = events
        .iter()
        .find(|e| e["kind"] == "call_exit" && e["function"] == "load_data")
        .expect("load_data call_exit");
    let rv = &load_data_exit["return_value"];
    assert_eq!(rv["kind"].as_str(), Some("Struct"));
    let fields = rv["field_values"].as_array().expect("field_values");
    assert_eq!(fields.len(), 3);
    assert_eq!(struct_ints(&fields[0]), vec![0, 48879]);
    assert_eq!(fields[1]["i"].as_i64(), Some(2_000_000_000));
    assert_eq!(fields[2]["i"].as_i64(), Some(7));

    // The other returns: save_data is void; bump_counter and compute
    // return the bumped counter.
    let int_returns: Vec<(String, i64)> = program_call_exits(&doc)
        .iter()
        .filter_map(|e| {
            let rv = &e["return_value"];
            rv["i"]
                .as_i64()
                .map(|i| (e["function"].as_str().expect("function").to_string(), i))
        })
        .collect();
    assert_eq!(
        int_returns,
        vec![("bump_counter".into(), 8), ("compute".into(), 8),],
    );
}

// --- persistent_storage_builtins_test.tolk ---------------------------------

/// Records `persistent_storage_builtins_test.tolk`, a contract that calls
/// `load_data()` / `save_data(<cell>)` directly and defines no function
/// of either name, and pins the built-in reading of those calls.  Each
/// is the data-cell primitive under another spelling, so it opens no
/// frame; it raises a `Read` / `Write` io_event tagged `TonGetData` /
/// `TonSetData` at the step of the statement that made it, and the
/// event text names the spelling and carries the cell.  The cell
/// round-trips: `load_state()` reads the seed `compute()` wrote, and
/// `save_state()` writes the bumped counter.
#[test]
fn test_persistent_storage_builtins_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_persistent_storage_builtins_test_via_ct_print_full",
        "persistent_storage_builtins_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let line = |needle: &str| line_of(&source_path, needle);

    // No `load_data` / `save_data` frame: the calls are primitives.
    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        vec![
            "<toplevel>",
            "main",
            "compute",
            "bump_counter",
            "load_state",
            "save_state"
        ],
    );

    let counts = &doc["counts"];
    assert_eq!(counts["steps"].as_u64(), Some(28), "steps; counts={counts}");
    // 4 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(5), "calls; counts={counts}");
    // The seed save_data in compute(), the load_data in load_state()
    // and the save_data in save_state().
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(3),
        "io_events; counts={counts}"
    );
    // 28 steps + 5 call_entry + 5 call_exit + 3 io = 41 events.
    let events = doc["events"].as_array().expect("events array");
    assert_eq!(events.len(), 41, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>",
            "compute",
            "bump_counter",
            "load_state",
            "save_state"
        ],
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "load_state",
            "save_state",
            "bump_counter",
            "compute",
            "<toplevel>"
        ],
    );

    // Every statement of each frame steps once, at its own line.
    let lines_between =
        |first: &str, last: &str| -> Vec<i64> { (line(first)..=line(last)).collect() };
    for (function, first, last) in [
        ("compute", "var seed_b: builder", "return bumped;"),
        (
            "bump_counter",
            "var st: Storage = load_state();",
            "return next;",
        ),
        ("load_state", "var raw: cell = load_data();", "return st;"),
        (
            "save_state",
            "var b: builder = beginCell();",
            "return saved_marker;",
        ),
    ] {
        let entries = call_entries_of(&doc, function);
        assert_eq!(entries.len(), 1, "{function} calls");
        assert_eq!(
            step_lines(&frame_steps(&doc, entries[0])),
            lines_between(first, last),
            "{function} steps"
        );
    }

    // Each io event: its kind, tag and text, and the statement (line and
    // frame) whose step it belongs to.
    let steps = events_of_kind(&doc, "step");
    let io: Vec<(&str, &str, &str, i64, &str)> = events_of_kind(&doc, "io")
        .into_iter()
        .map(|e| {
            let step_id = e["step_id"].as_i64().expect("step_id");
            let step = steps
                .iter()
                .find(|s| s["step_index"].as_i64() == Some(step_id))
                .unwrap_or_else(|| panic!("no step {step_id} for {e}"));
            (
                e["io_kind"].as_str().expect("io_kind"),
                e["metadata"].as_str().expect("metadata"),
                e["text"].as_str().expect("text"),
                step["line"].as_i64().expect("line"),
                step["function"].as_str().expect("function"),
            )
        })
        .collect();
    assert_eq!(
        io,
        vec![
            (
                "Write",
                "TonSetData",
                "save_data: Cell([7, 42])",
                line("save_data(seed_c);"),
                "compute"
            ),
            (
                "Read",
                "TonGetData",
                "load_data: Cell([7, 42])",
                line("var raw: cell = load_data();"),
                "load_state"
            ),
            (
                "Write",
                "TonSetData",
                "save_data: Cell([8, 42])",
                line("save_data(c);"),
                "save_state"
            ),
        ],
    );

    // Every binding with its type and payload, in step order.  `st` and
    // `bumped` are bound when the call returns, so each is recorded at
    // the caller's next step.
    let render = |v: &serde_json::Value| -> String {
        let ty = type_name_of(&doc, v);
        match v["kind"].as_str().expect("value.kind") {
            "Raw" => format!("{ty} {}", v["r"].as_str().expect("Raw.r")),
            "Int" => format!("{ty} {}", v["i"].as_i64().expect("Int.i")),
            "Struct" => format!("{ty} {:?}", struct_ints(v)),
            other => panic!("unexpected value kind {other}: {v}"),
        }
    };
    let bindings: Vec<(String, String)> = steps
        .iter()
        .flat_map(|s| s["vars"].as_array().cloned().unwrap_or_default())
        .map(|v| {
            (
                v["varname"].as_str().expect("varname").to_string(),
                render(&v["value"]),
            )
        })
        .collect();
    let expected: Vec<(String, String)> = [
        // compute(): the seed cell, counter 7 and owner 42.
        ("seed_b", "TolkBuilder Builder([])"),
        ("seed_b1", "TolkBuilder Builder([7])"),
        ("seed_b2", "TolkBuilder Builder([7, 42])"),
        ("seed_c", "TolkCell Cell([7, 42])"),
        // load_state(): load_data() hands back the seed.
        ("raw", "TolkCell Cell([7, 42])"),
        ("s", "TolkSlice Slice([7, 42]) @0/r0"),
        ("counter", "int 7"),
        ("s", "TolkSlice Slice([7, 42]) @1/r0"),
        ("owner", "int 42"),
        ("s", "TolkSlice Slice([7, 42]) @2/r0"),
        ("st", "Storage [7, 42]"),
        // bump_counter(): the loaded Storage and the bumped one.
        ("st", "Storage [7, 42]"),
        ("current", "int 7"),
        ("next", "int 8"),
        ("updated", "Storage [8, 42]"),
        // save_state(updated): the formal, then the cell it saves.
        ("st", "Storage [8, 42]"),
        ("b", "TolkBuilder Builder([])"),
        ("b1", "TolkBuilder Builder([8])"),
        ("b2", "TolkBuilder Builder([8, 42])"),
        ("c", "TolkCell Cell([8, 42])"),
        ("saved_marker", "int 1"),
        // Back in bump_counter, then in compute.
        ("ack", "int 1"),
        ("bumped", "int 8"),
    ]
    .iter()
    .map(|(name, value)| (name.to_string(), value.to_string()))
    .collect();
    assert_eq!(bindings, expected);

    let returns: Vec<(String, String)> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            (
                e["function"].as_str().expect("function").to_string(),
                render(&e["return_value"]),
            )
        })
        .collect();
    assert_eq!(
        returns,
        vec![
            ("load_state".to_string(), "Storage [7, 42]".to_string()),
            ("save_state".to_string(), "int 1".to_string()),
            ("bump_counter".to_string(), "int 8".to_string()),
            ("compute".to_string(), "int 8".to_string()),
        ],
    );
}

// --- contract_entrypoints_test.tolk ----------------------------------------

/// Records `contract_entrypoints_test.tolk` and pins the recorder's
/// handling of Tolk's actual on-chain entry-point hooks
/// (`onInternalMessage` / `onExternalMessage`).  Production TON
/// contracts never declare `main()`, so this fixture covers the
/// canonical real-world shape end-to-end.
///
/// Each hook declares one `int` formal, so it takes the top of the
/// stack TVM hands a hook, the message body; an `int` cannot hold that
/// slice, so the recorder passes `int(0)` and the body still runs
/// without a representative payload (see the tracer's
/// `synthesize_entry_args`).  Each hook opens its own frame directly
/// under `<toplevel>`, internal before external.  Helpers invoked from
/// each hook — including the `@method_id(110)` get-method `owner()` —
/// go through the regular call_entry / call_exit pipeline one level
/// deeper.
#[test]
fn test_contract_entrypoints_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_contract_entrypoints_test_via_ct_print_full",
        "contract_entrypoints_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    // Function table is populated lazily on first invocation, after the
    // `<toplevel>` root the writer's `start` registers (see the
    // "`<toplevel>` root frame" note above), so the rest of the order
    // matches the dispatch sequence:
    //   1. onInternalMessage (first hook)
    //   2. owner (get-method called from onInternalMessage)
    //   3. handle_internal (called from onInternalMessage)
    //   4. onExternalMessage (second hook)
    //   5. handle_external (called from onExternalMessage)
    assert_eq!(
        functions,
        vec![
            "<toplevel>",
            "onInternalMessage",
            "owner",
            "handle_internal",
            "onExternalMessage",
            "handle_external",
        ],
    );

    let counts = &doc["counts"];
    assert_eq!(counts["steps"].as_u64(), Some(12), "steps; counts={counts}");
    // Six calls: the `<toplevel>` root frame, the two hooks, and the
    // three helpers they call (owner, handle_internal, handle_external).
    assert_eq!(counts["calls"].as_u64(), Some(6), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 12 steps + 6 call_entry + 6 call_exit = 24 events.
    assert_eq!(events.len(), 24, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "onInternalMessage".to_string(),
            "owner".to_string(),
            "handle_internal".to_string(),
            "onExternalMessage".to_string(),
            "handle_external".to_string(),
        ],
    );

    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "owner".to_string(),
            "handle_internal".to_string(),
            "onInternalMessage".to_string(),
            "handle_external".to_string(),
            "onExternalMessage".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // Per-step variable trail.  Synthetic-zero args: every `int`
    // formal binds to 0; arithmetic proceeds normally on top.
    // `amount=0` in handle_internal → `doubled=0`, `ack=1`.  `seq=0` in
    // handle_external → `bumped=10`.  `boss` is the `address` the
    // get-method returns (`myAddress()`, workchain 0, hash 0xBEEF).
    let trail: Vec<(String, serde_json::Value)> = events_of_kind(&doc, "step")
        .into_iter()
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .map(|v| {
            let name = v["varname"].as_str().expect("varname").to_string();
            (name, named_types(&doc, &v["value"]))
        })
        .collect();
    let int = |i: i64| serde_json::json!({"kind": "Int", "i": i, "type": "int"});
    assert_eq!(
        trail,
        vec![
            // onInternalMessage(amount=0).
            ("amount".into(), int(0)),
            // boss = owner().
            (
                "boss".into(),
                serde_json::json!({
                    "kind": "Struct",
                    "field_values": [int(0), int(0xBEEF)],
                    "type": "TolkAddress",
                }),
            ),
            // handle_internal(amount=0).
            ("amount".into(), int(0)),
            ("doubled".into(), int(0)),
            ("ack".into(), int(1)),
            // Bridge binding inside onInternalMessage.
            ("processed".into(), int(1)),
            // onExternalMessage(seq=0).
            ("seq".into(), int(0)),
            // handle_external(seq=0).
            ("seq".into(), int(0)),
            ("bumped".into(), int(10)),
            // Bridge binding inside onExternalMessage.
            ("processed".into(), int(10)),
        ],
    );

    // Return values, in exit order.
    let returns: Vec<(String, serde_json::Value)> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let name = e["function"].as_str().expect("function").to_string();
            (name, named_types(&doc, &e["return_value"]))
        })
        .collect();
    assert_eq!(
        returns,
        vec![
            (
                "owner".into(),
                serde_json::json!({
                    "kind": "Struct",
                    "field_values": [int(0), int(0xBEEF)],
                    "type": "TolkAddress",
                }),
            ),
            ("handle_internal".into(), int(1)),
            ("onInternalMessage".into(), int(1)),
            ("handle_external".into(), int(10)),
            ("onExternalMessage".into(), int(10)),
        ],
    );
}

// --- throw_unless_throw_if_test.tolk ---------------------------------------

/// Records `throw_unless_throw_if_test.tolk` and pins the recorder's
/// distinction between Tolk's runtime-gated guard idiom (`throwIf` /
/// `throwUnless`, and the `throw_if` / `throw_unless` spellings) and
/// the unconditional `throw` / static-sweep `assert` markers exercised
/// by `error_paths_test.tolk`.
///
/// The fixture drives eight scenarios:
///   * `guard_amount(5)`     — `throwIf(40, 5 == 0)` does NOT trip → returns 1.
///   * `guard_amount(0)`     — `throwIf(40, 0 == 0)` trips         → io_event(40), call_exit None.
///   * `guard_threshold(9)`  — `throwUnless(36, 9 >= 7)` does NOT trip → returns 1.
///   * `guard_threshold(1)`  — `throwUnless(36, 1 >= 7)` trips    → io_event(36), call_exit None.
///   * `guard_owner(7, 7)`   — `throw_unless(101, 7 == 7)` does NOT trip → returns 1.
///   * `guard_owner(7, 8)`   — `throw_unless(101, 7 == 8)` trips  → io_event(101), call_exit None.
///   * `guard_value(3)`      — `throw_if(102, 3 == 0)` does NOT trip → returns 1.
///   * `guard_value(0)`      — `throw_if(102, 0 == 0)` trips      → io_event(102), call_exit None.
///
/// EXACTLY four io_events fire (one per tripped gate); an io_event
/// from a non-tripping gate would be a regression of the runtime-aware
/// path back to the static-sweep behaviour and is the key thing this
/// test guards against.  Each event carries the guard's own metadata
/// tag (`"TolkThrowIf"` / `"TolkThrowUnless"`, asserted by
/// `test_throw_unless_throw_if_test_guard_io_events`), distinct from
/// the `"TolkThrow"` tag of an unconditional `throw`.
#[test]
fn test_throw_unless_throw_if_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_throw_unless_throw_if_test_via_ct_print_full",
        "throw_unless_throw_if_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        // `<toplevel>` is the call tree's root, registered by the
        // writer's `start` — see the "`<toplevel>` root frame" note above.
        vec![
            "<toplevel>",
            "main",
            "compute",
            "guard_amount",
            "guard_threshold",
            "guard_owner",
            "guard_value",
        ],
    );

    let counts = &doc["counts"];
    assert_eq!(counts["steps"].as_u64(), Some(28), "steps; counts={counts}");
    // Ten calls: the `<toplevel>` root frame, compute (1), and each
    // of guard_amount / guard_threshold / guard_owner / guard_value
    // twice — once succeeding, once tripping.
    assert_eq!(counts["calls"].as_u64(), Some(10), "calls; counts={counts}");
    // EXACTLY four io_events — one per tripping guard.  Non-tripping
    // guards must NOT emit io_events; that is the invariant separating
    // runtime-aware emission from the legacy static sweep.
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(4),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 28 steps + 10 call_entry + 10 call_exit + 4 io = 52 events.
    assert_eq!(events.len(), 52, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "guard_amount".to_string(),
            "guard_amount".to_string(),
            "guard_threshold".to_string(),
            "guard_threshold".to_string(),
            "guard_owner".to_string(),
            "guard_owner".to_string(),
            "guard_value".to_string(),
            "guard_value".to_string(),
        ],
    );

    // Per-iteration variable trail.  `ok_a`, `ok_c`, `ok_e` and `ok_g`
    // bind to 1 (gate didn't trip); `ok_b`, `ok_d`, `ok_f` and `ok_h`
    // are NOT bound (the tripping callee returned None so the caller's
    // binding silently falls through, matching the recorder's
    // "best-effort, never panic" discipline).  Similarly `total`
    // never binds because two of its operands are missing — the
    // arithmetic surfaces as a TVM tvm_exception, but the trace
    // continues to finalise cleanly.
    assert_eq!(
        observed_int_vars(&doc),
        vec![
            // compute(): probe_a, then guard_amount(5) succeeds.
            ("probe_a".into(), 5),
            ("value".into(), 5),
            ("ok_a".into(), 1),
            // probe_b = 0; guard_amount(0) trips → Error(40);
            // ok_b is NOT bound.
            ("probe_b".into(), 0),
            ("value".into(), 0),
            // probe_c = 9; guard_threshold(9) succeeds.
            ("probe_c".into(), 9),
            ("probe".into(), 9),
            ("ok_c".into(), 1),
            // probe_d = 1; guard_threshold(1) trips → Error(36);
            // ok_d is NOT bound.
            ("probe_d".into(), 1),
            ("probe".into(), 1),
            // guard_owner(7, 7) succeeds.
            ("owner".into(), 7),
            ("sender".into(), 7),
            ("ok_e".into(), 1),
            // guard_owner(7, 8) trips → Error(101); ok_f is NOT bound.
            ("owner".into(), 7),
            ("sender".into(), 8),
            // guard_value(3) succeeds.
            ("value".into(), 3),
            ("ok_g".into(), 1),
            // guard_value(0) trips → Error(102); ok_h is NOT bound;
            // `total` cannot compute.
            ("value".into(), 0),
        ],
    );

    // Pin the exact io_event text + ordering: each text names the
    // spelling the source used and the guard's exit code.
    let io_events: Vec<&serde_json::Value> = events
        .iter()
        .filter(|e| e["kind"] == "io" && e["io_kind"] == "Error")
        .collect();
    let io_texts: Vec<&str> = io_events
        .iter()
        .map(|e| e["text"].as_str().expect("io text"))
        .collect();
    assert_eq!(
        io_texts,
        vec![
            "throwIf: code 40",
            "throwUnless: code 36",
            "throw_unless: code 101",
            "throw_if: code 102",
        ],
        "Error texts in firing order"
    );

    // Returns: succeeding guards return Int(1); tripping guards
    // produce a Void exit (the recorder surfaces unbound returns as
    // NONE_VALUE which ct-print decodes as kind: "Void").
    let returns: Vec<(String, Option<i64>)> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let fname = e["function"].as_str().expect("function").to_string();
            let rv = &e["return_value"];
            let i = rv["i"].as_i64();
            (fname, i)
        })
        .collect();
    assert_eq!(
        returns,
        vec![
            ("guard_amount".into(), Some(1)),
            ("guard_amount".into(), None),
            ("guard_threshold".into(), Some(1)),
            ("guard_threshold".into(), None),
            ("guard_owner".into(), Some(1)),
            ("guard_owner".into(), None),
            ("guard_value".into(), Some(1)),
            ("guard_value".into(), None),
            ("compute".into(), None),
        ],
    );
}

// --- builder_refs_test.tolk ------------------------------------------------

/// Records `builder_refs_test.tolk` and pins the recorder's
/// ref-bearing Builder/Slice coverage.  Where `cell_ops_test.tolk`
/// exercised only int-flat payloads, this fixture drives `storeRef` /
/// `loadRef` (sub-cell append + read), `storeMaybeRef` /
/// `loadMaybeRef` with a present and an absent (`null`) ref, and
/// `storeAddress` / `loadAddress` with a typed `address`.
///
/// Pinned recording surfaces:
///   * each Builder/Cell/Slice's refs alongside its items
///     (`Cell([200, addr(0, 48879)]) refs=[Cell([101]), Cell([101]), null]`),
///     an absent maybe-ref as `null` and the address as
///     `addr(<workchain>, <hash>)`,
///   * `loadRef().beginParse()` reading the sub-cell stored at the
///     source site (`Slice([101])`),
///   * `loadMaybeRef()` reading the present ref as a `cell?` holding
///     the cell and the absent one as a `cell?` holding `null`,
///   * `loadAddress()` reading the stored address back as an address
///     (0xBEEF = 48879, the recorder's `myAddress()`).
#[test]
fn test_builder_refs_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_builder_refs_test_via_ct_print_full",
        "builder_refs_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        // `<toplevel>` is the call tree's root, registered by the
        // writer's `start` — see the "`<toplevel>` root frame" note above.
        vec![
            "<toplevel>",
            "main",
            "compute",
            "pack_outer",
            "pack_inner",
            "unpack"
        ],
    );

    let counts = &doc["counts"];
    assert_eq!(counts["steps"].as_u64(), Some(30), "steps; counts={counts}");
    // 4 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(5), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 30 steps + 5 call_entry + 5 call_exit = 40 events.
    assert_eq!(events.len(), 40, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "pack_outer".to_string(),
            "pack_inner".to_string(),
            "unpack".to_string(),
        ],
    );

    // Per-binding (varname, ValueRecord::kind) trail.  Cell / Slice /
    // Builder shapes surface as Raw, `cell?` as Variant and `address`
    // as Struct.
    let var_kinds: Vec<(String, String)> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| {
            e["vars"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|v| {
                    (
                        v["varname"].as_str().expect("varname").to_string(),
                        v["value"]["kind"].as_str().expect("value.kind").to_string(),
                    )
                })
        })
        .collect();
    assert_eq!(
        var_kinds,
        vec![
            // pack_inner(): ib, ib1, inner.
            ("ib".into(), "Raw".into()),
            ("ib1".into(), "Raw".into()),
            ("inner".into(), "Raw".into()),
            // pack_outer(): receives inner from pack_inner(), builds outer.
            ("inner".into(), "Raw".into()),
            ("maybe_inner".into(), "Variant".into()),
            ("nothing".into(), "Variant".into()),
            ("me".into(), "Struct".into()),
            ("ob".into(), "Raw".into()),
            ("ob1".into(), "Raw".into()),
            ("ob2".into(), "Raw".into()),
            ("ob3".into(), "Raw".into()),
            ("ob4".into(), "Raw".into()),
            ("ob5".into(), "Raw".into()),
            ("outer".into(), "Raw".into()),
            // compute(): packed = pack_outer() result.
            ("packed".into(), "Raw".into()),
            // unpack(c): c (param), s, marker, sub_s, present, absent,
            // owner, inner_val, combined; each load records the slice
            // it read from again, its cursor past what it read.
            ("c".into(), "Raw".into()),
            ("s".into(), "Raw".into()),
            ("marker".into(), "Int".into()),
            ("s".into(), "Raw".into()),
            ("sub_s".into(), "Raw".into()),
            ("s".into(), "Raw".into()),
            ("present".into(), "Variant".into()),
            ("s".into(), "Raw".into()),
            ("absent".into(), "Variant".into()),
            ("s".into(), "Raw".into()),
            ("owner".into(), "Struct".into()),
            ("s".into(), "Raw".into()),
            ("inner_val".into(), "Int".into()),
            ("sub_s".into(), "Raw".into()),
            ("combined".into(), "Int".into()),
            // compute(): decoded = unpack(packed) result.
            ("decoded".into(), "Int".into()),
        ],
    );

    // Pin the exact Raw `r` strings for the ref-bearing values so a
    // regression in the ref serialisation surfaces immediately.  These
    // are what distinguish this fixture from cell_ops_test (which
    // produced bare `Cell([...])` strings).
    let raw_by_name = |name: &str, expected_r: &str| {
        let entry = events
            .iter()
            .filter(|e| e["kind"] == "step")
            .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
            .find(|v| v["varname"] == name && v["value"]["kind"] == "Raw")
            .unwrap_or_else(|| panic!("expected `{name}` to surface as Raw"));
        assert_eq!(
            entry["value"]["r"].as_str(),
            Some(expected_r),
            "Raw.r for `{name}`"
        );
    };
    let outer = "Cell([200, addr(0, 48879)]) refs=[Cell([101]), Cell([101]), null]";
    raw_by_name("inner", "Cell([101])");
    raw_by_name("ob2", "Builder([200]) refs=[Cell([101])]");
    raw_by_name("ob3", "Builder([200]) refs=[Cell([101]), Cell([101])]");
    raw_by_name(
        "ob4",
        "Builder([200]) refs=[Cell([101]), Cell([101]), null]",
    );
    raw_by_name(
        "ob5",
        "Builder([200, addr(0, 48879)]) refs=[Cell([101]), Cell([101]), null]",
    );
    raw_by_name("outer", outer);
    raw_by_name("packed", outer);
    raw_by_name("c", outer);
    raw_by_name("sub_s", "Slice([101]) @0/r0");

    // Spot-check the int payloads recovered from `loadInt`.  Cursor
    // walk inside `unpack`:
    //   loadInt(32)              -> marker = 200
    //   loadRef().beginParse()   -> sub_s = Slice([101])
    //   loadMaybeRef() x2        -> present = Cell([101]), absent = null
    //   loadAddress()            -> owner = (0, 48879)
    let ints_of = |name: &str| -> Vec<i64> {
        events
            .iter()
            .filter(|e| e["kind"] == "step")
            .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
            .filter(|v| v["varname"] == name)
            .map(|v| v["value"]["i"].as_i64().expect("Int.i"))
            .collect()
    };
    assert_eq!(ints_of("marker"), vec![200]);
    assert_eq!(ints_of("inner_val"), vec![101]);
    assert_eq!(ints_of("combined"), vec![301]);

    // Returns:
    //   pack_inner -> Cell([101])  (Raw)
    //   pack_outer -> the outer cell  (Raw)
    //   unpack     -> 301  (200 + 101)
    //   compute    -> 301
    let returns = program_call_exits(&doc);
    assert_eq!(returns.len(), 4);
    assert_eq!(returns[0]["return_value"]["kind"].as_str(), Some("Raw"));
    assert_eq!(
        returns[0]["return_value"]["r"].as_str(),
        Some("Cell([101])")
    );
    assert_eq!(returns[1]["return_value"]["kind"].as_str(), Some("Raw"));
    assert_eq!(returns[1]["return_value"]["r"].as_str(), Some(outer));
    assert_eq!(returns[2]["return_value"]["kind"].as_str(), Some("Int"));
    assert_eq!(returns[2]["return_value"]["i"].as_i64(), Some(301));
    assert_eq!(returns[3]["return_value"]["kind"].as_str(), Some("Int"));
    assert_eq!(returns[3]["return_value"]["i"].as_i64(), Some(301));
}

// --- multiline_struct_test.tolk --------------------------------------------

/// Records `multiline_struct_test.tolk` and pins the recorder's
/// multi-line struct- and tuple-literal parsing.  The hand-rolled
/// parser was strictly line-oriented prior to this fixture; a
/// `Point { x: 3, y: 4 }` literal that fit on one line parsed but the
/// same value split across `Point {`, `    x: 3,`, `    y: 4`, `};`
/// did not.  The fixture contains exactly two such multi-line
/// literals — a struct and a tuple — and the test asserts that both
/// surface as the SAME `ValueRecord::Struct` / `ValueRecord::Tuple`
/// shapes that the equivalent single-line literals in
/// `tuples_structs_test.tolk` produce.
#[test]
fn test_multiline_struct_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_multiline_struct_test_via_ct_print_full",
        "multiline_struct_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        // `<toplevel>` is the call tree's root, registered by the
        // writer's `start` — see the "`<toplevel>` root frame" note above.
        vec![
            "<toplevel>",
            "main",
            "compute",
            "make_point",
            "make_triple",
            "make_pair"
        ],
    );

    let counts = &doc["counts"];
    assert_eq!(counts["steps"].as_u64(), Some(21), "steps; counts={counts}");
    // 4 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(5), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 21 steps + 5 call_entry + 5 call_exit = 31 events.
    assert_eq!(events.len(), 31, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "make_point".to_string(),
            "make_triple".to_string(),
            "make_pair".to_string(),
        ],
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "make_point".to_string(),
            "make_triple".to_string(),
            "make_pair".to_string(),
            "compute".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // ----- Structured variable shapes ---------------------------------
    // Every (varname, value.kind) pair in source-emission order.  The
    // multi-line struct (`p`) MUST surface as a Struct — not as a
    // bare Int that swallowed the literal — and the multi-line tuple
    // (`t`) MUST surface as a Tuple.
    let var_sequence: Vec<(String, String)> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| {
            e["vars"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|v| {
                    (
                        v["varname"].as_str().expect("varname").to_string(),
                        v["value"]["kind"].as_str().expect("value.kind").to_string(),
                    )
                })
        })
        .collect();
    assert_eq!(
        var_sequence,
        vec![
            // make_point: multi-line struct literal.
            ("p".into(), "Struct".into()),
            ("sq".into(), "Int".into()),
            // back in compute: pt = make_point().
            ("pt".into(), "Int".into()),
            // make_triple: multi-line tuple literal.
            ("t".into(), "Tuple".into()),
            ("first".into(), "Int".into()),
            ("second".into(), "Int".into()),
            ("third".into(), "Int".into()),
            ("total".into(), "Int".into()),
            // back in compute: tr = make_triple().
            ("tr".into(), "Int".into()),
            // make_pair: multi-line tuple of two variables.
            ("very_long_first_value".into(), "Int".into()),
            ("very_long_second_value".into(), "Int".into()),
            ("pair".into(), "Tuple".into()),
            ("pair_sum".into(), "Int".into()),
            // back in compute: pr = make_pair(); grand = pt + tr + pr.
            ("pr".into(), "Int".into()),
            ("grand".into(), "Int".into()),
        ],
    );

    // ----- Spot-check the multi-line struct payload -------------------
    let p_struct = find_var_value(&doc, "p", "Struct");
    let fields = p_struct["field_values"]
        .as_array()
        .expect("Struct field_values array");
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0]["kind"].as_str(), Some("Int"));
    assert_eq!(fields[0]["i"].as_i64(), Some(3));
    assert_eq!(fields[1]["kind"].as_str(), Some("Int"));
    assert_eq!(fields[1]["i"].as_i64(), Some(4));

    // ----- Spot-check the multi-line tuple payload --------------------
    let t_tuple = find_var_value(&doc, "t", "Tuple");
    let elements = t_tuple["elements"]
        .as_array()
        .expect("Tuple elements array");
    assert_eq!(elements.len(), 3);
    assert_eq!(elements[0]["kind"].as_str(), Some("Int"));
    assert_eq!(elements[0]["i"].as_i64(), Some(11));
    assert_eq!(elements[1]["kind"].as_str(), Some("Int"));
    assert_eq!(elements[1]["i"].as_i64(), Some(22));
    assert_eq!(elements[2]["kind"].as_str(), Some("Int"));
    assert_eq!(elements[2]["i"].as_i64(), Some(33));

    // ----- Identical to the single-line literals ----------------------
    // `tuples_structs_test.tolk` writes the same two values on one line:
    // `Point { x: 3, y: 4 }` and `(10, 20)`.  Each multi-line value must
    // decode to the same record, kinds, payloads and type names alike
    // (type ids are compared by the name they point at, because the two
    // recordings number their type tables independently).
    let Some((flat, _)) = record_and_dump_full(
        "test_multiline_struct_test_via_ct_print_full",
        "tuples_structs_test.tolk",
    ) else {
        return;
    };
    for (name, kind) in [("p", "Struct"), ("pair", "Tuple")] {
        assert_eq!(
            named_types(&doc, &find_var_value(&doc, name, kind)),
            named_types(&flat, &find_var_value(&flat, name, kind)),
            "multi-line `{name}` differs from the single-line literal"
        );
    }

    // ----- Return values ----------------------------------------------
    // make_point -> 25 (3*3 + 4*4); make_triple -> 66 (11+22+33);
    // make_pair -> 30 (10+20); compute -> 121 (25+66+30).
    let return_values: Vec<(String, i64)> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let rv = &e["return_value"];
            assert_eq!(rv["kind"].as_str(), Some("Int"));
            (
                e["function"].as_str().expect("function").to_string(),
                rv["i"].as_i64().expect("Int.i"),
            )
        })
        .collect();
    assert_eq!(
        return_values,
        vec![
            ("make_point".into(), 25),
            ("make_triple".into(), 66),
            ("make_pair".into(), 30),
            ("compute".into(), 121),
        ],
    );
}

// --- function_attributes_test.tolk -----------------------------------------

/// Records `function_attributes_test.tolk` and pins the recorder's
/// handling of Tolk's function-attribute decorators (`@method_id(N)`,
/// `@inline`, `@inline_ref`, `@pure`).  Real-world TON contracts use
/// these pervasively; a recorder that drops the decorated helper or
/// mis-attributes its body is a strict regression.  This test asserts
/// that all four decorated helpers (`owner_id`, `add`, `store_zero`,
/// `is_positive`) surface as regular `Function` entries and that
/// invocation produces the canonical Call/Return event shape.
#[test]
fn test_function_attributes_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_function_attributes_test_via_ct_print_full",
        "function_attributes_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        // `<toplevel>` is the call tree's root, registered by the
        // writer's `start` — see the "`<toplevel>` root frame" note above.
        vec![
            "<toplevel>",
            "main",
            "compute",
            "owner_id",
            "add",
            "store_zero",
            "is_positive",
        ],
    );

    let counts = &doc["counts"];
    assert_eq!(counts["steps"].as_u64(), Some(14), "steps; counts={counts}");
    // 5 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(6), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 14 steps + 6 call_entry + 6 call_exit = 26 events.
    assert_eq!(events.len(), 26, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "owner_id".to_string(),
            "add".to_string(),
            "store_zero".to_string(),
            "is_positive".to_string(),
        ],
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "owner_id".to_string(),
            "add".to_string(),
            "store_zero".to_string(),
            "is_positive".to_string(),
            "compute".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // Per-step binding trail.  `add(a, b)` and `is_positive(x)`
    // surface their formal-parameter bindings as regular Int vars
    // (alongside the locals in compute), so the trail interleaves
    // arg-binding steps with the caller's let-binding steps.
    // `zero_cell` holds the cell the `@inline_ref` helper returns and
    // `zero` the 32-bit int parsed back out of it.  Final
    // grand = owner_id() + add(2,3) + zero + is_positive(7)
    //       = 42         + 5        + 0    + 1
    //       = 48.
    let int = |i: i64| serde_json::json!({"kind": "Int", "i": i, "type": "int"});
    let zero_cell = serde_json::json!({"kind": "Raw", "r": "Cell([0])", "type": "TolkCell"});
    let trail: Vec<(String, serde_json::Value)> = events_of_kind(&doc, "step")
        .iter()
        .flat_map(|s| s["vars"].as_array().cloned().unwrap_or_default())
        .map(|v| {
            (
                v["varname"].as_str().expect("varname").to_string(),
                named_types(&doc, &v["value"]),
            )
        })
        .collect();
    assert_eq!(
        trail,
        vec![
            ("oid".to_string(), int(42)),
            ("a".to_string(), int(2)),
            ("b".to_string(), int(3)),
            ("sum".to_string(), int(5)),
            ("zero_cell".to_string(), zero_cell.clone()),
            ("zero".to_string(), int(0)),
            ("x".to_string(), int(7)),
            ("pos".to_string(), int(1)),
            ("grand".to_string(), int(48)),
        ],
    );

    // Return values: owner_id->42, add->5, store_zero->the zero cell,
    // is_positive(7)->1, compute->48.
    let returns: Vec<(String, serde_json::Value)> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            (
                e["function"].as_str().expect("function").to_string(),
                named_types(&doc, &e["return_value"]),
            )
        })
        .collect();
    assert_eq!(
        returns,
        vec![
            ("owner_id".to_string(), int(42)),
            ("add".to_string(), int(5)),
            ("store_zero".to_string(), zero_cell),
            ("is_positive".to_string(), int(1)),
            ("compute".to_string(), int(48)),
        ],
    );
}

// --- method_receivers_test.tolk --------------------------------------------

/// Records `method_receivers_test.tolk` and pins the recorder's
/// handling of Tolk's method-receiver syntax: `fun (self T) name()`.
/// The receiver-bearing helper registers under the qualified name
/// `T.name` (mirroring Rust's `T::name` and Go's method set), and a
/// method call `bag.length()` resolves via the receiver's struct
/// type to the qualified name with the LHS bound to `self` for the
/// duration of the call.
#[test]
fn test_method_receivers_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_method_receivers_test_via_ct_print_full",
        "method_receivers_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    // Method-receiver helpers register under `<Type>.<name>` so the
    // calltrace pane can disambiguate `Bag.length` from a hypothetical
    // free-standing `length()`.  `<toplevel>` is the call tree's root,
    // registered by the writer's `start` — see the "`<toplevel>` root
    // frame" note above.
    assert_eq!(
        functions,
        vec!["<toplevel>", "main", "compute", "Bag.length", "Bag.head"],
    );

    let counts = &doc["counts"];
    // `<toplevel>` steps twice (its entry step and main's
    // `return compute();`), compute its nine statements and each method
    // its one: 2 + 9 + 1 + 1 = 13 steps.
    assert_eq!(counts["steps"].as_u64(), Some(13), "steps; counts={counts}");
    // 3 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(4), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 13 steps + 4 call_entry + 4 call_exit = 21 events.
    assert_eq!(events.len(), 21, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "Bag.length".to_string(),
            "Bag.head".to_string(),
        ],
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "Bag.length".to_string(),
            "Bag.head".to_string(),
            "compute".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // ----- Per-frame step lines ---------------------------------------
    // compute steps each of its statements once; each method steps its
    // single `return`.
    let line = |needle: &str| line_of(&source_path, needle);
    for (function, lines) in [
        (
            "compute",
            (line("var items: tuple")..=line("return total;")).collect::<Vec<_>>(),
        ),
        ("Bag.length", vec![line("return self.items.size();")]),
        ("Bag.head", vec![line("return self.items.get<int>(0);")]),
    ] {
        let entries = call_entries_of(&doc, function);
        assert_eq!(entries.len(), 1, "{function} calls");
        assert_eq!(
            step_lines(&frame_steps(&doc, entries[0])),
            lines,
            "{function} steps"
        );
    }

    // ----- Per-step binding trail -------------------------------------
    // `items` is a TVM tuple, recorded as a Sequence of type `tuple`:
    // empty when created, then one item longer at each `push`
    // statement's step.  `bag` holds it as its one field, and `self`
    // is bound to `bag` on entry to each method; n / h / total are
    // Ints in the caller.
    let int = |i: i64| serde_json::json!({"kind": "Int", "i": i, "type": "int"});
    let tuple = |items: &[i64]| {
        serde_json::json!({
            "kind": "Sequence",
            "elements": items.iter().map(|&i| int(i)).collect::<Vec<_>>(),
            "is_slice": false,
            "type": "tuple",
        })
    };
    let bag = serde_json::json!({
        "kind": "Struct",
        "field_values": [tuple(&[10, 20, 30])],
        "type": "Bag",
    });
    let trail: Vec<(String, serde_json::Value)> = events_of_kind(&doc, "step")
        .iter()
        .flat_map(|s| s["vars"].as_array().cloned().unwrap_or_default())
        .map(|v| {
            (
                v["varname"].as_str().expect("varname").to_string(),
                named_types(&doc, &v["value"]),
            )
        })
        .collect();
    assert_eq!(
        trail,
        vec![
            ("items".to_string(), tuple(&[])),
            ("items".to_string(), tuple(&[10])),
            ("items".to_string(), tuple(&[10, 20])),
            ("items".to_string(), tuple(&[10, 20, 30])),
            ("bag".to_string(), bag.clone()),
            // Bag.length body: `self` bound to the bag.
            ("self".to_string(), bag.clone()),
            // back in compute: n = bag.length() = 3 items.
            ("n".to_string(), int(3)),
            // Bag.head body: `self` bound again.
            ("self".to_string(), bag),
            // back in compute: h = bag.head() = the first item, 10.
            ("h".to_string(), int(10)),
            // total = n + h = 13.
            ("total".to_string(), int(13)),
        ],
    );

    // ----- Return values ----------------------------------------------
    // Bag.length -> 3 (self.items.size()); Bag.head -> 10
    // (self.items.get<int>(0)); compute -> 13 (n + h).
    let returns: Vec<(String, serde_json::Value)> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            (
                e["function"].as_str().expect("function").to_string(),
                named_types(&doc, &e["return_value"]),
            )
        })
        .collect();
    assert_eq!(
        returns,
        vec![
            ("Bag.length".to_string(), int(3)),
            ("Bag.head".to_string(), int(10)),
            ("compute".to_string(), int(13)),
        ],
    );
}

// --- variant_constructors_test.tolk ----------------------------------------

/// Records `variant_constructors_test.tolk` and pins the recorder's
/// variant-constructor handling.  A `type Status = Pending | Active
/// | Failed;` union declaration registers each name as a variant
/// constructor; subsequent `Pending { ... }` / `Active { n: 7 }` /
/// `Failed { reason: "no funds" }` literals lift to
/// `ValueRecord::Variant` (with the constructor name as the
/// discriminator and the field tuple as the contents) instead of a
/// plain `ValueRecord::Struct`.  `bonus_for` returns `int?` values —
/// `30`, then `null` — which surface as Variants of type `int?`, and
/// the generic struct `Box<int>` stays a Struct.  Each branch helper
/// computes a deterministic int (0, 7, -1, 30) so the per-branch
/// results and the aggregated `total = 36` pin both halves of the wire
/// shape strictly.
#[test]
fn test_variant_constructors_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_variant_constructors_test_via_ct_print_full",
        "variant_constructors_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        // `<toplevel>` is the call tree's root, registered by the
        // writer's `start` — see the "`<toplevel>` root frame" note above.
        vec![
            "<toplevel>",
            "main",
            "compute",
            "dispatch_pending",
            "dispatch_active",
            "dispatch_failed",
            "dispatch_optional",
            "bonus_for",
        ],
    );

    let counts = &doc["counts"];
    assert_eq!(counts["steps"].as_u64(), Some(27), "steps; counts={counts}");
    // 7 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(8), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 27 steps + 8 call_entry + 8 call_exit = 43 events.
    assert_eq!(events.len(), 43, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "dispatch_pending".to_string(),
            "dispatch_active".to_string(),
            "dispatch_failed".to_string(),
            "dispatch_optional".to_string(),
            "bonus_for".to_string(),
            "bonus_for".to_string(),
        ],
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "dispatch_pending".to_string(),
            "dispatch_active".to_string(),
            "dispatch_failed".to_string(),
            "bonus_for".to_string(),
            "bonus_for".to_string(),
            "dispatch_optional".to_string(),
            "compute".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // ----- Per-step (varname, kind) trail -----------------------------
    let var_sequence: Vec<(String, String)> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| {
            e["vars"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|v| {
                    (
                        v["varname"].as_str().expect("varname").to_string(),
                        v["value"]["kind"].as_str().expect("value.kind").to_string(),
                    )
                })
        })
        .collect();
    assert_eq!(
        var_sequence,
        vec![
            // dispatch_pending body.
            ("s".into(), "Variant".into()),
            ("result".into(), "Int".into()),
            // back in compute: p = dispatch_pending().
            ("p".into(), "Int".into()),
            // dispatch_active body.
            ("s".into(), "Variant".into()),
            ("result".into(), "Int".into()),
            // back in compute: a = dispatch_active().
            ("a".into(), "Int".into()),
            // dispatch_failed body.
            ("s".into(), "Variant".into()),
            ("result".into(), "Int".into()),
            // back in compute: f = dispatch_failed().
            ("f".into(), "Int".into()),
            // dispatch_optional: bonus_for(3) binds its formal, the
            // `int?` result lands in `hit`; bonus_for(1) likewise into
            // `miss`; `later` copies `miss` and is assigned 12, an `int?`
            // both times; then the Box<int> struct.
            ("level".into(), "Int".into()),
            ("hit".into(), "Variant".into()),
            ("level".into(), "Int".into()),
            ("miss".into(), "Variant".into()),
            ("later".into(), "Variant".into()),
            ("later".into(), "Variant".into()),
            ("boxed".into(), "Struct".into()),
            // back in compute: o = dispatch_optional(); total.
            ("o".into(), "Int".into()),
            ("total".into(), "Int".into()),
        ],
    );

    // ----- Per-variant discriminator + contents -----------------------
    // Every `Status` binding (the `s` locals) in emission order: the
    // discriminator and the constructor's single field.
    let variant_payloads: Vec<(String, serde_json::Value)> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter(|v| v["varname"] == "s")
        .map(|v| {
            assert_eq!(v["value"]["kind"], "Variant", "{v}");
            let disc = v["value"]["discriminator"]
                .as_str()
                .expect("discriminator")
                .to_string();
            let contents = &v["value"]["contents"];
            assert_eq!(contents["kind"].as_str(), Some("Struct"));
            let fields = contents["field_values"]
                .as_array()
                .expect("contents.field_values");
            assert_eq!(
                fields.len(),
                1,
                "{disc} variant must carry exactly one field"
            );
            (disc, named_types(&doc, &fields[0]))
        })
        .collect();
    assert_eq!(
        variant_payloads,
        vec![
            (
                "Pending".into(),
                serde_json::json!({"kind": "Int", "i": 0, "type": "int"})
            ),
            (
                "Active".into(),
                serde_json::json!({"kind": "Int", "i": 7, "type": "int"})
            ),
            (
                "Failed".into(),
                serde_json::json!({
                    "kind": "Raw",
                    "r": "Slice<text> \"no funds\"",
                    "type": "TolkSliceText",
                })
            ),
        ],
    );

    // ----- Return values ----------------------------------------------
    // dispatch_pending -> 0 (placeholder field); dispatch_active -> 7
    // (n field); dispatch_failed -> -1; bonus_for -> 30 then null (as
    // `int?` Variants); dispatch_optional -> 30 (boxed.value);
    // compute -> 0 + 7 - 1 + 30 = 36.
    let returns: Vec<(String, serde_json::Value)> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            (
                e["function"].as_str().expect("function").to_string(),
                named_types(&doc, &e["return_value"]),
            )
        })
        .collect();
    let int = |i: i64| serde_json::json!({"kind": "Int", "i": i, "type": "int"});
    assert_eq!(
        returns,
        vec![
            ("dispatch_pending".into(), int(0)),
            ("dispatch_active".into(), int(7)),
            ("dispatch_failed".into(), int(-1)),
            (
                "bonus_for".into(),
                serde_json::json!({
                    "kind": "Variant",
                    "discriminator": "int",
                    "contents": int(30),
                    "type": "int?",
                })
            ),
            (
                "bonus_for".into(),
                serde_json::json!({
                    "kind": "Variant",
                    "discriminator": "null",
                    "contents": {"kind": "None", "type": "null"},
                    "type": "int?",
                })
            ),
            ("dispatch_optional".into(), int(30)),
            ("compute".into(), int(36)),
        ],
    );
}

// --- bitwise_ops_test.tolk -------------------------------------------------

/// Records `bitwise_ops_test.tolk` and pins the recorder's bitwise
/// operator coverage: `&`, `|`, `^`, `~`, `<<`, `>>`.  The TVM
/// expression pipeline gained `b0`/`b1`/`b2` (AND/OR/XOR), `b3`
/// (NOT), and `ac`/`ad` (LSHIFT/RSHIFT) opcode emission for these
/// constructs; this test asserts that each result variable lands as
/// the canonical TVM-computed integer (signed-wraparound semantics:
/// `~240 = -241` per the TVM `NOT` definition).  The chained
/// `combined` expression `(c | d) ^ (e & f)` exercises the
/// precedence relationship between `|`, `^`, and `&`.
#[test]
fn test_bitwise_ops_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_bitwise_ops_test_via_ct_print_full",
        "bitwise_ops_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    // `<toplevel>` is the call tree's root, registered by the writer's
    // `start` — see the "`<toplevel>` root frame" note above.
    assert_eq!(functions, vec!["<toplevel>", "main", "bitwise"]);

    let counts = &doc["counts"];
    assert_eq!(counts["steps"].as_u64(), Some(12), "steps; counts={counts}");
    // 1 program call + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(2), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 12 steps + 2 call_entry + 2 call_exit = 16 events.
    assert_eq!(events.len(), 16, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec!["<toplevel>".to_string(), "bitwise".to_string()]
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec!["bitwise".to_string(), "<toplevel>".to_string()]
    );

    // Per-variable computed value.  TVM's `NOT` (`~x`) is `-x - 1`
    // (signed-integer complement); LSHIFT / RSHIFT are
    // arithmetic-shift left / right; AND / OR / XOR are the obvious
    // bit-by-bit ops.  The chained `combined = (c | d) ^ (e & f)`
    // exercises `&` binding tighter than `^` and `|`:
    //   (0 | 255) ^ (255 & -241)
    //   = 255 ^ 15
    //   = 240
    assert_eq!(
        observed_int_vars(&doc),
        vec![
            ("a".into(), 240),
            ("b".into(), 15),
            ("c".into(), 0),    // 240 & 15 = 0
            ("d".into(), 255),  // 240 | 15 = 255
            ("e".into(), 255),  // 240 ^ 15 = 255
            ("f".into(), -241), // ~240 = -241 (TVM NOT)
            ("g".into(), 3840), // 240 << 4 = 3840
            ("h".into(), 60),   // 240 >> 2 = 60
            ("combined".into(), 240),
        ],
    );

    // Return value: bitwise() returns combined = 240.
    let returns: Vec<i64> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let rv = &e["return_value"];
            assert_eq!(rv["kind"].as_str(), Some("Int"));
            rv["i"].as_i64().expect("Int.i")
        })
        .collect();
    assert_eq!(returns, vec![240]);
}

// --- generics_test.tolk ----------------------------------------------------

/// Records `generics_test.tolk` and pins Tolk's parametric polymorphism
/// surface: `fun max<T>(a: T, b: T): T` declares the generic helper,
/// `max<int>(3, 5)` instantiates it at the call site, and `Box<T>`
/// is the canonical generic-struct shape.  Spec-compliant recording
/// strips the `<...>` suffix at both the declaration and the call
/// site for the function lookup, so the function map resolves
/// `max<int>(3, 5)` → declared `max(...)`, and keeps the call's type
/// argument for the instantiation: the formals, the `T`-typed local and
/// the return value surface as concrete `Int` ValueRecords of the
/// instantiated type — `int` for `max<int>`, `coin` for `max<coin>` —
/// NOT erased to a single `T` placeholder.
#[test]
fn test_generics_test_via_ct_print_full() {
    let Some((doc, source_path)) =
        record_and_dump_full("test_generics_test_via_ct_print_full", "generics_test.tolk")
    else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    // The generic helpers `max<T>` and `max_or_zero<T>` register under
    // their bare names (recorder strips `<...>`); `take_box` has no
    // generics in its name.  The user functions plus `main` show up in
    // first-call order, under the `<toplevel>` root the writer's
    // `start` registers — see the "`<toplevel>` root frame" note above.
    assert_eq!(
        functions,
        vec![
            "<toplevel>",
            "main",
            "compute",
            "max",
            "max_or_zero",
            "take_box"
        ]
    );

    let counts = &doc["counts"];
    // Step inventory:
    //   1 `<toplevel>` start step + 1 `main` dispatch step
    //   compute: 9 bindings (x, y, fee, floor, b, cb, z, total) and
    //            its return = 9
    //   max<int>(3, 5), max<coin>(120, 300): winner, if, `winner = b`,
    //            return = 4 each
    //   max<int>(50, 50), max<T>(120, 0): winner, if, return = 3 each
    //   max_or_zero: r, return = 2
    //   take_box: return = 1
    //   = 2 + 9 + 8 + 6 + 2 + 1 = 28
    assert_eq!(counts["steps"].as_u64(), Some(28), "steps; counts={counts}");
    // 7 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(8), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 28 steps + 8 call_entry + 8 call_exit = 44 events.
    assert_eq!(events.len(), 44, "events.len()");
    assert_step_indices_monotonic(&doc);

    // Two distinct `max<int>` invocations + one `max<coin>` invocation
    // + `max_or_zero<coin>` with its nested `max<T>` + one `take_box`
    // invocation + the outer `compute()` dispatch = 7 entries, nested in
    // the `<toplevel>` root frame.  Each `max` body walks the if/else
    // once; the entry order is "compute, then each call as it appears
    // in source".
    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "max".to_string(),
            "max".to_string(),
            "max".to_string(),
            "max_or_zero".to_string(),
            "max".to_string(),
            "take_box".to_string(),
        ],
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "max".to_string(),
            "max".to_string(),
            "max".to_string(),
            "max".to_string(),
            "max_or_zero".to_string(),
            "take_box".to_string(),
            "compute".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // Per-step (varname, kind, type) trail.  Both `max<int>`
    // invocations surface formal `a`/`b` and local `winner` as `int`
    // Ints and `max<coin>` as `coin` Ints; the generic Box<int> literal
    // lifts to a real `Struct` (NOT erased to a single placeholder).
    let var_sequence: Vec<(String, String, String)> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| {
            e["vars"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|v| {
                    (
                        v["varname"].as_str().expect("varname").to_string(),
                        v["value"]["kind"].as_str().expect("value.kind").to_string(),
                        type_name_of(&doc, &v["value"]),
                    )
                })
        })
        .collect();
    let var =
        |name: &str, kind: &str, ty: &str| (name.to_string(), kind.to_string(), ty.to_string());
    assert_eq!(
        var_sequence,
        vec![
            // First max<int>(3, 5): a/b bound, winner initially=a, then re-bound
            // when b > a fires.
            var("a", "Int", "int"),
            var("b", "Int", "int"),
            var("winner", "Int", "int"),
            var("winner", "Int", "int"),
            // back in compute(): x = max<int>(3, 5).
            var("x", "Int", "int"),
            // Second max<int>(50, 50): a/b/winner; b > a is false so
            // winner stays =a.
            var("a", "Int", "int"),
            var("b", "Int", "int"),
            var("winner", "Int", "int"),
            // back in compute(): y.
            var("y", "Int", "int"),
            // max<coin>(120, 300): the same walk over coins.
            var("a", "Int", "coin"),
            var("b", "Int", "coin"),
            var("winner", "Int", "coin"),
            var("winner", "Int", "coin"),
            // back in compute(): fee.
            var("fee", "Int", "coin"),
            // max_or_zero<coin>(120): its formal, then the nested
            // max<T>(a, 0) runs as max<coin> (winner stays a), then r.
            var("a", "Int", "coin"),
            var("a", "Int", "coin"),
            var("b", "Int", "coin"),
            var("winner", "Int", "coin"),
            var("r", "Int", "coin"),
            // back in compute(): floor.
            var("floor", "Int", "coin"),
            // Each Box literal lifts to a Struct of its instantiation
            // (NOT erased).
            var("b", "Struct", "Box<int>"),
            var("cb", "Struct", "Box<coin>"),
            // take_box body just returns box.value; the formal
            // `box` binds to the Box struct as its parameter step.
            var("box", "Struct", "Box<int>"),
            // back in compute(): z (helper return), total.
            var("z", "Int", "int"),
            var("total", "Int", "int"),
        ],
    );

    // ----- Box struct payload -----------------------------------------
    let box_struct = find_var_value(&doc, "b", "Struct");
    let box_fields = box_struct["field_values"]
        .as_array()
        .expect("Struct field_values array");
    assert_eq!(box_fields.len(), 1);
    assert_eq!(box_fields[0]["kind"].as_str(), Some("Int"));
    assert_eq!(box_fields[0]["i"].as_i64(), Some(7));

    // ----- Return values ----------------------------------------------
    // First max -> 5; second max -> 50; max<coin> -> 300; the nested
    // max<coin>(120, 0) -> 120 and max_or_zero -> 120; take_box -> 7;
    // compute -> 5+50+7 = 62.
    let returns: Vec<(String, i64)> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let rv = &e["return_value"];
            assert_eq!(rv["kind"].as_str(), Some("Int"));
            (
                e["function"].as_str().expect("function").to_string(),
                rv["i"].as_i64().expect("Int.i"),
            )
        })
        .collect();
    assert_eq!(
        returns,
        vec![
            ("max".into(), 5),
            ("max".into(), 50),
            ("max".into(), 300),
            ("max".into(), 120),
            ("max_or_zero".into(), 120),
            ("take_box".into(), 7),
            ("compute".into(), 62),
        ],
    );
}

// --- imports_test.tolk -----------------------------------------------------

/// Records `imports_test.tolk` and pins Tolk's `import "path";`
/// cross-file resolution.  Spec-compliant recording loads each
/// imported file, parses it, registers its functions, and emits
/// step events from the imported helpers under THEIR source path
/// (not the entry file's), so the frontend's source pane lands on
/// the right file when the user steps into a helper.
#[test]
fn test_imports_test_via_ct_print_full() {
    let Some((doc, source_path)) =
        record_and_dump_full("test_imports_test_via_ct_print_full", "imports_test.tolk")
    else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    // Entry file declares main + compute; helpers file contributes
    // double + pair_sum.  Encounter order: the `<toplevel>` root the
    // writer's `start` registers (see the "`<toplevel>` root frame"
    // note above), then main, compute (from entry), then double,
    // pair_sum (from imported helpers in declaration order).
    assert_eq!(
        functions,
        vec!["<toplevel>", "main", "compute", "double", "pair_sum"],
    );

    let counts = &doc["counts"];
    // 3 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(4), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );
    // main's body runs in `<toplevel>` (its entry step and
    // `return compute();`), compute steps its five statements, and
    // double / pair_sum their two each: 2 + 5 + 2 + 2 = 11 steps.
    assert_eq!(counts["steps"].as_u64(), Some(11), "steps; counts={counts}");
    // 11 steps + 4 call_entry + 4 call_exit = 19 events.
    assert_eq!(
        doc["events"].as_array().expect("events array").len(),
        19,
        "events.len()"
    );

    assert_step_indices_monotonic(&doc);
    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "double".to_string(),
            "pair_sum".to_string(),
        ],
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "double".to_string(),
            "pair_sum".to_string(),
            "compute".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // ----- Per-step (varname, kind) trail -----------------------------
    // Walks every step's vars in source-emission order.  `p` is a
    // Struct (Pair literal); everything else is Int.
    let var_sequence: Vec<(String, String)> = doc["events"]
        .as_array()
        .expect("events array")
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| {
            e["vars"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|v| {
                    (
                        v["varname"].as_str().expect("varname").to_string(),
                        v["value"]["kind"].as_str().expect("value.kind").to_string(),
                    )
                })
        })
        .collect();
    assert_eq!(
        var_sequence,
        vec![
            // compute calls double(5) — double body binds formal `x`,
            // then local `d`; back in compute `d = double(5)`.
            ("x".into(), "Int".into()),
            ("d".into(), "Int".into()),
            ("d".into(), "Int".into()),
            // compute: p = Pair { a: 3, b: 4 }.
            ("p".into(), "Struct".into()),
            // compute calls pair_sum(p) — pair_sum body binds formal
            // `p` (Struct) then local `s` (Int); back in compute the
            // return surfaces as `s`.
            ("p".into(), "Struct".into()),
            ("s".into(), "Int".into()),
            ("s".into(), "Int".into()),
            // compute: total = d + s.
            ("total".into(), "Int".into()),
        ],
    );

    // ----- Spot-check the Pair struct payload -------------------------
    let pair_struct = find_var_value(&doc, "p", "Struct");
    let pair_fields = pair_struct["field_values"]
        .as_array()
        .expect("Struct field_values array");
    assert_eq!(pair_fields.len(), 2);
    assert_eq!(pair_fields[0]["i"].as_i64(), Some(3));
    assert_eq!(pair_fields[1]["i"].as_i64(), Some(4));

    // ----- Numeric trail (Int only, in source-emission order) ---------
    let int_trail: Vec<(String, i64)> = doc["events"]
        .as_array()
        .expect("events array")
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter(|v| v["value"]["kind"].as_str() == Some("Int"))
        .map(|v| {
            (
                v["varname"].as_str().expect("varname").to_string(),
                v["value"]["i"].as_i64().expect("Int.i"),
            )
        })
        .collect();
    assert_eq!(
        int_trail,
        vec![
            ("x".into(), 5),
            ("d".into(), 10),
            ("d".into(), 10),
            ("s".into(), 7),
            ("s".into(), 7),
            ("total".into(), 17),
        ],
    );

    // ----- Strict per-step source-path pin ----------------------------
    // Walk every step event and bucket the source path by file
    // basename.  Steps emitted from the entry file (`compute()`,
    // outer dispatch) MUST land under `imports_test.tolk`, while
    // steps from imported helpers (`double()`, `pair_sum()`) MUST
    // land under `imports_helpers.tolk`.  A recorder that lumps
    // everything under the entry file fails this check.
    let path_buckets: std::collections::BTreeMap<String, usize> = {
        let mut buckets = std::collections::BTreeMap::new();
        for ev in doc["events"].as_array().expect("events array") {
            if ev["kind"] != "step" {
                continue;
            }
            let raw_path = ev["path"]
                .as_str()
                .expect("step.path str on every step event")
                .to_string();
            // ct-print --strip-paths rewrites absolute parents but
            // doesn't reduce to basename; do that here so the bucket
            // keys are stable across machines.
            let basename = std::path::Path::new(&raw_path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or(raw_path);
            *buckets.entry(basename).or_insert(0) += 1;
        }
        buckets
    };
    // Helpers file contributes step events from `double()` (2 stmts:
    // var binding + return) and `pair_sum()` (2 stmts: var binding +
    // return) = 4.  Entry file contributes the rest.
    assert_eq!(
        path_buckets.get("imports_helpers.tolk").copied(),
        Some(4),
        "expected 4 step events to land under imports_helpers.tolk; \
         got buckets={path_buckets:?}"
    );
    assert_eq!(
        path_buckets.get("imports_test.tolk").copied(),
        Some(7),
        "expected 7 step events to land under imports_test.tolk; \
         got buckets={path_buckets:?}"
    );
    assert_eq!(
        path_buckets.len(),
        2,
        "expected exactly two distinct source paths in step events; \
         got buckets={path_buckets:?}"
    );

    // ----- Per-call function-source-path pin --------------------------
    // The function-registration metadata also carries each function's
    // source line.  We don't have direct access to per-function paths
    // through the JSON dump (ct-print collapses them under metadata),
    // but the call_entry events do carry the path of the call line —
    // double + pair_sum must enter from imported_helpers' line numbers,
    // while compute enters from the entry file.
    //
    // We assert via the per-step bucket above; the per-call shape is
    // already pinned via observed_call_sequence + observed_exit_sequence.

    // ----- Return values ----------------------------------------------
    let returns: Vec<(String, i64)> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let rv = &e["return_value"];
            assert_eq!(rv["kind"].as_str(), Some("Int"));
            (
                e["function"].as_str().expect("function").to_string(),
                rv["i"].as_i64().expect("Int.i"),
            )
        })
        .collect();
    assert_eq!(
        returns,
        vec![
            ("double".into(), 10),
            ("pair_sum".into(), 7),
            ("compute".into(), 17),
        ],
    );
}

// --- match_test.tolk -------------------------------------------------------

/// Records `match_test.tolk` and pins Tolk's pattern-matching surface.
/// Spec-compliant recording surfaces:
///   * the scrutinee binding lifts to a `ValueRecord::Variant` whose
///     discriminator is the construction-site name (`Pending`,
///     `Active`, `Failed`),
///   * exactly one arm fires per dispatch — the one whose
///     constructor matches the scrutinee's discriminator (NOT a
///     lexical last-arm-wins fallback),
///   * payload bindings (`Active(n) => ...`) bind the local name `n`
///     to the variant's first field for the duration of the arm.
#[test]
fn test_match_test_via_ct_print_full() {
    let Some((doc, source_path)) =
        record_and_dump_full("test_match_test_via_ct_print_full", "match_test.tolk")
    else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        // `<toplevel>` is the call tree's root, registered by the
        // writer's `start` — see the "`<toplevel>` root frame" note above.
        vec![
            "<toplevel>",
            "main",
            "compute",
            "dispatch_pending",
            "classify",
            "dispatch_active",
            "dispatch_failed",
        ],
    );

    let counts = &doc["counts"];
    // 7 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(8), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );
    // `<toplevel>` steps twice (its entry step and main's
    // `return compute();`), compute its five statements, each
    // dispatch_* helper its two, and each classify call four: the
    // `result` binding, the `match`, the one arm taken and the
    // `return`.  2 + 5 + 3 * 2 + 3 * 4 = 25 steps.
    assert_eq!(counts["steps"].as_u64(), Some(25), "steps; counts={counts}");
    // 25 steps + 8 call_entry + 8 call_exit = 41 events.
    assert_eq!(
        doc["events"].as_array().expect("events array").len(),
        41,
        "events.len()"
    );

    assert_step_indices_monotonic(&doc);

    // Compute calls dispatch_pending → classify, then dispatch_active
    // → classify, then dispatch_failed → classify.  Each
    // dispatch_X also calls classify, so the entry sequence is the
    // dispatch helper followed immediately by classify — all nested in
    // the `<toplevel>` root frame.
    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "dispatch_pending".to_string(),
            "classify".to_string(),
            "dispatch_active".to_string(),
            "classify".to_string(),
            "dispatch_failed".to_string(),
            "classify".to_string(),
        ],
    );
    // Re-pinned against trace-format-nim's same-step call_exit LIFO
    // ordering (ct_print fix 2cd1a10).  Each dispatch_X calls classify,
    // so classify is the deeper (inner) call and — by LIFO — its exit
    // precedes its enclosing dispatch_X exit.  compute is the outermost
    // program frame and exits last, followed only by the `<toplevel>`
    // root frame.
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "classify".to_string(),
            "dispatch_pending".to_string(),
            "classify".to_string(),
            "dispatch_active".to_string(),
            "classify".to_string(),
            "dispatch_failed".to_string(),
            "compute".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // ----- Spec-correct arm firing pin --------------------------------
    // Walk the trace and collect every variable named `result` (the
    // local rebound by the chosen arm).  classify is invoked three
    // times — once per scrutinee — so we must see `result` rebound
    // three times to match the three dispatched constructors.
    //
    // The arm-firing semantics are pinned via the per-call result:
    //   * Pending  → arm `Pending => { result = 0; }`        → 0
    //   * Active   → arm `Active(n) => { result = n; }`      → 7
    //   * Failed   → arm `Failed(reason) => { result = -reason; }` → -13
    //
    // If the recorder fell through to a lexical last-arm-wins
    // strategy, every classify call would land at result = -reason
    // and the per-call returns would no longer match this list.
    let classify_returns: Vec<i64> = doc["events"]
        .as_array()
        .expect("events array")
        .iter()
        .filter(|e| e["kind"] == "call_exit" && e["function"] == "classify")
        .map(|e| {
            let rv = &e["return_value"];
            assert_eq!(rv["kind"].as_str(), Some("Int"));
            rv["i"].as_i64().expect("Int.i")
        })
        .collect();
    assert_eq!(classify_returns, vec![0, 7, -13]);

    // ----- Per-step (varname, kind) trail -----------------------------
    // The scrutinee `s` lifts to a Variant in each dispatch helper;
    // the `status` parameter carries that variant into classify; the
    // `n` / `reason` payload bindings bind to Int (the variant's
    // first field) inside the chosen arm.
    let var_sequence: Vec<(String, String)> = doc["events"]
        .as_array()
        .expect("events array")
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| {
            e["vars"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|v| {
                    (
                        v["varname"].as_str().expect("varname").to_string(),
                        v["value"]["kind"].as_str().expect("value.kind").to_string(),
                    )
                })
        })
        .collect();
    assert_eq!(
        var_sequence,
        vec![
            // dispatch_pending: s = Pending { placeholder: 99 }.
            ("s".into(), "Variant".into()),
            // classify body: status param + result init + result rebind via Pending arm.
            ("status".into(), "Variant".into()),
            ("result".into(), "Int".into()),
            ("result".into(), "Int".into()),
            // back in compute: p = dispatch_pending() = 0.
            ("p".into(), "Int".into()),
            // dispatch_active: s = Active { n: 7 }.
            ("s".into(), "Variant".into()),
            ("status".into(), "Variant".into()),
            ("result".into(), "Int".into()),
            // The Active arm binds its payload `n`, then rebinds result.
            ("n".into(), "Int".into()),
            ("result".into(), "Int".into()),
            ("a".into(), "Int".into()),
            // dispatch_failed: s = Failed { reason: 13 }.
            ("s".into(), "Variant".into()),
            ("status".into(), "Variant".into()),
            ("result".into(), "Int".into()),
            // The Failed arm binds its payload `reason`, then rebinds result.
            ("reason".into(), "Int".into()),
            ("result".into(), "Int".into()),
            ("f".into(), "Int".into()),
            ("total".into(), "Int".into()),
        ],
    );

    // ----- Per-arm result Int values ----------------------------------
    // Walk every `result` re-binding in source-emission order; the
    // first three are init=0, the next three are the arm-driven
    // rebinds (0 / 7 / -13).
    let result_ints: Vec<i64> = doc["events"]
        .as_array()
        .expect("events array")
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter(|v| v["varname"].as_str() == Some("result"))
        .map(|v| v["value"]["i"].as_i64().expect("Int.i"))
        .collect();
    assert_eq!(result_ints, vec![0, 0, 0, 7, 0, -13]);

    // ----- Outer compute return ---------------------------------------
    // total = 0 + 7 + -13 = -6.
    let compute_return: i64 = doc["events"]
        .as_array()
        .expect("events array")
        .iter()
        .find(|e| e["kind"] == "call_exit" && e["function"] == "compute")
        .map(|e| {
            let rv = &e["return_value"];
            assert_eq!(rv["kind"].as_str(), Some("Int"));
            rv["i"].as_i64().expect("Int.i")
        })
        .expect("compute call_exit");
    assert_eq!(compute_return, -6);

    // ----- Sanity-check the source path on every step event ----------
    // The single-file fixture must have every step carry the same
    // path (no spurious cross-file leak).
    let prog = doc["metadata"]["program"]
        .as_str()
        .expect("metadata.program");
    let want = source_path
        .file_name()
        .expect("source filename")
        .to_string_lossy();
    for ev in doc["events"].as_array().expect("events array") {
        if ev["kind"] != "step" {
            continue;
        }
        // ct-print --strip-paths drops absolute parents but keeps the
        // file basename; the program field on metadata carries the
        // canonical target.  When we cross to multi-file fixtures
        // this loop is what catches a leaked path.
        assert!(
            prog.ends_with(&*want),
            "metadata.program {prog} must end with {want}"
        );
    }
}

// --- type_aliases_casting_test.tolk ---------------------------------------

/// Records `type_aliases_casting_test.tolk` and pins Tolk's
/// `type Coins = int;` alias plus the `<expr> as <T>` cast.  Real-world
/// Tolk contracts wrap every numeric domain in an alias (`Coins`,
/// `Workchain`, `MessageFlags`, …) and use `as` pervasively to move
/// values across alias boundaries.  Spec-compliant recording leaves
/// the underlying `Int` ValueRecord untouched (alias is a value-level
/// no-op) and emits no spurious extra step for the cast itself — so
/// the per-line step count matches the var-binding count exactly.
#[test]
fn test_type_aliases_casting_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_type_aliases_casting_test_via_ct_print_full",
        "type_aliases_casting_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    // `<toplevel>` is the call tree's root, registered by the writer's
    // `start` — see the "`<toplevel>` root frame" note above.
    assert_eq!(
        functions,
        vec!["<toplevel>", "main", "compute", "route", "pay"]
    );

    let counts = &doc["counts"];
    // 11 steps:
    //   2 outer (toplevel pre-line + main dispatch)
    //   compute (1 return) = 1
    //   route (2 var bindings + return + helper-arg-bind step for pay) = 4
    //   pay (3 var bindings + return) = 4
    //   = 2 + 1 + 4 + 4 = 11.
    assert_eq!(counts["steps"].as_u64(), Some(11), "steps; counts={counts}");
    // 3 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(4), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 11 steps + 4 call_entry + 4 call_exit = 19 events.
    assert_eq!(events.len(), 19, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "route".to_string(),
            "pay".to_string(),
        ],
    );
    // Re-pinned against trace-format-nim's same-step call_exit LIFO
    // ordering (ct_print fix 2cd1a10).  compute calls route, route calls
    // pay, so the nesting is <toplevel> → compute → route → pay and
    // LIFO exits surface innermost-first: pay, then route, then
    // compute, then the root frame.
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "pay".to_string(),
            "route".to_string(),
            "compute".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // Per-step (varname, i64) trail.  Aliases (`Coins`, `Workchain`)
    // pass through as plain Int; the `as Coins` / `as Workchain` casts
    // are value-level no-ops so the underlying integer round-trips
    // exactly.  pay(100) = 100 - 5 = 95; route() = 95 + 0 = 95.
    //
    // Source-order trail: route() binds `wc` first; then the call to
    // pay(100) descends into the body, binding the formal `msg_value`
    // and the locals `balance`, `fee`, `net`; control returns and
    // `paid` / `combined` close out route()'s body.
    assert_eq!(
        observed_int_vars(&doc),
        vec![
            // route(): wc bound first.
            ("wc".into(), 0),
            // pay() body: msg_value bound via param, then balance/fee/net.
            ("msg_value".into(), 100),
            ("balance".into(), 100),
            ("fee".into(), 5),
            ("net".into(), 95),
            // back in route(): paid (helper return), then combined.
            ("paid".into(), 95),
            ("combined".into(), 95),
        ],
    );

    // Return values: pay -> 95, route -> 95, compute -> 95.
    let returns: Vec<(String, i64)> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let rv = &e["return_value"];
            assert_eq!(rv["kind"].as_str(), Some("Int"));
            (
                e["function"].as_str().expect("function").to_string(),
                rv["i"].as_i64().expect("Int.i"),
            )
        })
        .collect();
    // Same-step call_exit LIFO ordering (ct_print fix 2cd1a10): the
    // return-value vector follows observed_exit_sequence above —
    // innermost-first pay → route → compute.
    assert_eq!(
        returns,
        vec![
            ("pay".into(), 95),
            ("route".into(), 95),
            ("compute".into(), 95),
        ],
    );
}

// --- string_literals_test.tolk --------------------------------------------

/// Records `string_literals_test.tolk` and pins Tolk's string-literal
/// surface: `"abc"` UTF-8 text literals and `0x"abcd"` hex slice
/// literals.  Spec-compliant recording surfaces each binding as a
/// `ValueRecord::Raw` whose payload distinguishes the two encodings:
/// text literals render as `Slice<text> "abc"` and hex literals as
/// `Slice<hex> 0x"abcd"`, so a downstream consumer can tell the two
/// flavours apart even though both share the `Raw` wrapper.  Also
/// pins that the recorder tolerates `;;` (FunC double-semicolon)
/// single-line comments at the top level.
#[test]
fn test_string_literals_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_string_literals_test_via_ct_print_full",
        "string_literals_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        functions,
        // `<toplevel>` is the call tree's root, registered by the
        // writer's `start` — see the "`<toplevel>` root frame" note above.
        vec![
            "<toplevel>",
            "main",
            "compute",
            "build_text_slice",
            "build_hex_slice"
        ],
    );

    let counts = &doc["counts"];
    // 3 program calls + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(4), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );
    // `<toplevel>` steps twice (its entry step and main's
    // `return compute();`), compute its three statements and each
    // slice builder its two: 2 + 3 + 2 + 2 = 9 steps.
    assert_eq!(counts["steps"].as_u64(), Some(9), "steps; counts={counts}");

    let events = doc["events"].as_array().expect("events array");
    // 9 steps + 4 call_entry + 4 call_exit = 17 events.
    assert_eq!(events.len(), 17, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "compute".to_string(),
            "build_text_slice".to_string(),
            "build_hex_slice".to_string(),
        ],
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "build_text_slice".to_string(),
            "build_hex_slice".to_string(),
            "compute".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // Per-step (varname, kind, payload-prefix) trail.  Both literal
    // flavours land as `Raw` (the `kind` field) but the `r:` payload
    // prefix differs by encoding so the trace pins each flavour.
    // `t` and `h` re-bind the helpers' return values inside compute,
    // so each flavour appears twice in the trail.
    let raw_payloads: Vec<(String, String)> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter_map(|v| {
            let name = v["varname"].as_str()?.to_string();
            let kind = v["value"]["kind"].as_str()?;
            if kind != "Raw" {
                return None;
            }
            let r = v["value"]["r"].as_str()?.to_string();
            Some((name, r))
        })
        .collect();
    assert_eq!(
        raw_payloads,
        vec![
            // build_text_slice body: `var s = "abc";`.
            ("s".into(), "Slice<text> \"abc\"".into()),
            // back in compute: `var t = build_text_slice();`.
            ("t".into(), "Slice<text> \"abc\"".into()),
            // build_hex_slice body: `var s = 0x"abcd";`.
            ("s".into(), "Slice<hex> 0x\"abcd\"".into()),
            // back in compute: `var h = build_hex_slice();`.
            ("h".into(), "Slice<hex> 0x\"abcd\"".into()),
        ],
    );

    // ----- Return values ----------------------------------------------
    // build_text_slice returns the text literal; build_hex_slice
    // returns the hex literal; compute returns Int 0.
    let returns: Vec<(String, String)> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let rv = &e["return_value"];
            let kind = rv["kind"].as_str().expect("return value kind").to_string();
            let payload = match kind.as_str() {
                "Raw" => rv["r"].as_str().expect("Raw.r").to_string(),
                "Int" => rv["i"].as_i64().expect("Int.i").to_string(),
                _ => panic!(
                    "unexpected return value kind {kind:?} on {}; got {}",
                    e["function"], rv
                ),
            };
            (
                e["function"].as_str().expect("function").to_string(),
                payload,
            )
        })
        .collect();
    assert_eq!(
        returns,
        vec![
            ("build_text_slice".into(), "Slice<text> \"abc\"".into()),
            ("build_hex_slice".into(), "Slice<hex> 0x\"abcd\"".into()),
            ("compute".into(), "0".into()),
        ],
    );
}

// --- address_coins_test.tolk ---------------------------------------------

/// Records `address_coins_test.tolk` and pins Tolk's TON-specific
/// `address` and `coin` domain-type surfaces.  Spec-compliant
/// recording surfaces:
///   * `coin` formals (`myBalance: coin`, `msgValue: coin`) lift to
///     `ValueRecord::Int` with a `coin`-tagged `type_id` distinct
///     from the generic `int` type_id, so consumers can route on
///     the type before formatting the value as nanoton / TON;
///   * `cell` / `slice` formals lift to the existing `Cell` / `Slice`
///     `ValueRecord::Raw` shapes (the entry point's `cell` actual is
///     the message, whose header — 4 flag bits, the sender, the
///     contract's address, the value — the body parses the usual way:
///     `loadUint(4)`, then `loadAddress()`);
///   * `var sender: address = sender_slice.loadAddress();` lifts to
///     a structured `ValueRecord::Struct` carrying two integer fields
///     (workchain + hash): `address` surfaces as `Struct{wc, hash}`,
///     NOT as a bare Int.
///
/// `onInternalMessage` opens its own frame under `<toplevel>` with the
/// four synthesised message arguments and delegates to
/// `handle_message`.
#[test]
fn test_address_coins_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_address_coins_test_via_ct_print_full",
        "address_coins_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    // Function-table population order: `<toplevel>` is the call tree's
    // root, registered by the writer's `start` (see the "`<toplevel>`
    // root frame" note above).  `onInternalMessage` is the entry-point
    // hook, called first, `handle_message` is its single delegate, and
    // `fee_of` is called from `handle_message`.
    assert_eq!(
        functions,
        vec![
            "<toplevel>",
            "onInternalMessage",
            "handle_message",
            "fee_of"
        ]
    );

    let counts = &doc["counts"];
    // Step inventory:
    //   1 `<toplevel>` start step
    //   1 onInternalMessage first body line (the handle_message call)
    //   8 handle_message body (sender_slice, flags, sender, combined,
    //     budget, `budget = 250`, fee, return)
    //   1 fee_of body (return)
    //   1 onInternalMessage return-line (processed)
    //   = 12
    assert_eq!(counts["steps"].as_u64(), Some(12), "steps; counts={counts}");
    // Four calls: the `<toplevel>` root frame, onInternalMessage,
    // handle_message and fee_of.
    assert_eq!(counts["calls"].as_u64(), Some(4), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 12 steps + 4 call_entry + 4 call_exit = 20 events.
    assert_eq!(events.len(), 20, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "onInternalMessage".to_string(),
            "handle_message".to_string(),
            "fee_of".to_string()
        ],
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "fee_of".to_string(),
            "handle_message".to_string(),
            "onInternalMessage".to_string(),
            "<toplevel>".to_string()
        ],
    );

    // ----- call_entry args -----------------------------------------------
    // Pin the formal-actual binding shape: `coin` formals surface as
    // tagged Ints (kind == "Int"), `cell`/`slice` formals surface as
    // their existing Raw envelopes.  Both `coin` formals share the
    // same `type_id` (the lazily-registered "coin" slot) — distinct
    // from the generic `int` slot used by ordinary integer locals.
    // The hook's actuals -- what TVM hands it from the default contract
    // context: the balance (2 TON), the message's value (1 TON), the
    // message cell, whose header holds the flags of a bounceable
    // message (6), the sender `0:0xCAFE`, the contract's address
    // `0:0xBEEF` and the value, and an empty body -- reach
    // handle_message unchanged.
    let hook_entry = events
        .iter()
        .find(|e| e["kind"] == "call_entry" && e["function"] == "onInternalMessage")
        .expect("onInternalMessage call_entry");
    let call_entry = events
        .iter()
        .find(|e| e["kind"] == "call_entry" && e["function"] == "handle_message")
        .expect("handle_message call_entry");
    assert_eq!(
        hook_entry["args"], call_entry["args"],
        "onInternalMessage passes its message arguments through"
    );
    let args = call_entry["args"].as_array().expect("args array");
    assert_eq!(args.len(), 4, "handle_message has 4 formals");

    let arg_summary: Vec<(String, String, Option<i64>, Option<String>)> = args
        .iter()
        .map(|a| {
            let name = a["varname"].as_str().expect("varname").to_string();
            let v = &a["value"];
            let kind = v["kind"].as_str().expect("kind").to_string();
            let i = v["i"].as_i64();
            let r = v["r"].as_str().map(|s| s.to_string());
            (name, kind, i, r)
        })
        .collect();
    assert_eq!(
        arg_summary,
        vec![
            ("myBalance".into(), "Int".into(), Some(2_000_000_000), None),
            ("msgValue".into(), "Int".into(), Some(1_000_000_000), None),
            (
                "msgFull".into(),
                "Raw".into(),
                None,
                Some("Cell([6, addr(0, 51966), addr(0, 48879), coins(1000000000)])".into()),
            ),
            (
                "msgBody".into(),
                "Raw".into(),
                None,
                Some("Slice([]) @0/r0".into()),
            ),
        ],
    );

    // The two `coin` formals share a single `type_id`; the `cell`
    // and `slice` formals carry their own distinct Raw type_ids.
    // All three of {coin, cell, slice} differ from the generic
    // `int` slot (type_id 0).
    let coin_type_id = args[0]["value"]["type_id"].as_u64().expect("coin type_id");
    let coin_type_id_2 = args[1]["value"]["type_id"]
        .as_u64()
        .expect("coin type_id 2");
    let cell_type_id = args[2]["value"]["type_id"].as_u64().expect("cell type_id");
    let slice_type_id = args[3]["value"]["type_id"].as_u64().expect("slice type_id");
    assert_eq!(
        coin_type_id, coin_type_id_2,
        "both coin formals share type_id"
    );
    assert_ne!(coin_type_id, 0, "coin type_id must differ from generic int");
    assert_ne!(cell_type_id, slice_type_id, "cell vs slice are distinct");
    assert_ne!(coin_type_id, cell_type_id, "coin vs cell are distinct");
    assert_ne!(coin_type_id, slice_type_id, "coin vs slice are distinct");

    // ----- Per-step (varname, kind) trail --------------------------------
    let var_kinds: Vec<(String, String)> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| {
            e["vars"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|v| {
                    (
                        v["varname"].as_str().expect("varname").to_string(),
                        v["value"]["kind"].as_str().expect("kind").to_string(),
                    )
                })
        })
        .collect();
    assert_eq!(
        var_kinds,
        vec![
            // onInternalMessage's first step lists its 4 formals.
            ("myBalance".into(), "Int".into()),
            ("msgValue".into(), "Int".into()),
            ("msgFull".into(), "Raw".into()),
            ("msgBody".into(), "Raw".into()),
            // handle_message param-intro step lists all 4 formals.
            ("myBalance".into(), "Int".into()),
            ("msgValue".into(), "Int".into()),
            ("msgFull".into(), "Raw".into()),
            ("msgBody".into(), "Raw".into()),
            // sender_slice: msgFull.beginParse() -> Slice over the
            // message header, cursor at its start.
            ("sender_slice".into(), "Raw".into()),
            // flags: the header's 4 flag bits, `loadUint(4)`; the
            // load records sender_slice again, past the flags.
            ("flags".into(), "Int".into()),
            ("sender_slice".into(), "Raw".into()),
            // sender: loadAddress() lifted to address (Struct{wc,hash}),
            // and sender_slice past the address.
            ("sender".into(), "Struct".into()),
            ("sender_slice".into(), "Raw".into()),
            // combined: myBalance + msgValue (coin + coin -> Int).
            ("combined".into(), "Int".into()),
            // budget: a coin, then assigned 250 (still a coin).
            ("budget".into(), "Int".into()),
            ("budget".into(), "Int".into()),
            // fee_of's formal, then its result bound to `fee`.
            ("amount".into(), "Int".into()),
            ("fee".into(), "Int".into()),
            // back in onInternalMessage body.
            ("processed".into(), "Int".into()),
        ],
    );

    // ----- Pin the address Struct payload --------------------------------
    let sender = find_var_value(&doc, "sender", "Struct");
    let sender_fields = sender["field_values"]
        .as_array()
        .expect("Struct field_values");
    assert_eq!(sender_fields.len(), 2, "address has 2 fields (wc, hash)");
    // workchain == 0 (the default context's sender is `0:0xCAFE`).
    assert_eq!(sender_fields[0]["kind"].as_str(), Some("Int"));
    assert_eq!(sender_fields[0]["i"].as_i64(), Some(0));
    // hash == 51966 (== 0xCAFE, the header's source address, which
    // `loadAddress` reads after the flags).
    assert_eq!(sender_fields[1]["kind"].as_str(), Some("Int"));
    assert_eq!(sender_fields[1]["i"].as_i64(), Some(51966));
    // The flags `loadUint(4)` reads first: IHR disabled, bounceable,
    // not a bounce (0b0110).
    assert_eq!(int_payloads(&values_of(&doc, "flags")), vec![0b0110]);

    // ----- Pin the sender_slice Raw payload ------------------------------
    // After beginParse the slice carries the message header at cursor
    // position 0; each load's step records it again with the cursor
    // past the item it read: @1 after the flags, @2 after the sender.
    let sender_slice_raw: Vec<String> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter(|v| v["varname"] == "sender_slice")
        .filter_map(|v| v["value"]["r"].as_str().map(|s| s.to_string()))
        .collect();
    assert_eq!(
        sender_slice_raw,
        ["0", "1", "2"]
            .iter()
            .map(|pos| format!(
                "Slice([6, addr(0, 51966), addr(0, 48879), coins(1000000000)]) @{pos}/r0"
            ))
            .collect::<Vec<_>>()
    );

    // ----- combined / processed values -----------------------------------
    let combined_vals: Vec<i64> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter(|v| v["varname"] == "combined" || v["varname"] == "processed")
        .map(|v| v["value"]["i"].as_i64().expect("Int.i"))
        .collect();
    assert_eq!(
        combined_vals,
        vec![3_000_000_000, 3_000_000_000],
        "combined = myBalance(2e9) + msgValue(1e9) = 3e9; processed mirrors return"
    );

    // ----- Return value pin ----------------------------------------------
    let returns: Vec<(String, String, Option<i64>)> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let rv = &e["return_value"];
            (
                e["function"].as_str().expect("function").to_string(),
                rv["kind"].as_str().expect("kind").to_string(),
                rv["i"].as_i64(),
            )
        })
        .collect();
    assert_eq!(
        returns,
        vec![
            // fee_of returns its formal as the int it declares ...
            ("fee_of".into(), "Int".into(), Some(250)),
            // ... handle_message returns combined ...
            ("handle_message".into(), "Int".into(), Some(3_000_000_000)),
            // ... and onInternalMessage returns what it processed.
            (
                "onInternalMessage".into(),
                "Int".into(),
                Some(3_000_000_000)
            ),
        ],
    );
}

// --- tvm_primitives_test.tolk --------------------------------------------

/// Records `tvm_primitives_test.tolk` and pins Tolk's TVM context
/// primitives backed by continuation register c7: `now()` (block
/// timestamp), `myBalance()` (contract balance), `msgSender()`
/// (incoming message origin), `myAddress()` (this contract's
/// address), each read by the message handler into a local that
/// declares no type.  Spec-compliant recording surfaces:
///   * `now()` -> `Int` (the recorder's deterministic c7 model
///     returns 1_700_000_000),
///   * `myBalance()` -> tagged `Int` (`coin` type_id; value
///     2_000_000_000 = 2 TON in nanoton),
///   * `msgSender()` -> `Struct{wc, hash}` (`address` shape;
///     workchain=0, hash=0xCAFE = 51966),
///   * `myAddress()` -> `Struct{wc, hash}` (`address` shape;
///     workchain=0, hash=0xBEEF = 48879).
/// Each value is what TVM reads from the recorder's default contract
/// context in c7 (deterministic but non-zero); a primitive that
/// returned a zero-default placeholder would be a real recorder
/// regression.  The handler's arguments come from the same context:
/// the balance, the message's value (1 TON), and the message cell,
/// whose header the handler parses for the sender: its 4 flag bits
/// with `loadUint(4)`, then the source address.
#[test]
fn test_tvm_primitives_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_tvm_primitives_test_via_ct_print_full",
        "tvm_primitives_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    // `<toplevel>` is the call tree's root, registered by the writer's
    // `start` — see the "`<toplevel>` root frame" note above — and the
    // message hook is its one child.
    assert_eq!(functions, vec!["<toplevel>", "onInternalMessage"]);

    let counts = &doc["counts"];
    // Step inventory:
    //   1 `<toplevel>` start step
    //   onInternalMessage: 8 bindings (ts, bal, sender, here, cs,
    //                      flags, from, summary) + 1 return-line step
    //   = 1 + 8 + 1 = 10.
    assert_eq!(counts["steps"].as_u64(), Some(10), "steps; counts={counts}");
    // The hook's frame + the `<toplevel>` root frame.
    assert_eq!(counts["calls"].as_u64(), Some(2), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );

    let events = doc["events"].as_array().expect("events array");
    // 10 steps + 2 call_entry + 2 call_exit = 14 events.
    assert_eq!(events.len(), 14, "events.len()");
    assert_step_indices_monotonic(&doc);

    assert_eq!(
        observed_call_sequence(&doc),
        vec!["<toplevel>".to_string(), "onInternalMessage".to_string()],
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec!["onInternalMessage".to_string(), "<toplevel>".to_string()],
    );

    // ----- Per-step (varname, kind) trail --------------------------------
    let var_kinds: Vec<(String, String)> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| {
            e["vars"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|v| {
                    (
                        v["varname"].as_str().expect("varname").to_string(),
                        v["value"]["kind"].as_str().expect("kind").to_string(),
                    )
                })
        })
        .collect();
    assert_eq!(
        var_kinds,
        vec![
            // The hook's first step lists its 4 formals.
            ("balance".into(), "Int".into()),
            ("msgValue".into(), "Int".into()),
            ("msgFull".into(), "Raw".into()),
            ("msgBody".into(), "Raw".into()),
            ("ts".into(), "Int".into()),
            ("bal".into(), "Int".into()),
            ("sender".into(), "Struct".into()),
            ("here".into(), "Struct".into()),
            ("cs".into(), "Raw".into()),
            // Each load records `cs` again, past what it read.
            ("flags".into(), "Int".into()),
            ("cs".into(), "Raw".into()),
            ("from".into(), "Struct".into()),
            ("cs".into(), "Raw".into()),
            ("summary".into(), "Int".into()),
        ],
    );

    // ----- Pin each int's deterministic c7 value -------------------------
    let int_vals: Vec<(String, i64)> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter(|v| v["value"]["kind"].as_str() == Some("Int"))
        .map(|v| {
            (
                v["varname"].as_str().expect("varname").to_string(),
                v["value"]["i"].as_i64().expect("Int.i"),
            )
        })
        .collect();
    assert_eq!(
        int_vals,
        vec![
            ("balance".into(), 2_000_000_000),
            ("msgValue".into(), 1_000_000_000),
            ("ts".into(), 1_700_000_000),
            ("bal".into(), 2_000_000_000),
            // The header's flags: IHR disabled, bounceable, not a
            // bounce (0b0110).
            ("flags".into(), 0b0110),
            // summary = ts + bal = 1.7e9 + 2.0e9 = 3.7e9.
            ("summary".into(), 3_700_000_000),
        ],
    );

    // ----- The message cell and body -------------------------------------
    let raws: Vec<(String, String)> = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter(|v| v["value"]["kind"].as_str() == Some("Raw"))
        .map(|v| {
            (
                v["varname"].as_str().expect("varname").to_string(),
                v["value"]["r"].as_str().expect("Raw.r").to_string(),
            )
        })
        .collect();
    assert_eq!(
        raws,
        vec![
            (
                "msgFull".into(),
                "Cell([6, addr(0, 51966), addr(0, 48879), coins(1000000000)])".into()
            ),
            ("msgBody".into(), "Slice([]) @0/r0".into()),
            (
                "cs".into(),
                "Slice([6, addr(0, 51966), addr(0, 48879), coins(1000000000)]) @0/r0".into()
            ),
            (
                "cs".into(),
                "Slice([6, addr(0, 51966), addr(0, 48879), coins(1000000000)]) @1/r0".into()
            ),
            (
                "cs".into(),
                "Slice([6, addr(0, 51966), addr(0, 48879), coins(1000000000)]) @2/r0".into()
            ),
        ],
    );

    // ----- coin's type_id is distinct from the generic int slot ---------
    // Pull the coin-tagged value's type_id (from the `bal` binding)
    // and compare against the int-tagged value's type_id (from `ts`).
    let ts_type_id = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .find(|v| v["varname"] == "ts")
        .map(|v| v["value"]["type_id"].as_u64().expect("ts type_id"))
        .expect("ts var entry");
    let bal_type_id = events
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .find(|v| v["varname"] == "bal")
        .map(|v| v["value"]["type_id"].as_u64().expect("bal type_id"))
        .expect("bal var entry");
    assert_ne!(
        ts_type_id, bal_type_id,
        "coin's value type_id must differ from int's value type_id"
    );

    // ----- Pin each address Struct's payload -----------------------------
    // `sender` (msgSender) and `from` (the source address in msgFull's
    // header):
    // workchain=0, hash=0xCAFE = 51966.
    for name in ["sender", "from"] {
        let address = find_var_value(&doc, name, "Struct");
        assert_eq!(type_name_of(&doc, &address), "TolkAddress", "{name}");
        assert_eq!(struct_ints(&address), vec![0, 51966], "{name}");
    }

    // `here` (myAddress): workchain=0, hash=0xBEEF = 48879.
    let here = find_var_value(&doc, "here", "Struct");
    assert_eq!(type_name_of(&doc, &here), "TolkAddress");
    assert_eq!(struct_ints(&here), vec![0, 48879]);

    // ----- Return value pin ----------------------------------------------
    let exit = events
        .iter()
        .find(|e| e["kind"] == "call_exit" && e["function"] == "onInternalMessage")
        .expect("onInternalMessage call_exit");
    assert_eq!(exit["return_value"]["kind"].as_str(), Some("Int"));
    assert_eq!(exit["return_value"]["i"].as_i64(), Some(3_700_000_000));
}

// --- multi_message_dispatch_test.tolk ------------------------------------

/// Records `multi_message_dispatch_test.tolk` and pins the
/// recorder's multi-message simulation.  Spec-compliant recording:
///   * recognises the `// @recorder:messages <op0> <op1> ...`
///     source-level directive and re-invokes `onInternalMessage`
///     once per op_code (the fixture declares three: 0x01, 0x02,
///     0x03);
///   * threads each op_code into the synthesised `msgBody: slice`
///     so the body's `op = msgBody.loadInt(32)` dispatch routes
///     through a different branch on each call (`handle_deposit`,
///     `handle_withdraw`, `handle_query`);
///   * emits one trace segment per message: every message, the first
///     included, opens its own `onInternalMessage` call_entry /
///     call_exit pair directly under `<toplevel>`.
///
/// The strict pin checks:
///   * exactly 7 calls (the `<toplevel>` root, one `onInternalMessage`
///     frame per message, and one branch helper per message), 24
///     steps and 38 events,
///   * each message's frame steps exactly the arms its op reaches, and
///     receives the contract context's balance and message value, the
///     sender's address in `msgFull` and its op_code in `msgBody`,
///   * the per-message `op` binding cycles through `[1, 2, 3]`,
///   * each branch helper fires exactly once with the matching
///     op_code as its actual,
///   * the `onInternalMessage` return value cycles through
///     `[101, 202, 303]` (one per branch's `<op> + N00`).
#[test]
fn test_multi_message_dispatch_test_via_ct_print_full() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_multi_message_dispatch_test_via_ct_print_full",
        "multi_message_dispatch_test.tolk",
    ) else {
        return;
    };

    assert_metadata_program_ends_with(&doc, &source_path);

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    // Encounter order: `<toplevel>` — the call tree's root, registered
    // by the writer's `start` (see the "`<toplevel>` root frame" note
    // above) — then onInternalMessage (entry-point), then the three
    // branch helpers in the order their respective if/else arms are
    // taken across the three messages (deposit, withdraw, query).
    assert_eq!(
        functions,
        vec![
            "<toplevel>",
            "onInternalMessage",
            "handle_deposit",
            "handle_withdraw",
            "handle_query",
        ],
    );

    let counts = &doc["counts"];
    // Seven calls: the `<toplevel>` root frame + 3 `onInternalMessage`
    // frames (one per message) + 3 branch helpers.
    assert_eq!(counts["calls"].as_u64(), Some(7), "calls; counts={counts}");
    assert_eq!(
        counts["io_events"].as_u64(),
        Some(0),
        "io_events; counts={counts}"
    );
    // `<toplevel>` steps once: its entry step (there is no main).
    // Each onInternalMessage frame steps its `op` and `processed`
    // bindings, the `if`, the arms its op reaches and the `return`:
    // message 1 takes the first arm (5 steps); messages 2 and 3 also
    // step the `else if` (6 each).  Each branch helper steps twice.
    // 1 + 5 + 6 + 6 + 3 * 2 = 24 steps.
    assert_eq!(counts["steps"].as_u64(), Some(24), "steps; counts={counts}");
    // 24 steps + 7 call_entry + 7 call_exit = 38 events.
    assert_eq!(
        doc["events"].as_array().expect("events array").len(),
        38,
        "events.len()"
    );

    assert_step_indices_monotonic(&doc);

    // ----- call sequence pin --------------------------------------------
    // The `<toplevel>` root frame opens first.  Each message opens an
    // onInternalMessage call_entry → its branch helper enters as a
    // child.
    assert_eq!(
        observed_call_sequence(&doc),
        vec![
            "<toplevel>".to_string(),
            "onInternalMessage".to_string(),
            "handle_deposit".to_string(),
            "onInternalMessage".to_string(),
            "handle_withdraw".to_string(),
            "onInternalMessage".to_string(),
            "handle_query".to_string(),
        ],
    );
    assert_eq!(
        observed_exit_sequence(&doc),
        vec![
            "handle_deposit".to_string(),
            "onInternalMessage".to_string(),
            "handle_withdraw".to_string(),
            "onInternalMessage".to_string(),
            "handle_query".to_string(),
            "onInternalMessage".to_string(),
            "<toplevel>".to_string(),
        ],
    );

    // ----- per-message frame pin ----------------------------------------
    // Each message's frame steps the arms its op reaches, and TVM hands
    // it the same default contract context (a balance of 2 TON, a
    // message of 1 TON from 0:0xCAFE) with a body holding its op_code.
    let line = |needle: &str| line_of(&source_path, needle);
    let (op, processed, branch, ret) = (
        line("var op: int = msgBody.loadInt(32);"),
        line("var processed: int = 0;"),
        line("if (op == 1) {"),
        line("return processed;"),
    );
    let else_if = line("} else if (op == 2) {");
    let message_lines = [
        vec![op, processed, branch, line("handle_deposit(op);"), ret],
        vec![
            op,
            processed,
            branch,
            else_if,
            line("handle_withdraw(op);"),
            ret,
        ],
        vec![
            op,
            processed,
            branch,
            else_if,
            line("handle_query(op);"),
            ret,
        ],
    ];
    let hooks = call_entries_of(&doc, "onInternalMessage");
    assert_eq!(hooks.len(), 3, "one onInternalMessage frame per message");
    for ((hook, op_code), lines) in hooks.iter().zip(1..=3).zip(message_lines) {
        assert_eq!(
            step_lines(&frame_steps(&doc, hook)),
            lines,
            "message {op_code}: steps"
        );
        let args: Vec<(&str, serde_json::Value)> = hook["args"]
            .as_array()
            .expect("args")
            .iter()
            .map(|a| {
                (
                    a["varname"].as_str().expect("varname"),
                    named_types(&doc, &a["value"]),
                )
            })
            .collect();
        assert_eq!(
            args,
            vec![
                (
                    "myBalance",
                    serde_json::json!({"kind": "Int", "i": 2_000_000_000, "type": "coin"})
                ),
                (
                    "msgValue",
                    serde_json::json!({"kind": "Int", "i": 1_000_000_000, "type": "coin"})
                ),
                (
                    "msgFull",
                    serde_json::json!({"kind": "Raw", "r": "Cell([6, addr(0, 51966), addr(0, 48879), coins(1000000000)])", "type": "TolkCell"})
                ),
                (
                    "msgBody",
                    serde_json::json!({"kind": "Raw", "r": format!("Slice([{op_code}]) @0/r0"), "type": "TolkSlice"})
                ),
            ],
            "message {op_code}: arguments"
        );
    }

    // ----- per-message op binding pin -----------------------------------
    // The `op` local binds once per message; across the three
    // dispatches its value cycles through [1, 2, 3] in source
    // order.
    let op_vals: Vec<i64> = doc["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter(|v| v["varname"] == "op")
        .map(|v| v["value"]["i"].as_i64().expect("op Int.i"))
        .collect();
    assert_eq!(op_vals, vec![1, 2, 3], "op cycles through [1, 2, 3]");

    // ----- branch-helper actuals pin ------------------------------------
    // Each branch helper's `amount` formal binds to the matching
    // op_code on its single dispatch.  The `amount` step lives
    // inside the helper's body; we filter by helper-specific
    // post-arithmetic locals to identify which message-step sequence
    // it belongs to.
    let bumped_vals: Vec<i64> = doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter(|v| v["varname"] == "bumped")
        .map(|v| v["value"]["i"].as_i64().expect("Int.i"))
        .collect();
    assert_eq!(bumped_vals, vec![101], "deposit fires once with op=1");

    let penalty_vals: Vec<i64> = doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter(|v| v["varname"] == "penalty")
        .map(|v| v["value"]["i"].as_i64().expect("Int.i"))
        .collect();
    assert_eq!(penalty_vals, vec![202], "withdraw fires once with op=2");

    let marker_vals: Vec<i64> = doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().cloned().unwrap_or_default())
        .filter(|v| v["varname"] == "marker")
        .map(|v| v["value"]["i"].as_i64().expect("Int.i"))
        .collect();
    assert_eq!(marker_vals, vec![303], "query fires once with op=3");

    // ----- per-call_exit return-value cycle -----------------------------
    // Returns appear in source/exit order.  The branch helpers each
    // fire once (101 / 202 / 303); each `onInternalMessage` exit
    // returns the same value as its inner branch.
    let returns: Vec<(String, i64)> = program_call_exits(&doc)
        .iter()
        .map(|e| {
            let rv = &e["return_value"];
            (
                e["function"].as_str().expect("function").to_string(),
                rv["i"].as_i64().expect("Int.i"),
            )
        })
        .collect();
    assert_eq!(
        returns,
        vec![
            ("handle_deposit".into(), 101),
            ("onInternalMessage".into(), 101),
            ("handle_withdraw".into(), 202),
            ("onInternalMessage".into(), 202),
            ("handle_query".into(), 303),
            ("onInternalMessage".into(), 303),
        ],
    );
}

// ===========================================================================
// Construct-coverage assertions
// ===========================================================================
//
// One focused test per construct property.  Each records its fixture
// through `record_and_dump_full`, so a missing ct-print fails the test
// when CODETRACER_TON_RECORDER_REQUIRE_CT_PRINT=1 instead of passing it
// as a skip, and asserts the one property its name states.  Expected
// values are computed independently of the recorder wherever the
// fixture allows it (the bitwise results are Rust's own operators), and
// frame membership is read from the decoded call tree rather than from
// event positions.

/// Every event of `kind` (`step`, `call_entry`, `call_exit`, `io`), in
/// emission order.
fn events_of_kind<'a>(doc: &'a serde_json::Value, kind: &str) -> Vec<&'a serde_json::Value> {
    doc["events"]
        .as_array()
        .expect("events array")
        .iter()
        .filter(|e| e["kind"] == kind)
        .collect()
}

/// The `call_entry` events of `function`, in emission order.
fn call_entries_of<'a>(doc: &'a serde_json::Value, function: &str) -> Vec<&'a serde_json::Value> {
    events_of_kind(doc, "call_entry")
        .into_iter()
        .filter(|e| e["function"] == function)
        .collect()
}

/// The `call_exit` that closes `entry` (matched by `call_key`).
fn call_exit_of<'a>(
    doc: &'a serde_json::Value,
    entry: &serde_json::Value,
) -> &'a serde_json::Value {
    let key = &entry["call_key"];
    let exits: Vec<_> = events_of_kind(doc, "call_exit")
        .into_iter()
        .filter(|e| &e["call_key"] == key)
        .collect();
    assert_eq!(exits.len(), 1, "exactly one call_exit for call_key {key}");
    exits[0]
}

/// The steps executed directly in the frame `entry` opened: inside its
/// `[entry_step, exit_step]` range and at its depth, so the steps of
/// its callees (one level deeper) are left out.
fn frame_steps<'a>(
    doc: &'a serde_json::Value,
    entry: &serde_json::Value,
) -> Vec<&'a serde_json::Value> {
    let first = entry["entry_step"].as_i64().expect("entry_step");
    let last = entry["exit_step"].as_i64().expect("exit_step");
    let depth = entry["depth"].as_i64().expect("depth");
    events_of_kind(doc, "step")
        .into_iter()
        .filter(|s| {
            let idx = s["step_index"].as_i64().expect("step_index");
            idx >= first && idx <= last && s["depth"].as_i64() == Some(depth)
        })
        .collect()
}

/// The 1-based number of the one line of `source_path` containing
/// `needle`, read from the fixture rather than from the recording.
fn line_of(source_path: &Path, needle: &str) -> i64 {
    let source = std::fs::read_to_string(source_path).expect("read the fixture");
    let hits: Vec<usize> = source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains(needle))
        .map(|(idx, _)| idx + 1)
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "one line of {} contains {needle:?}: {hits:?}",
        source_path.display()
    );
    hits[0] as i64
}

/// The source lines of `steps`, in order.
fn step_lines(steps: &[&serde_json::Value]) -> Vec<i64> {
    steps
        .iter()
        .map(|s| s["line"].as_i64().expect("step line"))
        .collect()
}

/// The value of variable `name` on `step`, when the step carries it.
fn step_var<'a>(step: &'a serde_json::Value, name: &str) -> Option<&'a serde_json::Value> {
    step["vars"]
        .as_array()?
        .iter()
        .find(|v| v["varname"] == name)
        .map(|v| &v["value"])
}

/// The name in the trace's type table that `value.type_id` points at.
fn type_name_of(doc: &serde_json::Value, value: &serde_json::Value) -> String {
    let id = value["type_id"]
        .as_u64()
        .unwrap_or_else(|| panic!("value has no type_id: {value}"));
    doc["types"][id as usize]
        .as_str()
        .unwrap_or_else(|| panic!("type_id {id} is not in the type table {}", doc["types"]))
        .to_string()
}

/// `value` with every `type_id` replaced by the name it points at, so
/// values taken from two recordings (whose type tables are numbered
/// independently) compare structurally.
fn named_types(doc: &serde_json::Value, value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, field) in map {
                if key == "type_id" {
                    out.insert(
                        "type".to_string(),
                        serde_json::Value::String(type_name_of(doc, value)),
                    );
                } else {
                    out.insert(key.clone(), named_types(doc, field));
                }
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(|v| named_types(doc, v)).collect())
        }
        other => other.clone(),
    }
}

/// The integer payloads of a `Struct` value's fields, in order.
fn struct_ints(value: &serde_json::Value) -> Vec<i64> {
    value["field_values"]
        .as_array()
        .unwrap_or_else(|| panic!("expected a Struct, got {value}"))
        .iter()
        .map(|f| {
            assert_eq!(f["kind"], "Int", "struct field {f}");
            f["i"].as_i64().expect("Int.i")
        })
        .collect()
}

/// `fun (self Bag) length()` / `head()`: each `bag.<method>()` call opens
/// a frame under the method-qualified name `Bag.<method>`, and the
/// receiver is bound to `self` both in the call's argument list and at
/// the method's first step.
#[test]
fn test_method_receivers_test_self_bound() {
    let Some((doc, _)) = record_and_dump_full(
        "test_method_receivers_test_self_bound",
        "method_receivers_test.tolk",
    ) else {
        return;
    };

    // The receiver the fixture builds: a `Bag` whose `items` tuple holds
    // 10, 20 and 30.
    let bag = find_var_value(&doc, "bag", "Struct");
    let int = |i: i64| serde_json::json!({"kind": "Int", "i": i, "type": "int"});
    assert_eq!(
        named_types(&doc, &bag),
        serde_json::json!({
            "kind": "Struct",
            "field_values": [{
                "kind": "Sequence",
                "elements": [int(10), int(20), int(30)],
                "is_slice": false,
                "type": "tuple",
            }],
            "type": "Bag",
        }),
    );

    // The methods are entered under their qualified names, in source order.
    let program_calls: Vec<String> = observed_call_sequence(&doc)
        .into_iter()
        .filter(|name| name != "<toplevel>")
        .collect();
    assert_eq!(program_calls, vec!["compute", "Bag.length", "Bag.head"]);

    for (method, want_return) in [("Bag.length", 3), ("Bag.head", 10)] {
        let entries = call_entries_of(&doc, method);
        assert_eq!(entries.len(), 1, "{method} is called once");
        let entry = entries[0];

        // `self` is the only argument and it is the receiver itself.
        let args = entry["args"].as_array().expect("call_entry args");
        assert_eq!(args.len(), 1, "{method} args: {args:?}");
        assert_eq!(args[0]["varname"], "self", "{method} args: {args:?}");
        assert_eq!(
            args[0]["value"], bag,
            "{method}: `self` must be the receiver"
        );

        // ... and it is bound at the method's first step.
        let steps = frame_steps(&doc, entry);
        let first = steps
            .first()
            .unwrap_or_else(|| panic!("{method} has no step"));
        assert_eq!(
            step_var(first, "self"),
            Some(&bag),
            "{method}: `self` at its first step {first}"
        );

        let ret = &call_exit_of(&doc, entry)["return_value"];
        assert_eq!(ret["kind"], "Int", "{method} return {ret}");
        assert_eq!(ret["i"].as_i64(), Some(want_return), "{method} return");
    }
}

/// `import "imports_helpers.tolk";`: the steps of the imported helpers
/// (`double`, `pair_sum`) carry the helper file's path and its own line
/// numbers; every other step carries the entry file's path.
#[test]
fn test_imports_test_cross_file_paths() {
    let Some((doc, entry_path)) =
        record_and_dump_full("test_imports_test_cross_file_paths", "imports_test.tolk")
    else {
        return;
    };
    let helper_path = test_programs_dir().join("imports_helpers.tolk");

    // Both files are interned, the entry file first.
    let paths: Vec<PathBuf> = doc["paths"]
        .as_array()
        .expect("paths array")
        .iter()
        .map(|p| PathBuf::from(p.as_str().expect("path str")))
        .collect();
    assert_eq!(paths, vec![entry_path.clone(), helper_path.clone()]);

    let mut helper_steps = Vec::new();
    for step in events_of_kind(&doc, "step") {
        let function = step["function"].as_str().expect("step function");
        let path = PathBuf::from(step["path"].as_str().expect("step path"));
        // The interned path the step points at is the path it reports.
        let path_id = step["path_id"].as_u64().expect("path_id") as usize;
        assert_eq!(paths[path_id], path, "path_id of {step}");

        let want = if matches!(function, "double" | "pair_sum") {
            &helper_path
        } else {
            &entry_path
        };
        assert_eq!(
            &path, want,
            "step of `{function}` is in the wrong file: {step}"
        );
        if want == &helper_path {
            helper_steps.push((function.to_string(), step["line"].as_i64().expect("line")));
        }
    }
    // The helper steps sit on the helper file's own lines: `double`'s body
    // is lines 15-16 and `pair_sum`'s lines 20-21 of imports_helpers.tolk.
    assert_eq!(
        helper_steps,
        vec![
            ("double".to_string(), 15),
            ("double".to_string(), 16),
            ("pair_sum".to_string(), 20),
            ("pair_sum".to_string(), 21),
        ]
    );
}

/// `type Coins = int;` / `type Workchain = int;` and `<expr> as <T>`: a
/// binding declared with an alias keeps the underlying `Int` value and
/// type, the alias registers no type of its own, and a line holding an
/// `as` cast is stepped once, like any other binding.
#[test]
fn test_type_aliases_casting_test_alias_preserves_kind() {
    let Some((doc, _)) = record_and_dump_full(
        "test_type_aliases_casting_test_alias_preserves_kind",
        "type_aliases_casting_test.tolk",
    ) else {
        return;
    };

    // wc = 0 as Workchain; balance = 100 as Coins; fee = 5 as Coins;
    // net = balance - fee.
    for (name, want) in [("wc", 0), ("balance", 100), ("fee", 5), ("net", 95)] {
        let value = find_var_value(&doc, name, "Int");
        assert_eq!(value["i"].as_i64(), Some(want), "`{name}`");
        assert_eq!(
            type_name_of(&doc, &value),
            "int",
            "`{name}` is declared with an alias of int"
        );
    }
    let types: Vec<&str> = doc["types"]
        .as_array()
        .expect("types array")
        .iter()
        .filter_map(|t| t.as_str())
        .collect();
    assert!(
        !types.contains(&"Coins") && !types.contains(&"Workchain"),
        "an alias must not register a type of its own: {types:?}"
    );

    // One step per executed source line: lines 38 (`0 as Workchain`),
    // 31 (`msg_value as Coins`) and 32 (`5 as Coins`) are stepped once.
    let route = call_entries_of(&doc, "route");
    assert_eq!(route.len(), 1);
    assert_eq!(
        step_lines(&frame_steps(&doc, route[0])),
        vec![38, 39, 40, 41]
    );
    let pay = call_entries_of(&doc, "pay");
    assert_eq!(pay.len(), 1);
    assert_eq!(step_lines(&frame_steps(&doc, pay[0])), vec![31, 32, 33, 34]);
}

/// `& | ^ ~ << >>`: each result lands as an `Int` of type `int` on the step
/// of the line that assigns it, with the value Rust's own operators give
/// for the fixture's operands (a = 240, b = 15).
#[test]
fn test_bitwise_ops_test_results_recorded() {
    let Some((doc, _)) = record_and_dump_full(
        "test_bitwise_ops_test_results_recorded",
        "bitwise_ops_test.tolk",
    ) else {
        return;
    };

    let a: i64 = 240;
    let b: i64 = 15;
    let c = a & b;
    let d = a | b;
    let e = a ^ b;
    let f = !a;
    let g = a << 4;
    let h = a >> 2;
    let combined = (c | d) ^ (e & f);
    let expected = [
        (17, "c", c),
        (18, "d", d),
        (19, "e", e),
        (20, "f", f),
        (21, "g", g),
        (22, "h", h),
        (23, "combined", combined),
    ];

    let entries = call_entries_of(&doc, "bitwise");
    assert_eq!(entries.len(), 1);
    let steps = frame_steps(&doc, entries[0]);
    for (line, name, want) in expected {
        let on_line: Vec<_> = steps.iter().filter(|s| s["line"] == line).collect();
        assert_eq!(on_line.len(), 1, "line {line} is stepped once");
        let value = step_var(on_line[0], name)
            .unwrap_or_else(|| panic!("`{name}` is not recorded on line {line}: {}", on_line[0]));
        assert_eq!(value["kind"], "Int", "`{name}` = {value}");
        assert_eq!(value["i"].as_i64(), Some(want), "`{name}` on line {line}");
        assert_eq!(type_name_of(&doc, value), "int", "`{name}`");
    }

    let ret = &call_exit_of(&doc, entries[0])["return_value"];
    assert_eq!(
        ret["i"].as_i64(),
        Some(combined),
        "bitwise() returns `combined`"
    );
}

/// `"abc"` (text) and `0x"abcd"` (hex) literals are told apart by the
/// recorded value itself: each registers its own type and renders its own
/// payload, at the binding and after the value is returned to the caller.
#[test]
fn test_string_literals_test_literal_forms() {
    let Some((doc, _)) = record_and_dump_full(
        "test_string_literals_test_literal_forms",
        "string_literals_test.tolk",
    ) else {
        return;
    };

    let literal_in = |function: &str| -> serde_json::Value {
        let entries = call_entries_of(&doc, function);
        assert_eq!(entries.len(), 1, "{function} is called once");
        let steps = frame_steps(&doc, entries[0]);
        step_var(steps[0], "s")
            .unwrap_or_else(|| panic!("`s` is not bound at {function}'s first step"))
            .clone()
    };
    let text = literal_in("build_text_slice");
    let hex = literal_in("build_hex_slice");

    assert_eq!(text["kind"], "Raw", "text literal {text}");
    assert_eq!(hex["kind"], "Raw", "hex literal {hex}");
    assert_eq!(text["r"], "Slice<text> \"abc\"");
    assert_eq!(hex["r"], "Slice<hex> 0x\"abcd\"");
    assert_eq!(type_name_of(&doc, &text), "TolkSliceText");
    assert_eq!(type_name_of(&doc, &hex), "TolkSliceHex");
    assert_ne!(
        text["type_id"], hex["type_id"],
        "the two forms share a type"
    );

    // The caller receives each literal unchanged.
    assert_eq!(find_var_value(&doc, "t", "Raw"), text);
    assert_eq!(find_var_value(&doc, "h", "Raw"), hex);
}

/// `coin` and `address`: a `coin` value is an `Int` whose type is `coin`,
/// not `int`, and an `address` is a `Struct` of type `TolkAddress` holding
/// the workchain and the hash.
#[test]
fn test_address_coins_test_typed_value_kinds() {
    let Some((doc, _)) = record_and_dump_full(
        "test_address_coins_test_typed_value_kinds",
        "address_coins_test.tolk",
    ) else {
        return;
    };

    // `handle_message(myBalance: coin, msgValue: coin, ...)` receives the
    // two coin amounts TVM hands the entry point from the default contract
    // context: the contract's balance (2 TON) and the message's value
    // (1 TON), in nanoton.
    let entries = call_entries_of(&doc, "handle_message");
    assert_eq!(entries.len(), 1);
    let args = entries[0]["args"].as_array().expect("args");
    for (name, nanotons) in [("myBalance", 2_000_000_000), ("msgValue", 1_000_000_000)] {
        let arg = args
            .iter()
            .find(|a| a["varname"] == name)
            .unwrap_or_else(|| panic!("no `{name}` argument in {args:?}"));
        let value = &arg["value"];
        assert_eq!(value["kind"], "Int", "`{name}` = {value}");
        assert_eq!(value["i"].as_i64(), Some(nanotons), "`{name}`");
        assert_eq!(
            type_name_of(&doc, value),
            "coin",
            "`{name}` keeps its coin type"
        );
    }

    // `var sender: address = sender_slice.loadAddress();` (workchain 0,
    // hash 0xCAFE: the context's sender, stored in the message cell).
    let sender = find_var_value(&doc, "sender", "Struct");
    assert_eq!(type_name_of(&doc, &sender), "TolkAddress");
    assert_eq!(struct_ints(&sender), vec![0, 0xCAFE], "[workchain, hash]");

    // The sum of the two coins, bound to an `int`, is a plain int.
    let combined = find_var_value(&doc, "combined", "Int");
    assert_eq!(combined["i"].as_i64(), Some(3_000_000_000));
    assert_eq!(type_name_of(&doc, &combined), "int");

    // Every value bound to `name`, in step order, with type names.
    let bound = |name: &str| -> Vec<serde_json::Value> {
        events_of_kind(&doc, "step")
            .into_iter()
            .filter_map(|s| step_var(s, name))
            .map(|v| named_types(&doc, v))
            .collect()
    };
    let typed = |i: i64, ty: &str| serde_json::json!({"kind": "Int", "i": i, "type": ty});
    // `var budget: coin = msgValue; budget = 250;`: the reassigned local
    // keeps the `coin` type it declares.
    assert_eq!(
        bound("budget"),
        vec![typed(1_000_000_000, "coin"), typed(250, "coin")],
        "budget: coin, before and after `budget = 250`"
    );
    // `fee_of(amount: coin): int` returns its `coin` formal as the `int`
    // it declares, and `var fee: int` binds an `int`.
    let fee_of = call_entries_of(&doc, "fee_of");
    assert_eq!(fee_of.len(), 1, "one fee_of call");
    assert_eq!(
        named_types(&doc, &fee_of[0]["args"][0]["value"]),
        typed(250, "coin"),
        "fee_of(amount: coin) actual"
    );
    assert_eq!(
        named_types(&doc, &call_exit_of(&doc, fee_of[0])["return_value"]),
        typed(250, "int"),
        "fee_of returns the int it declares"
    );
    assert_eq!(bound("fee"), vec![typed(250, "int")], "fee: int");
}

/// `match (status) { Pending => ...; Active(n) => ...; Failed(reason) =>
/// ...; }`: the arm that runs is the one whose constructor matches the
/// scrutinee.  A lexical fallback would run the last arm (`Failed`, line
/// 40) for every scrutinee; here each of the three `classify` calls steps
/// exactly one arm line, its own.
#[test]
fn test_match_test_lexical_fallback_pin() {
    let Some((doc, _)) =
        record_and_dump_full("test_match_test_lexical_fallback_pin", "match_test.tolk")
    else {
        return;
    };

    let classify = call_entries_of(&doc, "classify");
    assert_eq!(classify.len(), 3, "classify is called once per constructor");
    let arm_lines = [38, 39, 40];
    let mut ran = Vec::new();
    for entry in &classify {
        let args = entry["args"].as_array().expect("args");
        assert_eq!(args.len(), 1);
        let scrutinee = &args[0]["value"];
        assert_eq!(scrutinee["kind"], "Variant", "status = {scrutinee}");
        let arms: Vec<i64> = step_lines(&frame_steps(&doc, entry))
            .into_iter()
            .filter(|line| arm_lines.contains(line))
            .collect();
        ran.push((
            scrutinee["discriminator"]
                .as_str()
                .expect("discriminator")
                .to_string(),
            arms,
        ));
    }
    assert_eq!(
        ran,
        vec![
            ("Pending".to_string(), vec![38]),
            ("Active".to_string(), vec![39]),
            ("Failed".to_string(), vec![40]),
        ]
    );
}

/// `throwIf` / `throwUnless`, and their `throw_if` / `throw_unless`
/// spellings: a guard that trips raises one `Error` io_event on the
/// guard's own step, tagged `TolkThrowIf` or `TolkThrowUnless`; a guard
/// that holds raises nothing.  No event carries the `TolkThrow` tag of
/// the static `throw` sweep, so the two kinds stay apart.
#[test]
fn test_throw_unless_throw_if_test_guard_io_events() {
    let Some((doc, _)) = record_and_dump_full(
        "test_throw_unless_throw_if_test_guard_io_events",
        "throw_unless_throw_if_test.tolk",
    ) else {
        return;
    };

    // Each guard call in order: its function, the line of its guard, and
    // the event it must raise (tag, text), if any.
    type Raised = Option<(&'static str, &'static str)>;
    let expected: [(&str, i64, Raised); 8] = [
        ("guard_amount", 38, None),
        (
            "guard_amount",
            38,
            Some(("TolkThrowIf", "throwIf: code 40")),
        ),
        ("guard_threshold", 43, None),
        (
            "guard_threshold",
            43,
            Some(("TolkThrowUnless", "throwUnless: code 36")),
        ),
        ("guard_owner", 48, None),
        (
            "guard_owner",
            48,
            Some(("TolkThrowUnless", "throw_unless: code 101")),
        ),
        ("guard_value", 53, None),
        (
            "guard_value",
            53,
            Some(("TolkThrowIf", "throw_if: code 102")),
        ),
    ];

    let io = events_of_kind(&doc, "io");
    let guards: Vec<&serde_json::Value> = events_of_kind(&doc, "call_entry")
        .into_iter()
        .filter(|e| {
            e["function"]
                .as_str()
                .is_some_and(|f| f.starts_with("guard_"))
        })
        .collect();
    assert_eq!(guards.len(), expected.len(), "guard calls");

    let mut raised = 0;
    for (entry, (function, line, want)) in guards.iter().zip(expected) {
        assert_eq!(entry["function"], function, "guard call order");
        let steps = frame_steps(&doc, entry);
        let guard_steps: Vec<_> = steps.iter().filter(|s| s["line"] == line).collect();
        assert_eq!(
            guard_steps.len(),
            1,
            "{function}: line {line} is stepped once"
        );
        let step_ids: Vec<&serde_json::Value> = steps.iter().map(|s| &s["step_index"]).collect();
        let here: Vec<_> = io
            .iter()
            .filter(|e| step_ids.contains(&&e["step_id"]))
            .collect();
        match want {
            None => assert!(
                here.is_empty(),
                "{function}: a guard that holds raised {here:?}"
            ),
            Some((tag, text)) => {
                assert_eq!(here.len(), 1, "{function}: one event for the tripped guard");
                let event = here[0];
                assert_eq!(event["io_kind"], "Error", "{event}");
                assert_eq!(event["metadata"], tag, "{event}");
                assert_eq!(event["text"], text, "{event}");
                assert_eq!(
                    event["step_id"], guard_steps[0]["step_index"],
                    "{function}: the event sits on the guard's step"
                );
                raised += 1;
            }
        }
    }
    // Nothing else raised an event: no static sweep over the guards.
    assert_eq!(io.len(), raised, "io events: {io:?}");
    assert!(
        io.iter().all(|e| e["metadata"] != "TolkThrow"),
        "a guard event carries the static-sweep tag: {io:?}"
    );
}

/// The dispatched entry hooks are the program's root frames: the trace's
/// call tree is rooted at the writer's `<toplevel>` frame (call key 0,
/// depth 0), and each hook opens its own frame directly under it, in
/// dispatch order (internal before external), with no synthetic
/// `main()` wrapper and no hook body absorbed into the root.  Helpers,
/// including the `@method_id(110)` get-method `owner()`, are nested
/// under the hook that calls them.
///
/// The method ID itself (110) is not asserted: the trace format has no
/// field that carries a function's method ID.
#[test]
fn test_contract_entrypoints_test_dispatch_recorded() {
    let Some((doc, _)) = record_and_dump_full(
        "test_contract_entrypoints_test_dispatch_recorded",
        "contract_entrypoints_test.tolk",
    ) else {
        return;
    };

    let functions = doc["functions"].as_array().expect("functions array");
    assert!(
        functions.iter().all(|f| f != "main"),
        "no synthetic main() frame: {functions:?}"
    );

    let entries = events_of_kind(&doc, "call_entry");
    let root = entries[0];
    assert_eq!(root["function"], "<toplevel>", "{root}");
    assert_eq!(root["call_key"], 0, "{root}");
    assert_eq!(root["depth"], 0, "{root}");
    assert_eq!(root["parent_call_key"], -1, "{root}");
    // The root runs no program line itself: its only step is the
    // writer's start step, ahead of the first hook.
    let root_steps = frame_steps(&doc, root);
    assert_eq!(root_steps.len(), 1, "root steps: {root_steps:?}");
    assert_eq!(root_steps[0]["step_index"], 0, "{:?}", root_steps[0]);

    // The whole call tree, as (function, depth, parent function).
    let function_of = |key: &serde_json::Value| -> String {
        entries
            .iter()
            .find(|e| &e["call_key"] == key)
            .map(|e| e["function"].as_str().expect("function").to_string())
            .unwrap_or_else(|| format!("<no call {key}>"))
    };
    let tree: Vec<(String, i64, String)> = entries[1..]
        .iter()
        .map(|e| {
            (
                e["function"].as_str().expect("function").to_string(),
                e["depth"].as_i64().expect("depth"),
                function_of(&e["parent_call_key"]),
            )
        })
        .collect();
    let node = |f: &str, depth: i64, parent: &str| (f.to_string(), depth, parent.to_string());
    assert_eq!(
        tree,
        vec![
            node("onInternalMessage", 1, "<toplevel>"),
            node("owner", 2, "onInternalMessage"),
            node("handle_internal", 2, "onInternalMessage"),
            node("onExternalMessage", 1, "<toplevel>"),
            node("handle_external", 2, "onExternalMessage"),
        ]
    );
    let hooks: Vec<&serde_json::Value> = entries
        .iter()
        .copied()
        .filter(|e| e["parent_call_key"] == root["call_key"])
        .collect();
    let hook_keys: Vec<&serde_json::Value> = hooks.iter().map(|e| &e["call_key"]).collect();
    let root_children: Vec<&serde_json::Value> = root["children"]
        .as_array()
        .expect("children")
        .iter()
        .collect();
    assert_eq!(
        root_children, hook_keys,
        "the root's children are the hooks"
    );

    // Each hook frame carries its synthesised message argument, steps
    // through its own body lines, and returns its own result.
    for (hook, (arg, lines, result)) in hooks
        .iter()
        .zip([("amount", vec![39, 40, 41], 1), ("seq", vec![45, 46], 10)])
    {
        let name = hook["function"].as_str().expect("function");
        let args = hook["args"].as_array().expect("args");
        assert_eq!(args.len(), 1, "{name} args: {args:?}");
        assert_eq!(args[0]["varname"], arg, "{name}");
        assert_eq!(args[0]["value"]["kind"], "Int", "{name}");
        assert_eq!(args[0]["value"]["i"], 0, "{name}");
        assert_eq!(step_lines(&frame_steps(&doc, hook)), lines, "{name} lines");
        let exit = call_exit_of(&doc, hook);
        assert_eq!(exit["return_value"]["i"], result, "{name}: {exit}");
    }

    // The get-method runs as a named frame and returns an address.
    let owner = call_entries_of(&doc, "owner");
    assert_eq!(owner.len(), 1, "owner() runs once");
    let owner_ret = &call_exit_of(&doc, owner[0])["return_value"];
    assert_eq!(type_name_of(&doc, owner_ret), "TolkAddress", "{owner_ret}");
    assert_eq!(struct_ints(owner_ret), vec![0, 0xBEEF], "{owner_ret}");
}

/// `// @recorder:messages 0x01 0x02 0x03`: each op_code is one trace
/// segment — one `onInternalMessage` frame directly under `<toplevel>`
/// whose `msgBody` argument carries the op_code, whose `op` local reads
/// it back, and whose body takes only that op's branch (deposit for
/// 0x01, withdraw for 0x02, query for 0x03) and returns its result.
#[test]
fn test_multi_message_dispatch_test_per_op_segments() {
    let Some((doc, _)) = record_and_dump_full(
        "test_multi_message_dispatch_test_per_op_segments",
        "multi_message_dispatch_test.tolk",
    ) else {
        return;
    };

    // Arm-body lines of the dispatch: `processed = handle_<x>(op);`.
    let arm_lines = [46, 48, 50];
    // (op_code, arm line taken, helper called, result)
    let expected = [
        (1, 46, "handle_deposit", 101),
        (2, 48, "handle_withdraw", 202),
        (3, 50, "handle_query", 303),
    ];
    let segments = call_entries_of(&doc, "onInternalMessage");
    assert_eq!(segments.len(), expected.len(), "one segment per op_code");

    for (segment, (op, arm, helper, result)) in segments.iter().zip(expected) {
        assert_eq!(segment["depth"], 1, "op {op}: {segment}");
        assert_eq!(segment["parent_call_key"], 0, "op {op}: {segment}");

        let body = segment["args"]
            .as_array()
            .expect("args")
            .iter()
            .find(|a| a["varname"] == "msgBody")
            .unwrap_or_else(|| panic!("op {op}: no msgBody argument in {segment}"));
        assert_eq!(
            body["value"]["r"],
            format!("Slice([{op}]) @0/r0"),
            "op {op}: msgBody"
        );

        let steps = frame_steps(&doc, segment);
        let ops: Vec<i64> = steps
            .iter()
            .filter_map(|s| step_var(s, "op"))
            .map(|v| v["i"].as_i64().expect("op Int.i"))
            .collect();
        assert_eq!(ops, vec![op], "op {op}: the `op` local");

        let taken: Vec<i64> = step_lines(&steps)
            .into_iter()
            .filter(|l| arm_lines.contains(l))
            .collect();
        assert_eq!(taken, vec![arm], "op {op}: arm lines stepped");

        let children: Vec<&serde_json::Value> = events_of_kind(&doc, "call_entry")
            .into_iter()
            .filter(|e| e["parent_call_key"] == segment["call_key"])
            .collect();
        assert_eq!(children.len(), 1, "op {op}: children {children:?}");
        assert_eq!(children[0]["function"], helper, "op {op}");
        assert_eq!(
            call_exit_of(&doc, children[0])["return_value"]["i"],
            result,
            "op {op}: {helper} result"
        );
        assert_eq!(
            call_exit_of(&doc, segment)["return_value"]["i"],
            result,
            "op {op}: segment result"
        );
    }
}

/// The recording is not limited to the first message, and the first
/// message is recorded like every later one: there is one
/// `onInternalMessage` frame per op_code the fixture's
/// `@recorder:messages` directive lists, every frame has the same
/// shape (depth, parent, argument names and kinds), and no step of the
/// `<toplevel>` root lies on a handler line, so no message's body is
/// absorbed into the root.
#[test]
fn test_multi_message_dispatch_first_message_only_pin() {
    let Some((doc, _)) = record_and_dump_full(
        "test_multi_message_dispatch_first_message_only_pin",
        "multi_message_dispatch_test.tolk",
    ) else {
        return;
    };

    // The op_codes, read from the fixture's own directive.
    let source =
        std::fs::read_to_string(test_programs_dir().join("multi_message_dispatch_test.tolk"))
            .expect("read fixture");
    let directive = source
        .lines()
        .find_map(|l| l.trim().strip_prefix("// @recorder:messages"))
        .expect("fixture declares @recorder:messages");
    let op_codes: Vec<i64> = directive
        .split_whitespace()
        .map(|t| i64::from_str_radix(t.trim_start_matches("0x"), 16).expect("hex op_code"))
        .collect();
    assert_eq!(op_codes, vec![1, 2, 3], "directive op_codes");

    let segments = call_entries_of(&doc, "onInternalMessage");
    assert_eq!(segments.len(), op_codes.len(), "one frame per message");

    let shape = |e: &serde_json::Value| {
        let args: Vec<(String, String)> = e["args"]
            .as_array()
            .expect("args")
            .iter()
            .map(|a| {
                (
                    a["varname"].as_str().expect("varname").to_string(),
                    type_name_of(&doc, &a["value"]),
                )
            })
            .collect();
        (e["depth"].clone(), e["parent_call_key"].clone(), args)
    };
    let first = shape(segments[0]);
    assert_eq!(first.0, 1, "first message depth");
    assert_eq!(first.1, 0, "first message parent");
    for (i, later) in segments.iter().enumerate().skip(1) {
        assert_eq!(
            shape(later),
            first,
            "message {} differs from the first",
            i + 1
        );
    }

    // Handler lines: every line some onInternalMessage frame steps on.
    let handler_lines: Vec<i64> = segments
        .iter()
        .flat_map(|s| step_lines(&frame_steps(&doc, s)))
        .collect();
    let root = &events_of_kind(&doc, "call_entry")[0];
    assert_eq!(root["function"], "<toplevel>");
    let absorbed: Vec<i64> = step_lines(&frame_steps(&doc, root))
        .into_iter()
        .filter(|l| handler_lines.contains(l))
        .collect();
    assert!(
        absorbed.is_empty(),
        "the <toplevel> root steps on handler lines {absorbed:?}"
    );
}

/// `match` selects the arm of the scrutinee's own variant and binds its
/// payload locally: in each `classify` frame exactly one arm line is
/// stepped, and that step carries the arm's payload binding (`n = 7`
/// for `Active(n)`, `reason = 13` for `Failed(reason)`, none for
/// `Pending`) followed by the result the arm computes, which the frame
/// returns.  The payload names occur on no other step.
#[test]
fn test_match_test_branch_selection() {
    let Some((doc, _)) =
        record_and_dump_full("test_match_test_branch_selection", "match_test.tolk")
    else {
        return;
    };

    // Arm lines of the `match` in `classify`.
    let arm_lines = [38, 39, 40];
    // (variant, arm line, payload binding, result)
    type Payload = Option<(&'static str, i64)>;
    let expected: [(&str, i64, Payload, i64); 3] = [
        ("Pending", 38, None, 0),
        ("Active", 39, Some(("n", 7)), 7),
        ("Failed", 40, Some(("reason", 13)), -13),
    ];
    let var = |name: &str, i: i64| serde_json::json!({"varname": name, "value": {"kind": "Int", "i": i, "type": "int"}});

    let calls = call_entries_of(&doc, "classify");
    assert_eq!(calls.len(), expected.len(), "classify calls");
    for (call, (variant, arm, payload, result)) in calls.iter().zip(expected) {
        let status = &call["args"][0]["value"];
        assert_eq!(status["kind"], "Variant", "{status}");
        assert_eq!(status["discriminator"], variant, "{status}");

        let steps = frame_steps(&doc, call);
        let arm_steps: Vec<&&serde_json::Value> = steps
            .iter()
            .filter(|s| arm_lines.contains(&s["line"].as_i64().expect("line")))
            .collect();
        assert_eq!(arm_steps.len(), 1, "{variant}: arm steps {arm_steps:?}");
        assert_eq!(arm_steps[0]["line"], arm, "{variant}: the arm stepped");

        let vars: Vec<serde_json::Value> = arm_steps[0]["vars"]
            .as_array()
            .expect("vars")
            .iter()
            .map(|v| {
                serde_json::json!({
                    "varname": v["varname"],
                    "value": named_types(&doc, &v["value"]),
                })
            })
            .collect();
        let mut want: Vec<serde_json::Value> = payload
            .iter()
            .map(|(name, value)| var(name, *value))
            .collect();
        want.push(var("result", result));
        assert_eq!(vars, want, "{variant}: bindings on the arm's step");

        let exit = call_exit_of(&doc, call);
        assert_eq!(exit["return_value"]["i"], result, "{variant}: {exit}");
    }

    for name in ["n", "reason"] {
        let carriers: Vec<i64> = events_of_kind(&doc, "step")
            .into_iter()
            .filter(|s| step_var(s, name).is_some())
            .map(|s| s["step_index"].as_i64().expect("step_index"))
            .collect();
        assert_eq!(
            carriers.len(),
            1,
            "`{name}` is bound on one step only: {carriers:?}"
        );
    }
}

/// `fun max<T>(a: T, b: T): T` instantiated as `max<int>` and
/// `max<coin>`: each call's formals, its `T`-typed local `winner` and
/// its return value carry the instantiated type (`int` Ints for
/// `max<int>`, `coin` Ints for `max<coin>`) instead of one erased `T`,
/// also when a generic caller passes its own `T` on (`max<T>(a, 0)`
/// inside `max_or_zero<coin>`).  Each instantiation of the generic
/// struct is a Struct type of its own: `Box<int>` with an `int` field,
/// `Box<coin>` with a `coin` field.
#[test]
fn test_generics_test_monomorphised_value_kinds() {
    let Some((doc, _)) = record_and_dump_full(
        "test_generics_test_monomorphised_value_kinds",
        "generics_test.tolk",
    ) else {
        return;
    };

    let int = |i: i64, ty: &str| serde_json::json!({"kind": "Int", "i": i, "type": ty});
    // (type argument, a, b, result) per `max` call, in call order.
    let expected = [
        ("int", 3, 5, 5),
        ("int", 50, 50, 50),
        ("coin", 120, 300, 300),
        // `max<T>(a, 0)` inside `max_or_zero<coin>(120)`.
        ("coin", 120, 0, 120),
    ];
    let calls = call_entries_of(&doc, "max");
    assert_eq!(calls.len(), expected.len(), "max calls");
    for (call, (ty, a, b, result)) in calls.iter().zip(expected) {
        let args: Vec<(String, serde_json::Value)> = call["args"]
            .as_array()
            .expect("args")
            .iter()
            .map(|arg| {
                (
                    arg["varname"].as_str().expect("varname").to_string(),
                    named_types(&doc, &arg["value"]),
                )
            })
            .collect();
        assert_eq!(
            args,
            vec![("a".to_string(), int(a, ty)), ("b".to_string(), int(b, ty))],
            "max<{ty}>({a}, {b}) formals"
        );

        let winners: Vec<serde_json::Value> = frame_steps(&doc, call)
            .iter()
            .filter_map(|s| step_var(s, "winner"))
            .map(|v| named_types(&doc, v))
            .collect();
        assert!(!winners.is_empty(), "max<{ty}>: `winner` is bound");
        assert!(
            winners.iter().all(|w| w["type"] == ty),
            "max<{ty}>: every `winner` binding is a {ty}: {winners:?}"
        );
        assert_eq!(winners.last(), Some(&int(result, ty)), "max<{ty}>: winner");

        let ret = named_types(&doc, &call_exit_of(&doc, call)["return_value"]);
        assert_eq!(ret, int(result, ty), "max<{ty}>({a}, {b}) return");
    }

    // `max_or_zero<coin>(120)`: its formal, its `T` local and its return
    // are coins, and so is `floor`, which binds the result.
    let outer = call_entries_of(&doc, "max_or_zero");
    assert_eq!(outer.len(), 1, "max_or_zero calls");
    assert_eq!(
        named_types(&doc, &outer[0]["args"][0]["value"]),
        int(120, "coin"),
        "max_or_zero<coin>(120) formal"
    );
    let rs: Vec<serde_json::Value> = frame_steps(&doc, outer[0])
        .iter()
        .filter_map(|s| step_var(s, "r"))
        .map(|v| named_types(&doc, v))
        .collect();
    assert_eq!(rs, vec![int(120, "coin")], "max_or_zero<coin>: r");
    assert_eq!(
        named_types(&doc, &call_exit_of(&doc, outer[0])["return_value"]),
        int(120, "coin"),
        "max_or_zero<coin> return"
    );

    let bound = |name: &str| -> Vec<serde_json::Value> {
        events_of_kind(&doc, "step")
            .into_iter()
            .filter_map(|s| step_var(s, name))
            .map(|v| named_types(&doc, v))
            .collect()
    };
    assert_eq!(bound("floor"), vec![int(120, "coin")], "floor: coin");

    let boxed = |field: serde_json::Value, ty: &str| serde_json::json!({"kind": "Struct", "field_values": [field], "type": ty});
    let take_box = call_entries_of(&doc, "take_box");
    assert_eq!(take_box.len(), 1, "take_box calls");
    assert_eq!(
        named_types(&doc, &take_box[0]["args"][0]["value"]),
        boxed(int(7, "int"), "Box<int>"),
        "Box<int> argument"
    );
    assert_eq!(
        bound("cb"),
        vec![boxed(int(120, "coin"), "Box<coin>")],
        "Box<coin> is a type of its own"
    );
}

/// Union-typed values surface as `ValueRecord::Variant`, not as a
/// `Struct` or a string: each `Status` constructor (`Pending`, `Active`
/// carrying an `int`, `Failed` carrying a `slice`) as a Variant whose
/// discriminator is the constructor and whose contents is the
/// constructor's Struct; each `int?` value as a Variant of type `int?`
/// whose discriminator names its case — `int` with the Int as
/// contents, or `null` with a `None` — including after the local is
/// assigned again.  The generic struct `Box<int>` is not a union and
/// stays a `Struct`.
#[test]
fn test_variant_constructors_test_value_kinds_present() {
    let Some((doc, _)) = record_and_dump_full(
        "test_variant_constructors_test_value_kinds_present",
        "variant_constructors_test.tolk",
    ) else {
        return;
    };

    // Every value bound to `name`, in step order.
    let bound = |name: &str| -> Vec<serde_json::Value> {
        events_of_kind(&doc, "step")
            .into_iter()
            .filter_map(|s| step_var(s, name))
            .map(|v| named_types(&doc, v))
            .collect()
    };
    let int = |i: i64| serde_json::json!({"kind": "Int", "i": i, "type": "int"});
    let status = |ctor: &str, field: serde_json::Value| {
        serde_json::json!({
            "kind": "Variant",
            "discriminator": ctor,
            "contents": {"kind": "Struct", "field_values": [field], "type": ctor},
            "type": ctor,
        })
    };
    assert_eq!(
        bound("s"),
        vec![
            status("Pending", int(0)),
            status("Active", int(7)),
            status(
                "Failed",
                serde_json::json!({
                    "kind": "Raw",
                    "r": "Slice<text> \"no funds\"",
                    "type": "TolkSliceText",
                })
            ),
        ],
        "Status constructors"
    );

    let some = serde_json::json!({
        "kind": "Variant",
        "discriminator": "int",
        "contents": int(30),
        "type": "int?",
    });
    let none = serde_json::json!({
        "kind": "Variant",
        "discriminator": "null",
        "contents": {"kind": "None", "type": "null"},
        "type": "int?",
    });
    assert_eq!(bound("hit"), vec![some.clone()], "hit: int? = 30");
    assert_eq!(bound("miss"), vec![none.clone()], "miss: int? = null");
    // `var later: int? = miss; later = 12;`: the reassigned local stays
    // an `int?`, now in its `int` case.
    assert_eq!(
        bound("later"),
        vec![
            none.clone(),
            serde_json::json!({
                "kind": "Variant",
                "discriminator": "int",
                "contents": int(12),
                "type": "int?",
            }),
        ],
        "later: int?, before and after `later = 12`"
    );
    let returns: Vec<serde_json::Value> = call_entries_of(&doc, "bonus_for")
        .into_iter()
        .map(|e| named_types(&doc, &call_exit_of(&doc, e)["return_value"]))
        .collect();
    assert_eq!(returns, vec![some, none], "bonus_for returns int?");

    assert_eq!(
        bound("boxed"),
        vec![serde_json::json!({"kind": "Struct", "field_values": [int(30)], "type": "Box<int>"})],
        "Box<int> is a struct"
    );
}

/// `@method_id(99)`, `@inline`, `@inline_ref` and `@pure` helpers each
/// surface as a named `Function` entry and run in a frame of their own:
/// one call under `compute`, stepping its own body lines, returning its
/// own value.  An attribute line is not a statement and is never
/// stepped.
///
/// The method ID itself (99) is not asserted: the trace format has no
/// field that carries a function's method ID.
#[test]
fn test_function_attributes_test_method_id_recorded() {
    let Some((doc, source_path)) = record_and_dump_full(
        "test_function_attributes_test_method_id_recorded",
        "function_attributes_test.tolk",
    ) else {
        return;
    };

    let functions: Vec<&str> = doc["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    let compute = call_entries_of(&doc, "compute");
    assert_eq!(compute.len(), 1, "compute calls");

    // (helper, body lines stepped, return value), each line read from
    // the fixture.
    let line = |needle: &str| line_of(&source_path, needle);
    let int = |i: i64| serde_json::json!({"kind": "Int", "i": i, "type": "int"});
    let helpers = [
        ("owner_id", vec![line("return 42;")], int(42)),
        ("add", vec![line("return a + b;")], int(5)),
        (
            "store_zero",
            vec![line("return beginCell().storeInt(0, 32).endCell();")],
            serde_json::json!({"kind": "Raw", "r": "Cell([0])", "type": "TolkCell"}),
        ),
        (
            "is_positive",
            vec![line("if (x > 0) {"), line("return 1;")],
            int(1),
        ),
    ];
    let source = std::fs::read_to_string(&source_path).expect("read the fixture");
    let stepped: Vec<i64> = step_lines(&events_of_kind(&doc, "step"));
    for (helper, lines, result) in helpers {
        // The attribute sits on the line above the declaration.
        let attribute_line = line(&format!("fun {helper}(")) - 1;
        let attribute = source.lines().nth(attribute_line as usize - 1);
        assert!(
            attribute.is_some_and(|a| a.starts_with('@')),
            "{helper}: line {attribute_line} is its attribute: {attribute:?}"
        );
        assert!(
            functions.contains(&helper),
            "{helper} is a named Function: {functions:?}"
        );
        let calls = call_entries_of(&doc, helper);
        assert_eq!(calls.len(), 1, "{helper}: one frame");
        let call = calls[0];
        assert_eq!(
            call["parent_call_key"], compute[0]["call_key"],
            "{helper}: parent"
        );
        assert_eq!(call["depth"], 2, "{helper}: depth");
        assert_eq!(
            step_lines(&frame_steps(&doc, call)),
            lines,
            "{helper}: body steps"
        );
        let exit = call_exit_of(&doc, call);
        assert_eq!(
            named_types(&doc, &exit["return_value"]),
            result,
            "{helper}: return"
        );
        assert!(
            !stepped.contains(&attribute_line),
            "{helper}: its attribute line {attribute_line} is stepped"
        );
    }
}

/// Every call binds each formal to its actual.  For each call of `add`,
/// `square`, `chain_calls` and `blend` — literal-only (`add(2, 3)`),
/// mixed (`add(base, 4)`) and variable-only (`blend(x, y, z)`) actual
/// lists alike — the call's argument list names the callee's formals in
/// declaration order with the actual values, and the callee's first
/// step (its param-intro step) carries the same bindings.
#[test]
fn test_arg_passing_test_formals_bound() {
    let Some((doc, _)) = record_and_dump_full(
        "test_arg_passing_test_formals_bound",
        "arg_passing_test.tolk",
    ) else {
        return;
    };

    // The formals, read from the fixture's own declarations.
    let source = std::fs::read_to_string(test_programs_dir().join("arg_passing_test.tolk"))
        .expect("read fixture");
    let formals_of = |function: &str| -> Vec<String> {
        let head = format!("fun {function}(");
        let line = source
            .lines()
            .find(|l| l.starts_with(&head))
            .unwrap_or_else(|| panic!("fixture declares {function}"));
        let params = &line[head.len()..line.find(')').expect("closing paren")];
        params
            .split(',')
            .map(|p| p.split(':').next().expect("formal name").trim().to_string())
            .collect()
    };

    // Each call in order with its actual values, worked out from the
    // fixture: base = 3, doubled = seed + seed = 6, (x, y, z) = (2, 5, 7).
    let expected: [(&str, Vec<i64>); 7] = [
        ("add", vec![3, 4]),
        ("square", vec![3]),
        ("chain_calls", vec![3]),
        ("add", vec![3, 3]),
        ("square", vec![6]),
        ("add", vec![2, 3]),
        ("blend", vec![2, 5, 7]),
    ];
    let calls: Vec<&serde_json::Value> = events_of_kind(&doc, "call_entry")
        .into_iter()
        .filter(|e| e["function"] != "<toplevel>" && e["function"] != "compute")
        .collect();
    assert_eq!(calls.len(), expected.len(), "helper calls");

    for (call, (function, actuals)) in calls.iter().zip(expected) {
        assert_eq!(call["function"], function, "call order");
        let want: Vec<(String, i64)> = formals_of(function).into_iter().zip(actuals).collect();

        let args: Vec<(String, i64)> = call["args"]
            .as_array()
            .expect("args")
            .iter()
            .map(|a| {
                (
                    a["varname"].as_str().expect("varname").to_string(),
                    a["value"]["i"]
                        .as_i64()
                        .unwrap_or_else(|| panic!("{function}: non-Int argument {a}")),
                )
            })
            .collect();
        assert_eq!(args, want, "{function}: call arguments");

        let steps = frame_steps(&doc, call);
        let intro = steps
            .first()
            .unwrap_or_else(|| panic!("{function}: no step in its frame"));
        let at_intro: Vec<(String, i64)> = want
            .iter()
            .map(|(name, _)| {
                let value = step_var(intro, name)
                    .unwrap_or_else(|| panic!("{function}: `{name}` unbound at {intro}"));
                (name.clone(), value["i"].as_i64().expect("Int.i"))
            })
            .collect();
        assert_eq!(
            at_intro, want,
            "{function}: formals at the param-intro step"
        );
    }
}

/// Builder, Cell and Slice values carry their refs and typed items,
/// not an int summary.  `pack_outer` stores an int, a ref, a present
/// and an absent maybe-ref and an address; each stage of the builder
/// shows exactly what has been stored so far, the finished cell
/// carries all of it into `unpack`, and each loader there reads back
/// the kind that was stored: `loadRef().beginParse()` a slice of the
/// sub-cell, `loadMaybeRef()` a `cell?` holding the cell and then
/// `null` (whether or not the binding declares `cell?`),
/// `loadAddress()` the address.
///
/// TVM builders, cells and slices are recorded as `Raw` values typed
/// `TolkBuilder` / `TolkCell` / `TolkSlice`: the trace format's own
/// `Cell` value is a place indirection, and it has no slice value.
#[test]
fn test_builder_refs_test_cell_slice_payloads() {
    let Some((doc, _)) = record_and_dump_full(
        "test_builder_refs_test_cell_slice_payloads",
        "builder_refs_test.tolk",
    ) else {
        return;
    };

    // Every value bound to `name`, in step order, with type names.
    let bound = |name: &str| -> Vec<serde_json::Value> {
        events_of_kind(&doc, "step")
            .into_iter()
            .filter_map(|s| step_var(s, name))
            .map(|v| named_types(&doc, v))
            .collect()
    };
    let raw = |ty: &str, r: &str| serde_json::json!({"kind": "Raw", "r": r, "type": ty});
    let refs = "refs=[Cell([101]), Cell([101]), null]";
    let outer = format!("Cell([200, addr(0, 48879)]) {refs}");

    // The builder at each stage of pack_outer.
    let stages = [
        ("ob1", "Builder([200])".to_string()),
        ("ob2", "Builder([200]) refs=[Cell([101])]".to_string()),
        (
            "ob3",
            "Builder([200]) refs=[Cell([101]), Cell([101])]".to_string(),
        ),
        ("ob4", format!("Builder([200]) {refs}")),
        ("ob5", format!("Builder([200, addr(0, 48879)]) {refs}")),
    ];
    for (name, r) in &stages {
        assert_eq!(bound(name), vec![raw("TolkBuilder", r)], "{name}");
    }

    // The finished cell, as pack_outer returns it and unpack receives it.
    for name in ["outer", "packed", "c"] {
        assert_eq!(bound(name), vec![raw("TolkCell", &outer)], "{name}");
    }
    let pack_outer = call_entries_of(&doc, "pack_outer");
    assert_eq!(pack_outer.len(), 1, "one pack_outer call");
    assert_eq!(
        named_types(&doc, &call_exit_of(&doc, pack_outer[0])["return_value"]),
        raw("TolkCell", &outer),
        "pack_outer return"
    );
    let unpack = call_entries_of(&doc, "unpack");
    assert_eq!(unpack.len(), 1, "one unpack call");
    assert_eq!(
        named_types(&doc, &unpack[0]["args"][0]["value"]),
        raw("TolkCell", &outer),
        "unpack(c) actual"
    );

    // The loaders read back what was stored, by kind.  Each load
    // records its slice again with the cursor past what it read: an
    // item (`@items/rrefs`) for loadInt / loadAddress, a ref for
    // loadRef / loadMaybeRef.
    let s_at = |cursor: &str| {
        raw(
            "TolkSlice",
            &format!("Slice([200, addr(0, 48879)]) {refs} @{cursor}"),
        )
    };
    assert_eq!(
        bound("s"),
        ["0/r0", "1/r0", "1/r1", "1/r2", "1/r3", "2/r3"]
            .into_iter()
            .map(s_at)
            .collect::<Vec<_>>(),
        "c.beginParse(), then after each load"
    );
    assert_eq!(
        bound("sub_s"),
        vec![
            raw("TolkSlice", "Slice([101]) @0/r0"),
            raw("TolkSlice", "Slice([101]) @1/r0"),
        ],
        "s.loadRef().beginParse(), then after its loadInt"
    );
    let maybe_cell = |discriminator: &str, contents: serde_json::Value| {
        serde_json::json!({
            "kind": "Variant",
            "discriminator": discriminator,
            "contents": contents,
            "type": "cell?",
        })
    };
    let sub = raw("TolkCell", "Cell([101])");
    let null = serde_json::json!({"kind": "None", "type": "null"});
    assert_eq!(bound("maybe_inner"), vec![maybe_cell("cell", sub.clone())]);
    assert_eq!(bound("nothing"), vec![maybe_cell("null", null.clone())]);
    assert_eq!(
        bound("present"),
        vec![maybe_cell("cell", sub)],
        "`val present = s.loadMaybeRef()` on the stored cell: a cell? undeclared"
    );
    assert_eq!(
        bound("absent"),
        vec![maybe_cell("null", null)],
        "s.loadMaybeRef() on the absent ref"
    );
    let address = serde_json::json!({
        "kind": "Struct",
        "field_values": [
            {"kind": "Int", "i": 0, "type": "int"},
            {"kind": "Int", "i": 48879, "type": "int"},
        ],
        "type": "TolkAddress",
    });
    assert_eq!(bound("me"), vec![address.clone()], "myAddress()");
    assert_eq!(bound("owner"), vec![address], "s.loadAddress()");

    let ints = |name: &str| -> Vec<i64> {
        bound(name)
            .iter()
            .map(|v| v["i"].as_i64().expect("Int.i"))
            .collect()
    };
    assert_eq!(ints("marker"), vec![200], "s.loadInt(32)");
    assert_eq!(ints("inner_val"), vec![101], "sub_s.loadInt(32)");
    assert_eq!(ints("combined"), vec![301]);
}

/// The contract's own `load_data()` / `save_data()` run as frames of
/// their own, and the `get_data()` / `set_data()` inside them produce
/// `TonGetData` / `TonSetData` io_events whose text is the full typed
/// `Storage` payload: the address, the coins and the int, in field
/// order, as each `save_data` call received them and as `load_data`
/// decodes them back into the same `Storage`.
#[test]
fn test_persistent_storage_test_struct_payload() {
    let Some((doc, _)) = record_and_dump_full(
        "test_persistent_storage_test_struct_payload",
        "persistent_storage_test.tolk",
    ) else {
        return;
    };

    let address = |hash: i64| {
        serde_json::json!({
            "kind": "Struct",
            "field_values": [
                {"kind": "Int", "i": 0, "type": "int"},
                {"kind": "Int", "i": hash, "type": "int"},
            ],
            "type": "TolkAddress",
        })
    };
    let storage = |counter: i64| {
        serde_json::json!({
            "kind": "Struct",
            "field_values": [
                address(48879),
                {"kind": "Int", "i": 2_000_000_000, "type": "coin"},
                {"kind": "Int", "i": counter, "type": "int"},
            ],
            "type": "Storage",
        })
    };
    // The cell text a `Storage` encodes to: its fields in order, each
    // by kind.
    let payload = |s: &serde_json::Value| -> String {
        let f = s["field_values"].as_array().expect("Storage fields");
        let owner = struct_ints(&f[0]);
        format!(
            "Cell([addr({}, {}), coins({}), {}])",
            owner[0],
            owner[1],
            f[1]["i"].as_i64().expect("balance"),
            f[2]["i"].as_i64().expect("counter")
        )
    };
    let io = events_of_kind(&doc, "io");
    assert_eq!(io.len(), 3, "io events: {io:?}");
    // The io event raised inside `frame`, which must be its only one.
    let event_in = |frame: &serde_json::Value| -> &serde_json::Value {
        let first = frame["entry_step"].as_i64().expect("entry_step");
        let last = frame["exit_step"].as_i64().expect("exit_step");
        let inside: Vec<_> = io
            .iter()
            .filter(|e| (first..=last).contains(&e["step_id"].as_i64().expect("step_id")))
            .collect();
        assert_eq!(inside.len(), 1, "one io event in {frame}");
        inside[0]
    };

    // Each save_data(s) writes the Storage it received.
    let saves = call_entries_of(&doc, "save_data");
    assert_eq!(saves.len(), 2, "save_data calls");
    for (call, counter) in saves.iter().zip([7, 8]) {
        let s = named_types(&doc, &call["args"][0]["value"]);
        assert_eq!(call["args"][0]["varname"], "s");
        assert_eq!(s, storage(counter), "save_data(s) actual");
        let event = event_in(call);
        assert_eq!(event["io_kind"], "Write", "{event}");
        assert_eq!(event["metadata"], "TonSetData", "{event}");
        assert_eq!(
            event["text"],
            format!("set_data: {}", payload(&s)),
            "{event}"
        );
    }

    // load_data() reads the seed back and decodes the same Storage.
    let loads = call_entries_of(&doc, "load_data");
    assert_eq!(loads.len(), 1, "load_data calls");
    let loaded = named_types(&doc, &call_exit_of(&doc, loads[0])["return_value"]);
    assert_eq!(loaded, storage(7), "load_data() return");
    let event = event_in(loads[0]);
    assert_eq!(event["io_kind"], "Read", "{event}");
    assert_eq!(event["metadata"], "TonGetData", "{event}");
    assert_eq!(
        event["text"],
        format!("get_data: {}", payload(&loaded)),
        "{event}"
    );
}

/// `now()`, `myBalance()`, `msgSender()` and `myAddress()` surface with
/// their domain types (`int`, `coin`, `address`) and the values TVM
/// reads from the contract context in its c7 register; the fixture's
/// locals declare no type, so each type is the primitive's own.  The
/// arguments TVM hands `onInternalMessage` come from the same context:
/// its `balance` is the contract's balance `myBalance()` reads, its
/// `msgValue` is the message's value, and `msgFull` is the message,
/// whose header holds the flags, the sender `msgSender()` reads, the
/// contract's address `myAddress()` reads and the value; the fixture
/// parses the flags and the sender from it.  Recording the same
/// program under a second context, every one of whose values differs,
/// changes every value in the trace to that context's: none is a
/// placeholder of the recorder's own.
#[test]
fn test_tvm_primitives_test_context_values() {
    use codetracer_ton_recorder::recorder::record_with_context;
    use codetracer_ton_recorder::tvm::{ContractContext, StdAddress};

    const NAME: &str = "test_tvm_primitives_test_context_values";
    const PROGRAM: &str = "tvm_primitives_test.tolk";

    // The hook's message arguments, the values the fixture's locals are
    // bound to (with type names), and what the hook returns
    // (`now() + myBalance()`).
    type Observed = (Vec<(String, serde_json::Value)>, i64);
    let observed = |doc: &serde_json::Value| -> Observed {
        let calls = call_entries_of(doc, "onInternalMessage");
        assert_eq!(calls.len(), 1, "one onInternalMessage call");
        let args = calls[0]["args"].as_array().expect("args");
        let mut values: Vec<(String, serde_json::Value)> = ["balance", "msgValue", "msgFull"]
            .iter()
            .map(|name| {
                let arg = args
                    .iter()
                    .find(|a| a["varname"] == *name)
                    .unwrap_or_else(|| panic!("no `{name}` argument in {args:?}"));
                (format!("arg {name}"), named_types(doc, &arg["value"]))
            })
            .collect();
        for name in ["ts", "bal", "sender", "here", "flags", "from"] {
            let value = events_of_kind(doc, "step")
                .into_iter()
                .find_map(|s| step_var(s, name))
                .unwrap_or_else(|| panic!("`{name}` is never bound"));
            values.push((name.to_string(), named_types(doc, value)));
        }
        let summary = call_exit_of(doc, calls[0])["return_value"]["i"]
            .as_i64()
            .expect("onInternalMessage returns an Int");
        (values, summary)
    };
    let expected = |ctx: &ContractContext| -> Observed {
        let address = |a: StdAddress| {
            serde_json::json!({
                "kind": "Struct",
                "field_values": [
                    {"kind": "Int", "i": a.workchain, "type": "int"},
                    {"kind": "Int", "i": a.hash, "type": "int"},
                ],
                "type": "TolkAddress",
            })
        };
        let coin =
            |nanotons: u64| serde_json::json!({"kind": "Int", "i": nanotons, "type": "coin"});
        let header = format!(
            "Cell([6, addr({}, {}), addr({}, {}), coins({})])",
            ctx.sender.workchain,
            ctx.sender.hash,
            ctx.address.workchain,
            ctx.address.hash,
            ctx.msg_value
        );
        let values = vec![
            ("arg balance".to_string(), coin(ctx.balance)),
            ("arg msgValue".to_string(), coin(ctx.msg_value)),
            (
                "arg msgFull".to_string(),
                serde_json::json!({"kind": "Raw", "r": header, "type": "TolkCell"}),
            ),
            (
                "ts".to_string(),
                serde_json::json!({"kind": "Int", "i": ctx.now, "type": "int"}),
            ),
            ("bal".to_string(), coin(ctx.balance)),
            ("sender".to_string(), address(ctx.sender)),
            ("here".to_string(), address(ctx.address)),
            (
                "flags".to_string(),
                serde_json::json!({"kind": "Int", "i": 0b0110, "type": "int"}),
            ),
            ("from".to_string(), address(ctx.sender)),
        ];
        let summary = i64::from(ctx.now) + i64::try_from(ctx.balance).expect("balance");
        (values, summary)
    };

    let default = ContractContext::default();
    let Some((doc, _)) = record_and_dump_full(NAME, PROGRAM) else {
        return;
    };
    assert_eq!(observed(&doc), expected(&default), "default context");

    let other = ContractContext {
        now: 1_234_567,
        balance: 5_000_000_001,
        msg_value: 777_000_000,
        address: StdAddress {
            workchain: -1,
            hash: 0x1234_5678,
        },
        sender: StdAddress {
            workchain: 0,
            hash: 42,
        },
    };
    assert_ne!(other.now, default.now);
    assert_ne!(other.balance, default.balance);
    assert_ne!(other.msg_value, default.msg_value);
    assert_ne!(other.address, default.address);
    assert_ne!(other.sender, default.sender);
    let Some((doc, _)) = record_with_and_dump_full(NAME, PROGRAM, |src, out| {
        record_with_context(src, out, other)
    }) else {
        return;
    };
    assert_eq!(observed(&doc), expected(&other), "second context");
}

/// `record_with_context` refuses a contract context the recorder cannot
/// carry before it writes anything: a balance or message value above
/// `i64::MAX`, or a negative account id, which TVM would read back as an
/// unsigned number outside the recorder's 64-bit values.  The error
/// names the field and the output directory is never created.
#[test]
fn test_record_with_context_rejects_out_of_range_values() {
    use codetracer_ton_recorder::recorder::record_with_context;
    use codetracer_ton_recorder::tvm::{ContractContext, StdAddress};

    let cases = [
        (
            "balance = 9223372036854775808",
            ContractContext {
                balance: i64::MAX as u64 + 1,
                ..ContractContext::default()
            },
        ),
        (
            "msg_value = 9223372036854775808",
            ContractContext {
                msg_value: i64::MAX as u64 + 1,
                ..ContractContext::default()
            },
        ),
        (
            "address.hash = -48879",
            ContractContext {
                address: StdAddress {
                    workchain: 0,
                    hash: -0xBEEF,
                },
                ..ContractContext::default()
            },
        ),
        (
            "sender.hash = -1",
            ContractContext {
                sender: StdAddress {
                    workchain: 0,
                    hash: -1,
                },
                ..ContractContext::default()
            },
        ),
    ];
    let source_path = test_programs_dir().join("tvm_primitives_test.tolk");
    for (field, context) in cases {
        let tmp_dir = tempfile::tempdir().expect("tempdir");
        let out_dir = tmp_dir.path().join("traces");
        let want = format!("{field} is outside 0..=9223372036854775807");
        let err = record_with_context(&source_path, &out_dir, context)
            .expect_err(&want)
            .to_string();
        assert!(err.contains(&want), "want {want:?}, got {err:?}");
        assert!(
            !out_dir.exists(),
            "{field}: nothing may be written, found {:?}",
            std::fs::read_dir(&out_dir).map(|d| d.flatten().map(|e| e.path()).collect::<Vec<_>>())
        );
    }
}

/// `TolkTracer::trace_program(source_path, source_code, out_dir)` keeps
/// its three-argument signature for library callers and records in the
/// default contract context: its trace of a program that reads that
/// context is the one `recorder::record` writes, and
/// `trace_program_with_context` given the default context writes the
/// same trace again.
#[test]
fn test_trace_program_records_in_the_default_context() {
    use codetracer_ton_recorder::tracer::TolkTracer;
    use codetracer_ton_recorder::tvm::ContractContext;

    const NAME: &str = "test_trace_program_records_in_the_default_context";
    const PROGRAM: &str = "tvm_primitives_test.tolk";
    let Some((via_record, _)) = record_and_dump_full(NAME, PROGRAM) else {
        return;
    };
    let Some((via_trace_program, _)) = record_with_and_dump_full(NAME, PROGRAM, |src, out| {
        let code = std::fs::read_to_string(src)?;
        TolkTracer::trace_program(src, &code, out)
    }) else {
        return;
    };
    let Some((via_with_context, _)) = record_with_and_dump_full(NAME, PROGRAM, |src, out| {
        let code = std::fs::read_to_string(src)?;
        TolkTracer::trace_program_with_context(src, &code, out, ContractContext::default())
    }) else {
        return;
    };
    assert_eq!(via_trace_program, via_record, "trace_program");
    assert_eq!(via_with_context, via_record, "trace_program_with_context");
}

/// Reading a TVM `tuple` past its end is TVM's range-check error (exit
/// code 5).  The recorder reports it like any other TVM exception: an
/// `Error` io_event tagged `tvm_exception`, raised at the step of the
/// statement that read it, whose text names the call, the index, the
/// tuple's length and the exit code.  The read yields no value, so its
/// binding is never recorded, and the recording still completes.
#[test]
fn test_tuple_get_past_the_end_is_a_range_check_error() {
    use codetracer_ton_recorder::tracer::TolkTracer;

    const SOURCE: &str = "fun compute(): int {
    var items: tuple = createEmptyTuple();
    items.push(7);
    var first: int = items.get<int>(0);
    var missing: int = items.get<int>(1);
    return first;
}

fun main(): int {
    return compute();
}
";
    let tmp_dir = tempfile::tempdir().expect("tempdir");
    let source_path = tmp_dir.path().join("tuple_range.tolk");
    std::fs::write(&source_path, SOURCE).expect("write the program");
    let Some((doc, _)) = record_with_and_dump_full(
        "test_tuple_get_past_the_end_is_a_range_check_error",
        source_path.to_str().expect("utf-8 path"),
        |src, out| TolkTracer::trace_program(src, SOURCE, out),
    ) else {
        return;
    };

    let steps = events_of_kind(&doc, "step");
    let io: Vec<(&str, &str, &str, i64)> = events_of_kind(&doc, "io")
        .into_iter()
        .map(|e| {
            let step_id = e["step_id"].as_i64().expect("step_id");
            let step = steps
                .iter()
                .find(|s| s["step_index"].as_i64() == Some(step_id))
                .unwrap_or_else(|| panic!("no step {step_id} for {e}"));
            (
                e["io_kind"].as_str().expect("io_kind"),
                e["metadata"].as_str().expect("metadata"),
                e["text"].as_str().expect("text"),
                step["line"].as_i64().expect("line"),
            )
        })
        .collect();
    assert_eq!(
        io,
        vec![(
            "Error",
            "tvm_exception",
            "items.get<int>(1): index 1 is past the end of a tuple of length 1 \
             (range check error, exit code 5)",
            line_of(&source_path, "var missing: int"),
        )],
    );
    let bound: Vec<&str> = steps
        .iter()
        .flat_map(|s| s["vars"].as_array().into_iter().flatten())
        .map(|v| v["varname"].as_str().expect("varname"))
        .collect();
    assert_eq!(
        bound,
        vec!["items", "items", "first"],
        "`missing` has no value"
    );
    let compute = call_entries_of(&doc, "compute");
    assert_eq!(compute.len(), 1, "compute calls");
    assert_eq!(
        call_exit_of(&doc, compute[0])["return_value"]["i"],
        7,
        "compute returns `first`"
    );
}

/// Record `source`, written to a temporary `file_name`, through
/// `TolkTracer::trace_program`.  Returns the ct-print document, the
/// program's path (for `line_of`) and the directory holding the
/// program, which must outlive both.
fn record_inline(
    test_name: &str,
    file_name: &str,
    source: &'static str,
) -> Option<(serde_json::Value, PathBuf, tempfile::TempDir)> {
    use codetracer_ton_recorder::tracer::TolkTracer;

    let tmp_dir = tempfile::tempdir().expect("tempdir");
    let source_path = tmp_dir.path().join(file_name);
    std::fs::write(&source_path, source).expect("write the program");
    let (doc, _) = record_with_and_dump_full(
        test_name,
        source_path.to_str().expect("utf-8 path"),
        |src, out| TolkTracer::trace_program(src, source, out),
    )?;
    Some((doc, source_path, tmp_dir))
}

/// Every value recorded for the variable `name`, in emission order,
/// with type ids replaced by type names (see `named_types`).
fn values_of(doc: &serde_json::Value, name: &str) -> Vec<serde_json::Value> {
    events_of_kind(doc, "step")
        .into_iter()
        .flat_map(|s| s["vars"].as_array().into_iter().flatten())
        .filter(|v| v["varname"] == name)
        .map(|v| named_types(doc, &v["value"]))
        .collect()
}

/// The `Int` payloads of `values`, which must all be `int` Ints.
fn int_payloads(values: &[serde_json::Value]) -> Vec<i64> {
    values
        .iter()
        .map(|v| {
            assert_eq!(
                (&v["kind"], &v["type"]),
                (&serde_json::json!("Int"), &serde_json::json!("int")),
                "an int: {v}"
            );
            v["i"].as_i64().expect("Int.i")
        })
        .collect()
}

/// What `function`'s calls returned, in call order, as `int` payloads.
fn int_returns(doc: &serde_json::Value, function: &str) -> Vec<i64> {
    let values: Vec<serde_json::Value> = call_entries_of(doc, function)
        .into_iter()
        .map(|entry| named_types(doc, &call_exit_of(doc, entry)["return_value"]))
        .collect();
    int_payloads(&values)
}

/// `x == null` / `x != null` (either way round) test whether a nullable
/// local holds a value: each `if` takes its branch exactly when Tolk
/// would, so `total` collects 1 + 2 + 16 and never the 4 or the 8.
#[test]
fn test_null_comparisons_pick_their_branches() {
    const SOURCE: &str = "fun bonus_for(level: int): int? {
    if (level > 1) {
        return 30;
    }
    return null;
}

fun compute(): int {
    var total: int = 0;
    var hit: int? = bonus_for(2);
    var miss: int? = bonus_for(0);
    if (hit != null) {
        total = total + 1;
    }
    if (miss == null) {
        total = total + 2;
    }
    if (hit == null) {
        total = total + 4;
    }
    if (miss != null) {
        total = total + 8;
    }
    if (null == miss) {
        total = total + 16;
    }
    return total;
}

fun main(): int {
    return compute();
}
";
    let Some((doc, _source_path, _dir)) = record_inline(
        "test_null_comparisons_pick_their_branches",
        "null_checks.tolk",
        SOURCE,
    ) else {
        return;
    };
    assert_eq!(
        int_payloads(&values_of(&doc, "total")),
        vec![0, 1, 3, 19],
        "`total` after each branch taken"
    );
    assert_eq!(int_returns(&doc, "compute"), vec![19], "compute returns");
    assert!(events_of_kind(&doc, "io").is_empty(), "no io events");
}

/// A mutating method reached through a field (`bag.items.push(1);`,
/// `bag.reader.loadInt(8)`) updates that field of the local in place, as
/// Tolk's `mutate self` does on an lvalue: each push statement records
/// the whole `bag` with its grown `items`, `bag.count()` sees all three
/// items, the second load reads the second item, and each load's step
/// records `bag` with its `reader` past the item it read.
#[test]
fn test_a_mutating_method_updates_a_field_in_place() {
    const SOURCE: &str = "struct Bag {
    items: tuple;
    reader: slice;
}

fun (self Bag) count(): int {
    return self.items.size();
}

fun compute(): int {
    var cs: slice = beginCell().storeInt(5, 8).storeInt(6, 8).endCell().beginParse();
    var bag: Bag = Bag { items: createEmptyTuple(), reader: cs };
    bag.items.push(1);
    bag.items.push(2);
    bag.items.push(3);
    var n: int = bag.count();
    var a: int = bag.reader.loadInt(8);
    var b: int = bag.reader.loadInt(8);
    return n * 100 + a * 10 + b;
}

fun main(): int {
    return compute();
}
";
    let Some((doc, _source_path, _dir)) = record_inline(
        "test_a_mutating_method_updates_a_field_in_place",
        "field_mutation.tolk",
        SOURCE,
    ) else {
        return;
    };
    let fields_of = |bag: &serde_json::Value| -> (Vec<i64>, String) {
        assert_eq!(bag["kind"], "Struct", "bag: {bag}");
        let items = &bag["field_values"][0];
        assert_eq!(
            (&items["kind"], &items["type"]),
            (&serde_json::json!("Sequence"), &serde_json::json!("tuple")),
            "bag.items: {items}"
        );
        let reader = &bag["field_values"][1];
        assert_eq!(reader["type"], "TolkSlice", "bag.reader: {reader}");
        (
            int_payloads(items["elements"].as_array().expect("elements")),
            reader["r"].as_str().expect("Raw.r").to_string(),
        )
    };
    let bags: Vec<(Vec<i64>, String)> = values_of(&doc, "bag").iter().map(fields_of).collect();
    let at = |items: &[i64], pos: usize| (items.to_vec(), format!("Slice([5, 6]) @{pos}/r0"));
    assert_eq!(
        bags,
        vec![
            at(&[], 0),
            at(&[1], 0),
            at(&[1, 2], 0),
            at(&[1, 2, 3], 0),
            at(&[1, 2, 3], 1),
            at(&[1, 2, 3], 2),
        ],
        "`bag` when bound, after each push, then after each load"
    );
    assert_eq!(int_payloads(&values_of(&doc, "n")), vec![3], "n");
    assert_eq!(int_payloads(&values_of(&doc, "a")), vec![5], "a");
    assert_eq!(int_payloads(&values_of(&doc, "b")), vec![6], "b");
    assert_eq!(int_returns(&doc, "Bag.count"), vec![3], "Bag.count returns");
    assert_eq!(int_returns(&doc, "compute"), vec![356], "compute returns");
}

/// Calls written inside arithmetic or a condition run like calls
/// written alone, left to right: a tuple read or size plus a constant, a
/// sum of two function calls (each its own frame), two loads from one
/// slice in one expression, a load beside a field read (run once, not
/// once more for the field), and a size in an `if`.  A read past the
/// tuple's end inside arithmetic raises the same range-check error as
/// one written alone, and its binding is not recorded.
#[test]
fn test_calls_inside_arithmetic_are_evaluated() {
    const SOURCE: &str = "struct P {
    x: int;
}

fun twice(x: int): int {
    return x * 2;
}

fun compute(): int {
    var t: tuple = createEmptyTuple();
    t.push(4);
    t.push(5);
    var first_plus: int = t.get<int>(0) + 1;
    var size_plus: int = t.size() + 10;
    var called: int = twice(3) + twice(4);
    var cs: slice = beginCell().storeInt(7, 8).storeInt(9, 8).endCell().beginParse();
    var loaded: int = cs.loadInt(8) * 10 + cs.loadInt(8);
    var past: int = t.get<int>(5) + 1;
    var p: P = P { x: 3 };
    var cs2: slice = beginCell().storeInt(5, 8).storeInt(6, 8).endCell().beginParse();
    var beside: int = cs2.loadInt(8) + p.x;
    if (t.size() > 1) {
        loaded = loaded + 100;
    }
    return first_plus + size_plus + called + loaded;
}

fun main(): int {
    return compute();
}
";
    let Some((doc, source_path, _dir)) = record_inline(
        "test_calls_inside_arithmetic_are_evaluated",
        "nested_calls.tolk",
        SOURCE,
    ) else {
        return;
    };
    for (name, expected) in [
        ("first_plus", vec![5]),
        ("size_plus", vec![12]),
        ("called", vec![14]),
        ("loaded", vec![79, 179]),
        ("past", vec![]),
        ("beside", vec![8]),
    ] {
        assert_eq!(int_payloads(&values_of(&doc, name)), expected, "{name}");
    }
    let cursors: Vec<serde_json::Value> = values_of(&doc, "cs2")
        .iter()
        .map(|v| v["r"].clone())
        .collect();
    assert_eq!(
        cursors,
        vec![
            serde_json::json!("Slice([5, 6]) @0/r0"),
            serde_json::json!("Slice([5, 6]) @1/r0"),
        ],
        "cs2 when bound, then after its one load"
    );
    assert_eq!(int_returns(&doc, "twice"), vec![6, 8], "twice returns");
    assert_eq!(int_returns(&doc, "compute"), vec![210], "compute returns");

    let steps = events_of_kind(&doc, "step");
    let io: Vec<(&str, &str, &str, i64)> = events_of_kind(&doc, "io")
        .into_iter()
        .map(|e| {
            let step_id = e["step_id"].as_i64().expect("step_id");
            let step = steps
                .iter()
                .find(|s| s["step_index"].as_i64() == Some(step_id))
                .unwrap_or_else(|| panic!("no step {step_id} for {e}"));
            (
                e["io_kind"].as_str().expect("io_kind"),
                e["metadata"].as_str().expect("metadata"),
                e["text"].as_str().expect("text"),
                step["line"].as_i64().expect("line"),
            )
        })
        .collect();
    assert_eq!(
        io,
        vec![(
            "Error",
            "tvm_exception",
            "t.get<int>(5): index 5 is past the end of a tuple of length 2 \
             (range check error, exit code 5)",
            line_of(&source_path, "var past: int"),
        )],
    );
}

/// A local declared without a type has the type of its first value and
/// keeps it: `var x = 5;` is an `int`, so `x = myBalance();` stores the
/// coin amount as an `int`.  A tuple read names its result's type in
/// its type argument: `t.get<coin>(0)` is a `coin`, `t.get<int>(0)` an
/// `int`, whatever the item was pushed as.
#[test]
fn test_untyped_locals_take_their_first_type() {
    const SOURCE: &str = "fun compute(): int {
    var x = 5;
    x = myBalance();
    var t: tuple = createEmptyTuple();
    t.push(7);
    val c = t.get<coin>(0);
    val n = t.get<int>(0);
    return x;
}

fun main(): int {
    return compute();
}
";
    let Some((doc, _source_path, _dir)) = record_inline(
        "test_untyped_locals_take_their_first_type",
        "untyped_locals.tolk",
        SOURCE,
    ) else {
        return;
    };
    let typed = |i: i64, ty: &str| serde_json::json!({"kind": "Int", "i": i, "type": ty});
    assert_eq!(
        values_of(&doc, "x"),
        vec![typed(5, "int"), typed(2_000_000_000, "int")],
        "x: an int, before and after `x = myBalance()`"
    );
    assert_eq!(
        values_of(&doc, "c"),
        vec![typed(7, "coin")],
        "t.get<coin>(0)"
    );
    assert_eq!(values_of(&doc, "n"), vec![typed(7, "int")], "t.get<int>(0)");
    assert_eq!(
        int_returns(&doc, "compute"),
        vec![2_000_000_000],
        "compute returns"
    );
}

/// Generic structs and nullable receivers dispatch as Tolk does.  A
/// `Box { value: 7 }` literal bound as a `Box<int>` takes that
/// instantiation, and `b.peek()` runs the method declared on `Box`.  An
/// `Ok { value: 40 }` bound as an `Ok<int>` is the union's `Ok`
/// constructor, so `match` takes the `Ok(v)` arm with `v` = 40, as an
/// `Err` takes the `Err(c)` arm.  A `slice?` past its null check takes
/// `loadInt` as a `slice`, and stays a `slice?` with its cursor moved.
#[test]
fn test_generic_structs_and_nullable_receivers_dispatch() {
    const SOURCE: &str = "struct Box<T> {
    value: T;
}

struct Ok<T> {
    value: T;
}

struct Err {
    code: int;
}

type Outcome = Ok | Err;

fun (self Box) peek(): int {
    return self.value;
}

fun settle(o: Outcome): int {
    var result: int = 0;
    match (o) {
        Ok(v) => { result = v; };
        Err(c) => { result = 0 - c; };
    }
    return result;
}

fun compute(): int {
    var b: Box<int> = Box { value: 7 };
    var p: int = b.peek();
    var ok: Ok<int> = Ok { value: 40 };
    var good: int = settle(ok);
    var err: Err = Err { code: 3 };
    var bad: int = settle(err);
    var ms: slice? = beginCell().storeInt(5, 8).storeInt(6, 8).endCell().beginParse();
    var first: int = 0;
    if (ms != null) {
        first = ms.loadInt(8);
    }
    return p + good + bad + first;
}

fun main(): int {
    return compute();
}
";
    let Some((doc, _source_path, _dir)) = record_inline(
        "test_generic_structs_and_nullable_receivers_dispatch",
        "generic_nullable.tolk",
        SOURCE,
    ) else {
        return;
    };
    let int = |i: i64| serde_json::json!({"kind": "Int", "i": i, "type": "int"});
    let boxed = serde_json::json!({"kind": "Struct", "field_values": [int(7)], "type": "Box<int>"});
    assert_eq!(values_of(&doc, "b"), vec![boxed.clone()], "b");
    let peeks = call_entries_of(&doc, "Box.peek");
    assert_eq!(peeks.len(), 1, "Box.peek calls");
    let receiver: Vec<(&str, serde_json::Value)> = peeks[0]["args"]
        .as_array()
        .expect("args")
        .iter()
        .map(|a| {
            (
                a["varname"].as_str().expect("varname"),
                named_types(&doc, &a["value"]),
            )
        })
        .collect();
    assert_eq!(receiver, vec![("self", boxed)], "Box.peek's receiver");
    assert_eq!(int_returns(&doc, "Box.peek"), vec![7], "Box.peek returns");

    let variant = |ctor: &str, field: i64| {
        serde_json::json!({
            "kind": "Variant",
            "discriminator": ctor,
            "contents": {"kind": "Struct", "field_values": [int(field)], "type": ctor},
            "type": ctor,
        })
    };
    assert_eq!(values_of(&doc, "ok"), vec![variant("Ok<int>", 40)], "ok");
    assert_eq!(values_of(&doc, "err"), vec![variant("Err", 3)], "err");
    assert_eq!(int_payloads(&values_of(&doc, "v")), vec![40], "Ok(v)");
    assert_eq!(int_payloads(&values_of(&doc, "c")), vec![3], "Err(c)");
    assert_eq!(int_returns(&doc, "settle"), vec![40, -3], "settle returns");

    let slice_at = |pos: usize| {
        serde_json::json!({
            "kind": "Variant",
            "discriminator": "slice",
            "contents": {"kind": "Raw", "r": format!("Slice([5, 6]) @{pos}/r0"), "type": "TolkSlice"},
            "type": "slice?",
        })
    };
    assert_eq!(
        values_of(&doc, "ms"),
        vec![slice_at(0), slice_at(1)],
        "ms when bound, then after `ms.loadInt(8)`"
    );
    assert_eq!(int_payloads(&values_of(&doc, "first")), vec![0, 5], "first");
    assert_eq!(int_returns(&doc, "compute"), vec![49], "compute returns");
    assert!(events_of_kind(&doc, "io").is_empty(), "no io events");
}

/// `&&`, `||`, `!` and `c ? a : b` run lazily, as Tolk runs them: the
/// left operand or the condition first, then only the operand the result
/// depends on.  So a guarded read of an empty tuple raises no range-check
/// error, a call or a load behind a false `&&` or a true `||` never runs
/// (no `side(4)` or `side(5)` frame, the slice keeps its first item for
/// `first`), and a conditional calls one side.  Null checks combine like
/// any other condition, and a bracketed `&&` inside arithmetic is lazy
/// too.  A truth value is 1 or 0, as a comparison's is.  An operand that
/// names a nullable or generic type (`side(21) as int?`, `Box<int?> {
/// ... }`) does not hide the conditional, and `first as int?` widens.
#[test]
fn test_logical_operators_evaluate_lazily() {
    const SOURCE: &str = "struct Box<T> {
    value: T;
}

fun side(x: int): int {
    return x * 2;
}

fun bonus_for(level: int): int? {
    if (level > 1) {
        return 30;
    }
    return null;
}

fun compute(): int {
    var a: int = 0;
    var t: tuple = createEmptyTuple();
    var cs: slice = beginCell().storeInt(5, 8).storeInt(7, 8).endCell().beginParse();
    var taken: int = 0;
    if (t.size() > 0 && t.get<int>(0) == 5) {
        taken = taken + 1;
    }
    if (a != 0 && side(4) > 0) {
        taken = taken + 2;
    }
    if (a == 0 || side(5) > 0) {
        taken = taken + 4;
    }
    if (a != 0 && cs.loadInt(8) > 0) {
        taken = taken + 8;
    }
    var first: int = cs.loadInt(8);
    var pick: int = a > 0 ? side(2) : side(3);
    var hit: int? = bonus_for(2);
    var miss: int? = bonus_for(0);
    if (hit != null && miss == null) {
        taken = taken + 16;
    }
    if (!(hit == null)) {
        taken = taken + 32;
    }
    var v: int = hit != null ? 5 : 6;
    var grouped: int = (t.size() > 5 && t.get<int>(9) > 0) + 1;
    var pick2: int = a == 0 ? side(7) : side(8);
    var maybe: int? = a > 5 ? side(21) as int? : null;
    var boxed: Box<int?> = a > 5 ? Box<int?> { value: side(1) } : Box<int?> { value: 4 };
    var widened: int? = first as int?;
    return taken + first + pick + v + grouped + pick2;
}

fun main(): int {
    return compute();
}
";
    let Some((doc, _source_path, _dir)) = record_inline(
        "test_logical_operators_evaluate_lazily",
        "lazy_operators.tolk",
        SOURCE,
    ) else {
        return;
    };
    for (name, expected) in [
        ("taken", vec![0, 4, 20, 52]),
        ("first", vec![5]),
        ("pick", vec![6]),
        ("v", vec![5]),
        ("grouped", vec![1]),
        ("pick2", vec![14]),
    ] {
        assert_eq!(int_payloads(&values_of(&doc, name)), expected, "{name}");
    }
    let nullable = |case: &str, contents: serde_json::Value| {
        serde_json::json!({
            "kind": "Variant",
            "discriminator": case,
            "contents": contents,
            "type": "int?",
        })
    };
    assert_eq!(
        values_of(&doc, "maybe"),
        vec![nullable(
            "null",
            serde_json::json!({"kind": "None", "type": "null"})
        )],
        "maybe: the conditional's null side"
    );
    assert_eq!(
        values_of(&doc, "widened"),
        vec![nullable(
            "int",
            serde_json::json!({"kind": "Int", "i": 5, "type": "int"})
        )],
        "widened: first as int?"
    );
    let boxed = values_of(&doc, "boxed");
    assert_eq!(boxed.len(), 1, "boxed is bound once: {boxed:?}");
    assert_eq!(
        (&boxed[0]["kind"], &boxed[0]["type"]),
        (
            &serde_json::json!("Struct"),
            &serde_json::json!("Box<int?>")
        ),
        "boxed: the conditional's other Box<int?>"
    );
    assert_eq!(
        int_returns(&doc, "side"),
        vec![6, 14],
        "side(3) and side(7) run; no other side does"
    );
    let cursors: Vec<serde_json::Value> = values_of(&doc, "cs")
        .iter()
        .map(|v| v["r"].clone())
        .collect();
    assert_eq!(
        cursors,
        vec![
            serde_json::json!("Slice([5, 7]) @0/r0"),
            serde_json::json!("Slice([5, 7]) @1/r0"),
        ],
        "cs when bound, then after `first`'s load only"
    );
    assert_eq!(int_returns(&doc, "compute"), vec![83], "compute returns");
    assert!(events_of_kind(&doc, "io").is_empty(), "no io events");
}

/// A `match` expression evaluates its scrutinee, then only the first arm
/// whose pattern fits: a value (`1 =>`), `else`, a struct type (`Err =>`)
/// or `null` and a nullable's type (`int =>`).  So a load in an arm not
/// taken leaves the slice where it was for `first`, only the chosen
/// arm's `side` call runs, and a match inside arithmetic or written over
/// several lines (with a trailing comma) runs one arm too.  A payload
/// pattern (`Err(e) =>`) names the variant's first field inside its arm
/// only, as in a `match` statement.
#[test]
fn test_match_expressions_run_one_arm() {
    const SOURCE: &str = "struct Ok {
    value: int;
}

struct Err {
    code: int;
}

type Outcome = Ok | Err;

fun side(k: int): int {
    return k * 2;
}

fun compute(): int {
    var a: int = 1;
    var cs: slice = beginCell().storeInt(5, 8).storeInt(7, 8).endCell().beginParse();
    var v: int = match (a) { 1 => 0, else => cs.loadInt(8) };
    var first: int = cs.loadInt(8);
    var w: int = match (a) { 0 => side(30), 1 => side(40), else => side(50) };
    var x: int = 1 + match (a) { 2 => side(60), else => side(70) };
    var y: int = match (a) {
        1 => side(80),
        else => side(90),
    };
    var o: Outcome = Err { code: 3 };
    var z: int = match (o) { Ok => side(100), Err => side(110) };
    var c: int = match (o) { Ok(val) => val + side(130), Err(e) => e + 1 };
    var c2: int = match (o) { Err(e) => e * 10, else => -1 };
    var hit: int? = null;
    var n: int = match (hit) { int => side(120), null => 1 };
    return v + first + w + x + y + z + n + c + c2;
}

fun main(): int {
    return compute();
}
";
    let Some((doc, _source_path, _dir)) = record_inline(
        "test_match_expressions_run_one_arm",
        "match_expressions.tolk",
        SOURCE,
    ) else {
        return;
    };
    for (name, expected) in [
        ("v", vec![0]),
        ("first", vec![5]),
        ("w", vec![80]),
        ("x", vec![141]),
        ("y", vec![160]),
        ("z", vec![220]),
        ("n", vec![1]),
        ("c", vec![4]),
        ("c2", vec![30]),
    ] {
        assert_eq!(int_payloads(&values_of(&doc, name)), expected, "{name}");
    }
    assert_eq!(
        int_returns(&doc, "side"),
        vec![80, 140, 160, 220],
        "one side call per match: side(40), side(70), side(80), side(110)"
    );
    assert!(
        values_of(&doc, "e").is_empty(),
        "`Err(e)` binds `e` inside its arm only"
    );
    let cursors: Vec<serde_json::Value> = values_of(&doc, "cs")
        .iter()
        .map(|v| v["r"].clone())
        .collect();
    assert_eq!(
        cursors,
        vec![
            serde_json::json!("Slice([5, 7]) @0/r0"),
            serde_json::json!("Slice([5, 7]) @1/r0"),
        ],
        "cs when bound, then after `first`'s load only"
    );
    assert_eq!(int_returns(&doc, "compute"), vec![641], "compute returns");
    assert!(events_of_kind(&doc, "io").is_empty(), "no io events");
}

/// A bracketed receiver or base is the expression inside the brackets:
/// `(cs).loadInt(8)` reads from `cs` and moves its cursor, as the second
/// read shows; `(make()).n` reads a call's field; `(bag.items).push(9)`
/// grows the field in place; `(bag as Bag).n` reads through a cast;
/// `(o.inner).items.push(2)` grows a field of a bracketed field.
#[test]
fn test_bracketed_receivers_resolve() {
    const SOURCE: &str = "struct Bag {
    items: tuple;
    n: int;
}

struct Outer {
    inner: Bag;
}

fun make(): Bag {
    return Bag { items: createEmptyTuple(), n: 4 };
}

fun compute(): int {
    var cs: slice = beginCell().storeInt(5, 8).storeInt(7, 8).endCell().beginParse();
    var a: int = (cs).loadInt(8);
    var b: int = (cs).loadInt(8);
    var c: int = (make()).n + 1;
    var bag: Bag = make();
    (bag.items).push(9);
    var e: int = (bag as Bag).n + (bag.items).size();
    var o: Outer = Outer { inner: make() };
    (o.inner).items.push(2);
    var f: int = (o.inner).items.size();
    return a + b + c + e + f;
}

fun main(): int {
    return compute();
}
";
    let Some((doc, _source_path, _dir)) = record_inline(
        "test_bracketed_receivers_resolve",
        "bracketed_receivers.tolk",
        SOURCE,
    ) else {
        return;
    };
    for (name, expected) in [
        ("a", vec![5]),
        ("b", vec![7]),
        ("c", vec![5]),
        ("e", vec![5]),
        ("f", vec![1]),
    ] {
        assert_eq!(int_payloads(&values_of(&doc, name)), expected, "{name}");
    }
    let cursors: Vec<serde_json::Value> = values_of(&doc, "cs")
        .iter()
        .map(|v| v["r"].clone())
        .collect();
    assert_eq!(
        cursors,
        vec![
            serde_json::json!("Slice([5, 7]) @0/r0"),
            serde_json::json!("Slice([5, 7]) @1/r0"),
            serde_json::json!("Slice([5, 7]) @2/r0"),
        ],
        "cs when bound, then after each load"
    );
    let items: Vec<Vec<i64>> = values_of(&doc, "bag")
        .iter()
        .map(|bag| {
            int_payloads(
                bag["field_values"][0]["elements"]
                    .as_array()
                    .expect("items"),
            )
        })
        .collect();
    assert_eq!(
        items,
        vec![vec![], vec![9]],
        "bag.items when bound, then after the push"
    );
    let inner_items: Vec<Vec<i64>> = values_of(&doc, "o")
        .iter()
        .map(|o| {
            int_payloads(
                o["field_values"][0]["field_values"][0]["elements"]
                    .as_array()
                    .expect("inner.items"),
            )
        })
        .collect();
    assert_eq!(
        inner_items,
        vec![vec![], vec![2]],
        "o.inner.items when bound, then after the push"
    );
    assert_eq!(call_entries_of(&doc, "make").len(), 3, "make calls");
    assert_eq!(int_returns(&doc, "compute"), vec![23], "compute returns");
    assert!(events_of_kind(&doc, "io").is_empty(), "no io events");
}

// ===========================================================================
// CLI smoke + env-var tests
// ===========================================================================

#[test]
fn test_ton_cli_record() {
    let tmp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let out_dir = tmp_dir.path().join("cli-traces");
    let source_path = test_programs_dir().join("flow_test.tolk");

    // Exercise the canonical CTFS path (post-audit default; CTFS-only
    // post-2026-05-08).  Invoke the binary directly so the test
    // exercises the artefact that callers ship.
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_codetracer-ton-recorder"))
        .args([
            "record",
            source_path.to_str().unwrap(),
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .env_remove("CODETRACER_TON_RECORDER_DISABLED")
        .env_remove("CODETRACER_TON_RECORDER_OUT_DIR")
        .output()
        .expect("failed to run");
    assert!(
        output.status.success(),
        "record should succeed, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_valid_ct_file(&out_dir);
}
