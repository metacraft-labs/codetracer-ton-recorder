//! Behaviour tests for the `@ton/sandbox` `vm_logs_full` ingestion
//! (`sandbox` module): the parser's accepted and rejected inputs, and the
//! CTFS trace that `trace_sandbox` writes for a parsed log.
//!
//! The trace assertions decode the `.ct` container with `ct-print --full`
//! (`Recorder-CLI-Conventions.md` §4), like `tests/test_tracer.rs`; they
//! print `SKIP:` when `ct-print` is missing, and fail instead when
//! `CODETRACER_TON_RECORDER_REQUIRE_CT_PRINT=1` (the `just test` recipe).

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use codetracer_ton_recorder::sandbox::{
    convert_vm_logs_to_trace, parse_vm_logs, trace_sandbox, TvmAction, VmLog,
};
use common::{ct_print_absent, ct_print_path, ct_print_required};

fn parse(log: &str) -> Vec<VmLog> {
    parse_vm_logs(log).unwrap_or_else(|e| panic!("log should parse: {e:#}\n{log}"))
}

fn parse_err(log: &str) -> String {
    match parse_vm_logs(log) {
        Ok(logs) => panic!("log should be rejected, parsed {logs:?}\n{log}"),
        Err(e) => format!("{e:#}"),
    }
}

/// One instruction entry followed by `trailer`.
fn with_trailer(trailer: &str) -> String {
    format!("execute PUSHINT 1\ngas: 26 -> 18\nstack: [1]\n{trailer}")
}

fn single_action(trailer: &str) -> TvmAction {
    let logs = parse(&with_trailer(trailer));
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].actions.len(), 1, "one action from {trailer:?}");
    logs[0].actions[0].clone()
}

// -- parse_vm_logs: entries -------------------------------------------------------

#[test]
fn instruction_text_is_trimmed() {
    let logs = parse("execute    ADD\ngas: 10 -> 2\nstack: [42]\n");
    assert_eq!(logs[0].instruction, "ADD");
}

#[test]
fn unrecognised_lines_are_skipped() {
    let log = "\
vm log for test
execute ADD
gas: 10 -> 2
stack: [42]

executed 1 instruction
";
    let logs = parse(log);
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].instruction, "ADD");
    assert_eq!(logs[0].stack, vec!["42"]);
}

#[test]
fn log_truncated_after_an_instruction_is_rejected() {
    let err = parse_err("execute ADD\n");
    assert!(err.contains("gas line"), "{err}");
    let err = parse_err("execute ADD\ngas: 10 -> 2\n");
    assert!(err.contains("stack line"), "{err}");
}

#[test]
fn non_zero_exit_code_is_attached_to_the_last_entry() {
    let logs = parse(&with_trailer("exit code: 33\n"));
    assert_eq!(logs[0].exit_code, Some(33));
    let logs = parse(&with_trailer("exit code: -14\n"));
    assert_eq!(logs[0].exit_code, Some(-14));
}

#[test]
fn malformed_exit_code_is_rejected() {
    let err = parse_err(&with_trailer("exit code: oops\n"));
    assert!(err.contains("exit code"), "{err}");
}

// -- parse_vm_logs: gas and stack lines --------------------------------------------

#[test]
fn malformed_gas_lines_are_rejected() {
    for gas in ["gas: 10 -> 5 -> 2", "gas: 10", "10 -> 2", "gas: ten -> 2"] {
        parse_err(&format!("execute ADD\n{gas}\nstack: [42]\n"));
    }
}

#[test]
fn malformed_stack_lines_are_rejected() {
    for stack in ["stack: [1 2", "stack: 1 2]", "stack: 1 2", "[1 2]"] {
        parse_err(&format!("execute ADD\ngas: 10 -> 2\n{stack}\n"));
    }
}

#[test]
fn stack_with_only_whitespace_inside_brackets_is_empty() {
    let logs = parse("execute NOP\ngas: 10 -> 9\nstack: [   ]\n");
    assert!(logs[0].stack.is_empty(), "{:?}", logs[0].stack);
}

// -- parse_vm_logs: action-list trailers ---------------------------------------------

#[test]
fn every_action_prefix_is_accepted() {
    for prefix in ["action:", "out action:", "out_action:", "tvm action:"] {
        let action = single_action(&format!("{prefix} SETCODE cells=1\n"));
        assert_eq!(
            action,
            TvmAction {
                metadata: "tvm_action",
                content: "SETCODE cells=1".to_string(),
            },
            "prefix {prefix:?}"
        );
    }
}

#[test]
fn every_out_message_action_name_is_routed_as_out_message() {
    for name in ["SENDRAWMSG", "SENDMSG", "SEND_MSG"] {
        let action = single_action(&format!("action: {name} mode=0\n"));
        assert_eq!(action.metadata, "tvm_out_message", "{name}");
    }
}

#[test]
fn out_message_action_name_ignores_case_and_punctuation() {
    for line in [
        "action: sendrawmsg mode=0",
        "out action: SendMsg mode=1",
        "action: SENDMSG: mode=0",
        "action: [SEND_MSG] mode=64",
    ] {
        let action = single_action(&format!("{line}\n"));
        assert_eq!(action.metadata, "tvm_out_message", "{line:?}");
    }
}

#[test]
fn action_with_an_empty_payload_is_ignored() {
    let logs = parse(&with_trailer("action:\nout action:   \n"));
    assert!(logs[0].actions.is_empty(), "{:?}", logs[0].actions);
    // Not an action at all, so it is no error before the first instruction.
    assert!(parse("action:\n").is_empty());
}

#[test]
fn action_before_any_instruction_is_rejected() {
    let err = parse_err("action: SETCODE cells=1\nexecute ADD\ngas: 10 -> 2\nstack: [42]\n");
    assert!(err.contains("before any instruction"), "{err}");
}

// -- convert_vm_logs_to_trace ------------------------------------------------------------

#[test]
fn conversion_carries_each_entrys_actions() {
    let logs = parse(&with_trailer("action: SETCODE cells=1\n"));
    let events = convert_vm_logs_to_trace(&logs, Path::new("c.tolk")).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].actions, logs[0].actions);
}

// -- trace_sandbox: the written CTFS trace ------------------------------------------------

/// Write `log`, run `trace_sandbox` on it into a not-yet-existing nested
/// directory, and decode the trace with `ct-print --full`.
fn trace_and_dump(test_name: &str, log: &str) -> Option<serde_json::Value> {
    let ct_print = ct_print_path();
    if ct_print_absent(test_name, &ct_print, ct_print_required()) {
        return None;
    }

    let tmp = tempfile::tempdir().expect("tempdir");
    let log_path = tmp.path().join("vm_logs_full.txt");
    std::fs::write(&log_path, log).expect("write log");
    let source_path = tmp.path().join("contract.tolk");
    std::fs::write(&source_path, "fun main(): int {\n    return 1;\n}\n").expect("write source");

    let out_dir = tmp.path().join("nested").join("traces");
    trace_sandbox(&log_path, &source_path, &out_dir).expect("trace_sandbox should succeed");

    let ct_files: Vec<PathBuf> = std::fs::read_dir(&out_dir)
        .expect("out dir exists")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|ext| ext == "ct"))
        .collect();
    assert_eq!(ct_files.len(), 1, "one .ct container in {out_dir:?}");

    let output = Command::new(&ct_print)
        .args(["--full", "--strip-paths"])
        .arg(&ct_files[0])
        .output()
        .expect("run ct-print --full");
    assert!(
        output.status.success(),
        "ct-print --full failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(serde_json::from_slice(&output.stdout).expect("ct-print --full emits JSON"))
}

fn events_of_kind<'a>(doc: &'a serde_json::Value, kind: &str) -> Vec<&'a serde_json::Value> {
    doc["events"]
        .as_array()
        .expect("events array")
        .iter()
        .filter(|e| e["kind"] == kind)
        .collect()
}

/// `(line, value of "tos" if recorded)` per step.
fn steps(doc: &serde_json::Value) -> Vec<(u64, Option<i64>)> {
    events_of_kind(doc, "step")
        .into_iter()
        .map(|step| {
            let line = step["line"].as_u64().expect("step line");
            let tos = step["vars"].as_array().and_then(|vars| {
                vars.iter()
                    .find(|v| v["varname"] == "tos")
                    .map(|v| v["value"]["i"].as_i64().expect("tos is an Int"))
            });
            (line, tos)
        })
        .collect()
}

/// `(io_kind, metadata, text)` per IO event.
fn io_events(doc: &serde_json::Value) -> Vec<(String, String, String)> {
    events_of_kind(doc, "io")
        .into_iter()
        .map(|e| {
            let s = |k: &str| e[k].as_str().unwrap_or_default().to_string();
            (s("io_kind"), s("metadata"), s("text"))
        })
        .collect()
}

const THREE_STEPS: &str = "\
execute PUSHINT 10
gas: 26 -> 18
stack: [10]
execute PUSHINT 32
gas: 18 -> 10
stack: [10 32]
execute NEWC
gas: 10 -> 2
stack: [10 32 C{B5EE9C72}]
";

#[test]
fn trace_has_one_step_per_instruction_with_the_top_of_stack() {
    let Some(doc) = trace_and_dump("trace_has_one_step_per_instruction", THREE_STEPS) else {
        return;
    };
    // The trace opens with its start step on line 1; then instruction N is
    // a step on line N, whose `tos` is the top (last) stack entry when it
    // is an integer, and absent otherwise.
    assert_eq!(
        steps(&doc),
        vec![(1, None), (1, Some(10)), (2, Some(32)), (3, None)]
    );

    let calls: Vec<_> = events_of_kind(&doc, "call_entry")
        .into_iter()
        .map(|e| e["function"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        calls.iter().any(|f| f == "<sandbox>"),
        "the steps run inside a `<sandbox>` call, got {calls:?}"
    );
}

#[test]
fn non_zero_exit_code_is_recorded_as_a_tvm_exception() {
    let log = format!("{THREE_STEPS}exit code: 13\n");
    let Some(doc) = trace_and_dump("non_zero_exit_code_is_recorded", &log) else {
        return;
    };
    let errors: Vec<_> = io_events(&doc)
        .into_iter()
        .filter(|(kind, _, _)| kind == "Error")
        .collect();
    assert_eq!(errors.len(), 1, "one Error event, got {errors:?}");
    let (_, metadata, text) = &errors[0];
    assert_eq!(metadata, "tvm_exception");
    assert!(
        text.contains("NEWC") && text.contains("13"),
        "message names the instruction and the exit code: {text}"
    );
}

#[test]
fn zero_exit_code_records_no_exception() {
    let log = format!("{THREE_STEPS}exit code: 0\n");
    let Some(doc) = trace_and_dump("zero_exit_code_records_no_exception", &log) else {
        return;
    };
    let errors: Vec<_> = io_events(&doc)
        .into_iter()
        .filter(|(kind, _, _)| kind == "Error")
        .collect();
    assert!(errors.is_empty(), "no Error event, got {errors:?}");
}

#[test]
fn actions_are_recorded_with_their_metadata() {
    let log = with_trailer("action: SENDRAWMSG mode=3 dst=EQDabc\naction: SETCODE cells=1\n");
    let Some(doc) = trace_and_dump("actions_are_recorded_with_their_metadata", &log) else {
        return;
    };
    let actions: Vec<_> = io_events(&doc)
        .into_iter()
        .filter(|(kind, _, _)| kind == "EvmEvent")
        .map(|(_, metadata, text)| (metadata, text))
        .collect();
    assert_eq!(
        actions,
        vec![
            (
                "tvm_out_message".to_string(),
                "SENDRAWMSG mode=3 dst=EQDabc".to_string()
            ),
            ("tvm_action".to_string(), "SETCODE cells=1".to_string()),
        ]
    );
}
