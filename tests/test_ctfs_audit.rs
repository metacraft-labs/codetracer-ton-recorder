//! Section 5.6 CTFS audit tests for the codetracer-ton-recorder.
//!
//! Each test pins a behaviour that the 2026-05-02 audit
//! (AUDIT-CTFS-2026-05.md, isonim-migration.txt §1.57) closed.
//! Pre-fix versions of these tests would have failed; post-fix they
//! stay green.
//!
//! History note: pre-2026-05-08 this file also contained two tests
//! (`ctfs_format_advertised_in_record_help` and
//! `ctfs_format_advertised_in_replay_and_sandbox_help`) that asserted
//! `<sub> --help` listed `ctfs` as a `--format` value with `[default:
//! ctfs]`.  The 2026-05-08 convention-compliance pass removed the
//! `--format` flag entirely (recorder is CTFS-only); the replacement
//! assertions live in `tests/test_cli.rs`
//! (`test_no_format_flag_in_help`, `test_help_mentions_ct_print`,
//! `test_format_flag_rejected_by_clap`).  See `AUDIT-CTFS-2026-05.md`
//! ("Convention compliance follow-up — 2026-05-08") for the full
//! record.

use std::path::{Path, PathBuf};

use codetracer_trace_writer_nim::NimTraceReaderHandle;

/// Canonical CodeTracer multi-stream (CTFS) container magic bytes.
///
/// Mirrors `CTFS_MAGIC` defined in the trace-format Nim writer.  The
/// db-backend's `CTFSTraceReader` rejects any file that does not
/// start with these five bytes.
const CTFS_MAGIC: [u8; 5] = [0xC0, 0xDE, 0x72, 0xAC, 0xE2];

/// Path to the bundled Tolk fixture used across audit tests.
fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-programs/tolk/flow_test.tolk")
}

/// Record `flow_test.tolk` with the arguments its header states.
fn record_flow_test(out_dir: &Path) {
    let options = codetracer_ton_recorder::recorder::RecordOptions {
        args: vec![10.into(), 32.into()],
        ..Default::default()
    };
    let outcome =
        codetracer_ton_recorder::recorder::record_with(&fixture_path(), out_dir, &options)
            .expect("record should succeed");
    assert_eq!(outcome.exit_code, 0, "flow_test runs to completion");
}

/// Locate the single `.ct` file produced by a recorder run.
fn locate_ct_file(out_dir: &std::path::Path) -> PathBuf {
    let mut ct_files: Vec<_> = std::fs::read_dir(out_dir)
        .expect("failed to read output directory")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "ct"))
        .collect();
    ct_files.sort();
    assert_eq!(
        ct_files.len(),
        1,
        "expected exactly one .ct file in {out_dir:?}, got {ct_files:?}",
    );
    ct_files.remove(0)
}

fn read_events(out_dir: &std::path::Path) -> Vec<serde_json::Value> {
    let ct_path = locate_ct_file(out_dir);
    let reader = NimTraceReaderHandle::open(&ct_path.to_string_lossy()).unwrap_or_else(|e| {
        panic!(
            "failed to open Nim CTFS reader for {}: {e}",
            ct_path.display()
        )
    });
    (0..reader.event_count())
        .map(|index| {
            let json = reader.event_json(index).expect("read event JSON");
            serde_json::from_str(&json)
                .unwrap_or_else(|e| panic!("invalid event JSON: {e}: {json}"))
        })
        .collect()
}

fn string_from_json_byte_array(value: &serde_json::Value) -> String {
    let bytes: Vec<u8> = value
        .as_array()
        .unwrap_or_else(|| panic!("expected byte array JSON, got {value:#}"))
        .iter()
        .map(|byte| {
            byte.as_u64()
                .unwrap_or_else(|| panic!("expected byte value, got {byte:#}")) as u8
        })
        .collect();
    String::from_utf8(bytes).unwrap_or_else(|e| panic!("expected UTF-8 event payload: {e}"))
}

/// Audit (a) + (g): the canonical CTFS dispatch produces a valid
/// multi-stream container.
///
/// Pre-fix the CLI's `--format` flag had no `ctfs` value, so the
/// canonical container was unreachable from the CLI.  Post-fix the
/// recorder is CTFS-only; the produced file starts with the CTFS magic
/// bytes and is materially populated.
#[test]
fn ctfs_writer_produces_ct_container() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let out_dir = tmp.path().join("traces");
    std::fs::create_dir_all(&out_dir).unwrap();

    record_flow_test(&out_dir);

    let ct_path = locate_ct_file(&out_dir);
    let bytes = std::fs::read(&ct_path).expect("read .ct");
    assert!(
        bytes.len() >= 64,
        ".ct file should be materially populated; got {} bytes",
        bytes.len()
    );
    assert_eq!(
        &bytes[..5],
        &CTFS_MAGIC,
        "CTFS magic bytes mismatch at {ct_path:?}",
    );
}

/// Audit (c): registering calls with their arguments does not regress the
/// size or magic of the canonical CTFS container. The fixture is recorded
/// with arguments (`main(10, 32)` calling `compute(10, 32)`), so both calls
/// carry argument values; the values themselves are pinned through
/// `ct-print --full` in `tests/test_cli.rs` and `tests/test_tracer.rs`.
#[test]
fn call_arg_staging_does_not_empty_trace() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let out_dir = tmp.path().join("traces");
    std::fs::create_dir_all(&out_dir).unwrap();

    record_flow_test(&out_dir);

    let ct_path = locate_ct_file(&out_dir);
    let bytes = std::fs::read(&ct_path).expect("read .ct");
    assert_eq!(&bytes[..5], &CTFS_MAGIC);
    assert!(
        bytes.len() >= 64,
        ".ct file should remain materially populated with call arguments; got {} bytes",
        bytes.len()
    );
}

/// Audit (d): sandbox action-list out-message trailers should surface as
/// canonical EvmEvent special events in the CTFS event stream.
#[test]
fn ctfs_reader_sees_sandbox_out_message_event() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let log_path = tmp.path().join("vm_logs_full.txt");
    std::fs::write(
        &log_path,
        "\
execute PUSHINT 1
gas: 26 -> 18
stack: [1]
exit code: 0
action: SENDRAWMSG mode=3 dst=EQDabc value=100 body=0xdeadbeef
",
    )
    .expect("write sandbox log");

    let source_path = tmp.path().join("contract.tolk");
    std::fs::write(&source_path, "fun main(): int {\n    return 1;\n}\n").expect("write source");

    let out_dir = tmp.path().join("traces");
    codetracer_ton_recorder::sandbox::trace_sandbox(&log_path, &source_path, &out_dir)
        .expect("trace sandbox log");

    let events = read_events(&out_dir);
    let event = events
        .iter()
        .find(|event| event["kind"].as_str() == Some("EvmEvent"))
        .unwrap_or_else(|| panic!("missing CTFS EvmEvent entry: {events:#?}"));
    let content = string_from_json_byte_array(&event["data"]);
    assert!(
        content.contains("SENDRAWMSG")
            && content.contains("EQDabc")
            && content.contains("0xdeadbeef"),
        "unexpected sandbox out-message content: {content}"
    );
}
