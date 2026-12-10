//! The recorder's trace comes from executing the compiled program.
//!
//! These tests record Tolk programs through the recorder's entry point and
//! assert on the decoded trace (`ct-print --full`), on the instrumented
//! execution and on the differential oracle:
//!
//! * `test_steps_come_from_execution_not_from_a_source_walk` — the step stream
//!   follows the branch a run-time argument selects, a program the Tolk
//!   compiler rejects yields no trace, and with the capture path switched off
//!   the same run yields no steps at all.
//! * `test_the_oracle_runs_and_can_disagree` — the observed execution agrees
//!   step by step with the TON node's own emulator over the fixture corpus,
//!   over every fixture and each invocation its header states, and a single
//!   injected step defect is reported at exactly that step.
//! * `test_a_cell_that_cannot_be_typed_is_shown_untyped` — a `cell` whose
//!   contents have no source type is shown raw, a `Cell<Point>` is shown as a
//!   `Point`.
//!
//! No mocks. The Tolk compiler, tycho-vm, the node emulator and `ct-print` all
//! run for real; a missing one fails the test (the recorder errors, and
//! `ct-print` follows `CODETRACER_TON_RECORDER_REQUIRE_CT_PRINT`).

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use codetracer_ton_recorder::execution::{execute, CollectSteps};
use codetracer_ton_recorder::oracle;
use codetracer_ton_recorder::recorder::{exec_params, record_with, RecordOptions};
use common::{
    ct_print_absent, ct_print_path, ct_print_required, fixtures_dir, options_from_flags,
    recorded_invocations,
};
use num_bigint::BigInt;

fn fixture(name: &str) -> PathBuf {
    fixtures_dir().join(name)
}

/// Record `program` with `options` and decode the trace with
/// `ct-print --full`. `None` only when ct-print is absent and not required
/// (the helper has printed a `SKIP:` line).
fn record_and_print(
    test: &str,
    program: &Path,
    options: &RecordOptions,
) -> Option<(
    serde_json::Value,
    codetracer_ton_recorder::recorder::RecordOutcome,
)> {
    let ct_print = ct_print_path();
    if ct_print_absent(test, &ct_print, ct_print_required()) {
        return None;
    }
    let tmp = tempfile::tempdir().unwrap();
    let outcome = record_with(program, tmp.path(), options).expect("record should succeed");
    let ct = std::fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.extension().is_some_and(|x| x == "ct"))
        .expect("a .ct container");
    let out = Command::new(&ct_print)
        .args(["--full", "--strip-paths"])
        .arg(&ct)
        .output()
        .expect("run ct-print");
    assert!(
        out.status.success(),
        "ct-print failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some((serde_json::from_slice(&out.stdout).unwrap(), outcome))
}

fn events(doc: &serde_json::Value) -> &Vec<serde_json::Value> {
    doc["events"].as_array().expect("events")
}

/// The program's own steps (those inside a Tolk function, not the writer's
/// `<toplevel>` root), as (function, line).
fn program_steps(doc: &serde_json::Value) -> Vec<(String, i64)> {
    events(doc)
        .iter()
        .filter(|e| e["kind"] == "step" && e["function"] != "<toplevel>")
        .map(|e| {
            (
                e["function"].as_str().unwrap().to_string(),
                e["line"].as_i64().unwrap(),
            )
        })
        .collect()
}

/// The last value a variable was shown with.
fn last_value<'a>(doc: &'a serde_json::Value, var: &str) -> Option<&'a serde_json::Value> {
    events(doc)
        .iter()
        .filter(|e| e["kind"] == "step")
        .flat_map(|e| e["vars"].as_array().into_iter().flatten())
        .filter(|v| v["varname"] == var)
        .map(|v| &v["value"])
        .next_back()
}

fn int_of(v: &serde_json::Value) -> i64 {
    assert_eq!(v["kind"], "Int", "expected an Int, got {v}");
    v["i"].as_i64().unwrap()
}

fn args(values: &[i64]) -> RecordOptions {
    RecordOptions {
        args: values.iter().map(|&v| BigInt::from(v)).collect(),
        ..RecordOptions::default()
    }
}

#[test]
fn test_steps_come_from_execution_not_from_a_source_walk() {
    let test = "test_steps_come_from_execution_not_from_a_source_walk";
    let program = fixture("branch_on_argument_test.tolk");

    // x = 20: bump gives 46, the branch is taken, y = 45.
    let Some((taken, outcome)) = record_and_print(test, &program, &args(&[20])) else {
        return;
    };
    assert_eq!(outcome.exit_code, 0);
    let main = |l| ("main".to_string(), l);
    let bump = |l| ("bump".to_string(), l);
    assert_eq!(
        program_steps(&taken),
        vec![
            main(11),
            main(12),
            bump(6),
            bump(7),
            bump(7),
            bump(8),
            main(12),
            main(13),
            main(13),
            main(13),
            main(14),
            main(14),
            main(16),
        ],
        "the run with x = 20 takes the branch at line 13"
    );
    assert_eq!(int_of(last_value(&taken, "y").unwrap()), 45);
    let exits: Vec<_> = events(&taken)
        .iter()
        .filter(|e| e["kind"] == "call_exit" && e["function"] != "<toplevel>")
        .map(|e| {
            (
                e["function"].as_str().unwrap().to_string(),
                int_of(&e["return_value"]),
            )
        })
        .collect();
    assert_eq!(exits, vec![("bump".into(), 46), ("main".into(), 45)]);

    // x = 1: bump gives 8, the branch is not taken, y = 8. The source is
    // the same; only the execution differs.
    let (skipped, outcome) = record_and_print(test, &program, &args(&[1])).unwrap();
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(
        program_steps(&skipped),
        vec![
            main(11),
            main(12),
            bump(6),
            bump(7),
            bump(7),
            bump(8),
            main(12),
            main(13),
            main(13),
            main(13),
            main(16),
        ],
        "the run with x = 1 skips line 14"
    );
    assert_eq!(int_of(last_value(&skipped, "y").unwrap()), 8);

    // Control: the same run with the capture path switched off. The VM still
    // executes (it takes steps and returns the same exit code) but nothing
    // observes it, and the trace has no program steps and no program calls.
    let off = RecordOptions {
        capture: false,
        ..args(&[20])
    };
    let (dark, outcome) = record_and_print(test, &program, &off).unwrap();
    assert_eq!(outcome.exit_code, 0);
    assert!(outcome.vm_steps > 0, "the VM ran: {outcome:?}");
    assert_eq!(program_steps(&dark), vec![]);
    assert!(
        events(&dark)
            .iter()
            .all(|e| e["kind"] != "call_entry" || e["function"] == "<toplevel>"),
        "no program calls without capture"
    );

    // A file the Tolk compiler rejects has nothing to execute, so there is
    // no trace of it, whatever its text looks like.
    let tmp = tempfile::tempdir().unwrap();
    let err = record_with(
        &fixture("rejected_by_compiler_test.tolk"),
        tmp.path(),
        &RecordOptions::default(),
    )
    .expect_err("a program the compiler rejects must not be traced");
    assert!(
        format!("{err:#}").contains("undefined symbol `undefined_function`"),
        "the error names the compiler's reason: {err:#}"
    );
    assert!(
        std::fs::read_dir(tmp.path()).unwrap().next().is_none(),
        "no output for a rejected program"
    );
}

/// The corpus the oracle checks: every fixture, with each invocation its
/// header says it is recorded with. Only the two files that cannot run are
/// left out, and the test fails if any other fixture states no invocation.
fn oracle_corpus() -> Vec<(PathBuf, RecordOptions, String)> {
    let not_runnable = ["imports_helpers.tolk", "rejected_by_compiler_test.tolk"];
    let mut files: Vec<PathBuf> = std::fs::read_dir(fixtures_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "tolk"))
        .collect();
    files.sort();
    let mut corpus = Vec::new();
    for file in files {
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        let invocations = recorded_invocations(&file);
        if not_runnable.contains(&name.as_str()) {
            assert!(invocations.is_empty(), "{name} is not runnable");
            continue;
        }
        assert!(
            !invocations.is_empty(),
            "{name} states no `// Recorded with:` invocation"
        );
        for flags in invocations {
            let label = format!("{name} {}", flags.join(" "));
            corpus.push((file.clone(), options_from_flags(&flags), label));
        }
    }
    assert!(
        corpus.len() >= 25,
        "the corpus covers the fixtures: {}",
        corpus.len()
    );
    corpus
}

#[test]
fn test_the_oracle_runs_and_can_disagree() {
    let mut tuple_arms = 0;
    let mut compact_arms = 0;
    let mut exception_arms = 0;
    for (program, options, label) in oracle_corpus() {
        let compiled = codetracer_ton_recorder::compile::compile(&program).unwrap();
        let params = exec_params(&compiled, &options).unwrap();
        let mut observed = CollectSteps::default();
        let run = execute(&params, &mut observed).unwrap();
        let node = oracle::run_on_node(&params).unwrap();

        let clean = oracle::compare(&observed.steps, &run, &node);
        assert!(
            clean.agrees(),
            "{label}: tycho-vm and the node disagree: {clean}"
        );
        eprintln!("{label}: {clean}");
        assert_eq!(clean.steps_compared, node.steps.len());
        assert!(
            node.steps
                .iter()
                .all(|s| s.gas_after.is_some() != s.raised.is_some()),
            "every node step reports either its gas or the exception it raised"
        );
        assert!(clean.steps_compared >= 3, "{label}: {clean}");
        // A step whose full log line was cut is compared at the node's
        // compact log level instead, so no stack is left half compared.
        assert_eq!(clean.partial_stacks, 0, "{label}: {clean}");
        let compact_steps = node.steps.iter().filter(|s| s.compact).count();
        assert_eq!(clean.compact_stacks, compact_steps, "{label}: {clean}");
        compact_arms += compact_steps.min(1);

        // Where the node's line was cut: if it were left cut, the step is
        // reported as only partially compared, apart from full agreement.
        if let Some(c) = node.steps.iter().position(|s| s.compact) {
            let mut cut = node.clone();
            cut.steps[c].compact = false;
            cut.steps[c].stack_truncated = true;
            cut.steps[c].stack = observed.steps[c]
                .stack
                .iter()
                .take(1)
                .map(oracle::normalize_ours)
                .collect();
            let report = oracle::compare(&observed.steps, &run, &cut);
            assert!(report.agrees(), "{label}: {report}");
            assert_eq!(report.partial_stacks, 1, "{label}: {report}");
            assert!(
                report.to_string().contains("1 only partially"),
                "{label}: {report}"
            );

            // And a defect in a step compared at the compact level is caught.
            let mut defective = observed.steps.clone();
            defective[c]
                .stack
                .insert(0, tycho_vm::SafeRc::new_dyn_value(BigInt::from(424242)));
            let report = oracle::compare(&defective, &run, &node);
            let d = report
                .first_disagreement
                .as_ref()
                .unwrap_or_else(|| panic!("{label}: a compact-level defect went unnoticed"));
            assert_eq!((d.step, d.field), (c, "stack"), "{label}: {report}");
        }

        // The injected case, run alongside: one step's stack changed, at
        // the bottom (a node log line cut short still shows the bottom).
        // The step is one whose position both VMs give as a bit offset (the
        // node logs none for an implicit RET, and the jump target for an
        // implicit JMPREF).
        let k = (observed.steps.len() / 2..observed.steps.len())
            .find(|&i| {
                observed.steps[i].instruction != "implicit JMPREF" && node.steps[i].pos.is_some()
            })
            .expect("a step with a bit offset");
        let mut defective = observed.steps.clone();
        defective[k]
            .stack
            .insert(0, tycho_vm::SafeRc::new_dyn_value(BigInt::from(424242)));
        let report = oracle::compare(&defective, &run, &node);
        let d = report
            .first_disagreement
            .as_ref()
            .unwrap_or_else(|| panic!("{label}: the injected defect went unnoticed"));
        assert_eq!(d.step, k, "{label}: {report}");
        assert_eq!(d.field, "stack", "{label}: {report}");
        eprintln!("{label}: injected: {report}");

        // A changed code position is caught too.
        let mut moved = observed.steps.clone();
        moved[k].pos.bits += 8;
        let report = oracle::compare(&moved, &run, &node);
        let d = report
            .first_disagreement
            .as_ref()
            .expect("moved step noticed");
        assert_eq!((d.step, d.field), (k, "position"), "{label}: {report}");

        // The node logging no position for step k, which is no implicit RET.
        let mut unplaced = node.clone();
        unplaced.steps[k].pos = None;
        let report = oracle::compare(&observed.steps, &run, &unplaced);
        let d = report
            .first_disagreement
            .as_ref()
            .expect("a missing position noticed");
        assert_eq!((d.step, d.field), (k, "position"), "{label}: {report}");

        // The gas left after step k is off by one: the gas remaining before
        // the next step, or, after the last, the run's gas used.
        let mut costly = observed.steps.clone();
        let mut costly_run = run.clone();
        match costly.get_mut(k + 1) {
            Some(next) => next.gas_remaining -= 1,
            None => costly_run.gas_used += 1,
        }
        let report = oracle::compare(&costly, &costly_run, &node);
        let d = report.first_disagreement.as_ref().expect("gas noticed");
        assert_eq!((d.step, d.field), (k, "gas"), "{label}: {report}");

        // One step too many, at the end (where the node stopped).
        let mut longer = observed.steps.clone();
        let mut extra = longer.last().unwrap().clone();
        extra.gas_remaining = observed.steps[0].gas_remaining - run.gas_used as i64;
        longer.push(extra);
        let report = oracle::compare(&longer, &run, &node);
        let d = report
            .first_disagreement
            .as_ref()
            .expect("extra step noticed");
        assert_eq!(d.field, "steps", "{label}: {report}");

        // A different exit code.
        let mut failed = run.clone();
        failed.exit_code += 1;
        let report = oracle::compare(&observed.steps, &failed, &node);
        let d = report
            .first_disagreement
            .as_ref()
            .expect("exit code noticed");
        assert_eq!(d.field, "exit_code", "{label}: {report}");

        // An item inside a tuple changed, where the node prints the tuple's
        // items (it prints a Lisp-style list without them).
        let tuple_at = observed.steps.iter().enumerate().find_map(|(i, step)| {
            let slot = step.stack.iter().position(|v| {
                v.as_tuple()
                    .is_some_and(|t| t.first().is_some_and(|x| x.as_int().is_some()))
            })?;
            let printed = node.steps[i].stack.get(slot)?;
            printed.starts_with('[').then_some((i, slot))
        });
        if let Some((i, slot)) = tuple_at {
            let mut altered = observed.steps.clone();
            let mut items: Vec<_> = altered[i].stack[slot].as_tuple().unwrap().to_vec();
            items[0] = tycho_vm::SafeRc::new_dyn_value(BigInt::from(424242));
            altered[i].stack[slot] = tycho_vm::SafeRc::new_dyn_value(items);
            let report = oracle::compare(&altered, &run, &node);
            let d = report
                .first_disagreement
                .as_ref()
                .unwrap_or_else(|| panic!("{label}: a changed tuple item went unnoticed"));
            assert_eq!((d.step, d.field), (i, "stack"), "{label}: {report}");
            tuple_arms += 1;
        }

        // Each exception the VM raised by itself, recorded with another code.
        for j in (0..run.exceptions.len())
            .filter(|&j| node.steps[run.exceptions[j].step].raised.is_some())
        {
            let mut misread = run.clone();
            misread.exceptions[j].code += 1;
            let report = oracle::compare(&observed.steps, &misread, &node);
            let d = report
                .first_disagreement
                .as_ref()
                .unwrap_or_else(|| panic!("{label}: a changed exception code went unnoticed"));
            assert_eq!(
                (d.step, d.field),
                (run.exceptions[j].step, "exception"),
                "{label}: {report}"
            );
            exception_arms += 1;
        }
    }
    eprintln!(
        "tuple arms: {tuple_arms}, exception arms: {exception_arms}, \
         runs with compact steps: {compact_arms}"
    );
    assert!(
        compact_arms >= 2,
        "the corpus has runs whose node log lines are cut"
    );
    assert!(
        exception_arms >= 2,
        "the corpus has runs in which the VM raises an exception itself"
    );
    assert!(
        tuple_arms >= 1,
        "the corpus puts a tuple of ints on the stack"
    );
}

#[test]
fn test_a_cell_that_cannot_be_typed_is_shown_untyped() {
    let test = "test_a_cell_that_cannot_be_typed_is_shown_untyped";
    let Some((doc, _)) =
        record_and_print(test, &fixture("typed_untyped_cells_test.tolk"), &args(&[5]))
    else {
        return;
    };

    // A `Cell<Point>`: the compiler says what it holds, so it is shown as
    // the Point it decodes to.
    let typed = last_value(&doc, "typed").expect("`typed` is shown");
    assert_eq!(typed["kind"], "Struct", "typed cell: {typed}");
    let fields: Vec<i64> = typed["field_values"]
        .as_array()
        .expect("field values")
        .iter()
        .map(int_of)
        .collect();
    assert_eq!(fields, vec![5, 7], "Point {{ x: 5, y: 7 }}: {typed}");

    // A plain `cell`: nothing says what it holds, so it is shown raw — its
    // bits and references — and not as a guessed type.
    let untyped = last_value(&doc, "untyped").expect("`untyped` is shown");
    assert_eq!(untyped["kind"], "Raw", "untyped cell: {untyped}");
    // storeUint(5, 16): 16 bits, 0x0005, no references.
    assert_eq!(untyped["r"], "x{0005} refs=0", "untyped cell: {untyped}");
}

/// Each exception the run raised is recorded with its own code: a caught
/// one with the code the handler receives, an uncaught one with the code
/// the run ends with, whether a `throw` raised it or the VM itself did.
#[test]
fn test_raised_exceptions_carry_their_codes() {
    for (file, values, caught, uncaught) in [
        ("error_paths_test.tolk", &[7, 7][..], 7, 13),
        ("implicit_exceptions_test.tolk", &[0, 3][..], 4, 5),
        // A double exception: 4 is raised and could not be handled, since
        // handling it raised 2, which ends the run (as on the node).
        ("double_exception_test.tolk", &[0][..], 4, 2),
    ] {
        let compiled = codetracer_ton_recorder::compile::compile(&fixture(file)).unwrap();
        let params = exec_params(&compiled, &args(values)).unwrap();
        let run = execute(&params, &mut CollectSteps::default()).unwrap();
        assert_eq!(run.exit_code, uncaught, "{file}");
        let ended: Vec<bool> = run.exceptions.iter().map(|e| e.ended_run).collect();
        assert_eq!(ended, vec![false, true], "{file}: {:?}", run.exceptions);
        let codes: Vec<i32> = run.exceptions.iter().map(|e| e.code).collect();
        assert_eq!(
            codes,
            vec![caught, uncaught],
            "{file}: {:?}",
            run.exceptions
        );
    }
}

/// Two functions that compile to identical code share one entry in the
/// compiler's mark table, so a trace could not tell which of them ran. The
/// program is refused, naming the function whose marks were lost, rather
/// than traced with one function's calls shown as the other's.
/// Control: the same program with the two bodies made different is traced,
/// with each call under its own name.
#[test]
fn test_functions_with_identical_code_are_refused_not_mislabelled() {
    let test = "test_functions_with_identical_code_are_refused_not_mislabelled";
    let program = |second_body: &str| {
        format!(
            "@noinline\nfun inc1(x: int): int {{\n    return x + 1;\n}}\n\n\
             @noinline\nfun inc2(y: int): int {{\n    return {second_body};\n}}\n\n\
             fun main(n: int): int {{\n    var a = inc1(n);\n    return inc2(a);\n}}\n"
        )
    };
    let dir = tempfile::tempdir().unwrap();
    let twins = dir.path().join("twins.tolk");
    std::fs::write(&twins, program("y + 1")).unwrap();
    let out = tempfile::tempdir().unwrap();
    let err = record_with(&twins, out.path(), &args(&[5]))
        .expect_err("identical functions must not be traced");
    assert!(
        format!("{err:#}").contains("place no code for `inc1`"),
        "the error names the function: {err:#}"
    );
    assert!(std::fs::read_dir(out.path()).unwrap().next().is_none());

    let distinct = dir.path().join("distinct.tolk");
    std::fs::write(&distinct, program("y + 2")).unwrap();
    let Some((doc, outcome)) = record_and_print(test, &distinct, &args(&[5])) else {
        return;
    };
    assert_eq!(outcome.exit_code, 0);
    let calls: Vec<(String, i64)> = events(&doc)
        .iter()
        .filter(|e| e["kind"] == "call_exit" && e["function"] != "<toplevel>")
        .map(|e| {
            (
                e["function"].as_str().unwrap().to_string(),
                int_of(&e["return_value"]),
            )
        })
        .collect();
    assert_eq!(
        calls,
        vec![("inc1".into(), 6), ("inc2".into(), 8), ("main".into(), 8)]
    );
}

/// Each instantiation of a generic struct is decoded with its own field
/// types: `Pair<int, bool>` and `Pair<bool, int>` in one program, the
/// second built from the first by a function.
#[test]
fn test_each_instantiation_of_a_generic_struct_has_its_own_field_types() {
    let test = "test_each_instantiation_of_a_generic_struct_has_its_own_field_types";
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("pairs.tolk");
    std::fs::write(
        &program,
        "struct Pair<A, B> {\n    first: A\n    second: B\n}\n\n\
         @noinline\nfun swap(p: Pair<int, bool>): Pair<bool, int> {\n    \
         return { first: p.second, second: p.first };\n}\n\n\
         fun main(n: int): int {\n    var p: Pair<int, bool> = { first: n, second: n > 3 };\n    \
         var q = swap(p);\n    var total = q.second;\n    if (q.first) {\n        \
         total += 100;\n    }\n    return total;\n}\n",
    )
    .unwrap();
    let Some((doc, outcome)) = record_and_print(test, &program, &args(&[5])) else {
        return;
    };
    assert_eq!(outcome.exit_code, 0);
    let kinds = |v: &serde_json::Value| -> Vec<(String, String)> {
        assert_eq!(v["kind"], "Struct", "{v}");
        v["field_values"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                let shown = f.get("i").or_else(|| f.get("b")).unwrap().to_string();
                (f["kind"].as_str().unwrap().to_string(), shown)
            })
            .collect()
    };
    let field = |k: &str, v: &str| (k.to_string(), v.to_string());
    assert_eq!(
        kinds(last_value(&doc, "p").expect("p is shown")),
        vec![field("Int", "5"), field("Bool", "true")]
    );
    assert_eq!(
        kinds(last_value(&doc, "q").expect("q is shown")),
        vec![field("Bool", "true"), field("Int", "5")]
    );
}

/// A run that catches an exception and then cannot commit its storage (a
/// cell deeper than the 512 levels storage may have) ends with exit code 8.
/// The caught exception keeps its event; the end of the run is reported as
/// the failed commit, not as the exception.
#[test]
fn test_a_caught_exception_is_kept_when_the_commit_fails() {
    let test = "test_a_caught_exception_is_kept_when_the_commit_fails";
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("deep.tolk");
    std::fs::write(
        &program,
        "fun nest(depth: int): cell {\n    var c = beginCell().endCell();\n    \
         repeat (depth) {\n        c = beginCell().storeRef(c).endCell();\n    }\n    \
         return c;\n}\n\nfun main(depth: int): int {\n    var recovered = 0;\n    \
         try {\n        throw 42;\n    } catch (code) {\n        recovered = code;\n    }\n    \
         contract.setData(nest(depth));\n    return recovered;\n}\n",
    )
    .unwrap();
    // The node agrees, at its compact log level: at the full one, every
    // step prints the deep cell whole and the emulator runs out of memory.
    let compiled = codetracer_ton_recorder::compile::compile(&program).unwrap();
    let params = exec_params(&compiled, &args(&[600])).unwrap();
    let mut observed = CollectSteps::default();
    let run = execute(&params, &mut observed).unwrap();
    let node = oracle::run_on_node(&params).unwrap();
    assert_eq!(node.exit_code, 8);
    let report = oracle::compare(&observed.steps, &run, &node);
    assert!(report.agrees(), "{report}");
    assert_eq!(report.compact_stacks, node.steps.len(), "{report}");

    let Some((doc, outcome)) = record_and_print(test, &program, &args(&[600])) else {
        return;
    };
    assert_eq!(outcome.exit_code, 8);
    let io: Vec<(String, String)> = events(&doc)
        .iter()
        .filter(|e| e["kind"] == "io")
        .map(|e| {
            (
                e["io_kind"].as_str().unwrap().to_string(),
                e["text"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let at = |k: &str, t: &str| (k.to_string(), t.to_string());
    assert_eq!(
        io,
        vec![
            at("TraceLogEvent", "TVM exception 42 caught (step 15)"),
            at("Write", "setData x{} refs=1"),
            at(
                "Error",
                "the run's storage could not be committed: it ended with exit code 8"
            ),
        ]
    );
}

/// The node's compact log level, compared over a whole run that holds
/// cells, builders and slices: each is normalized the same way on both
/// sides, so the run agrees there too, and a defect is still caught.
#[test]
fn test_the_compact_log_level_agrees_and_can_disagree() {
    let compiled =
        codetracer_ton_recorder::compile::compile(&fixture("cell_ops_test.tolk")).unwrap();
    let params = exec_params(&compiled, &args(&[42, 99])).unwrap();
    let mut observed = CollectSteps::default();
    let run = execute(&params, &mut observed).unwrap();
    let node = oracle::run_on_node_compact(&params).unwrap();
    assert!(node.steps.iter().all(|s| s.compact));
    let printed: Vec<&String> = node.steps.iter().flat_map(|s| &s.stack).collect();
    for kind in ["CS~", "BC~", "C:"] {
        assert!(
            printed.iter().any(|t| t.starts_with(kind)),
            "the run puts a {kind} value on the stack"
        );
    }
    let report = oracle::compare(&observed.steps, &run, &node);
    assert!(report.agrees(), "{report}");
    assert_eq!(report.compact_stacks, node.steps.len(), "{report}");

    // A slice whose bit range differs is a different slice.
    let (i, slot) = observed
        .steps
        .iter()
        .enumerate()
        .find_map(|(i, s)| {
            s.stack
                .iter()
                .position(|v| v.as_cell_slice().is_some_and(|c| c.range().size_bits() > 0))
                .map(|slot| (i, slot))
        })
        .expect("a non-empty slice on the stack");
    let mut shifted = observed.steps.clone();
    let mut slice = shifted[i].stack[slot].as_cell_slice().unwrap().clone();
    let mut range = slice.range();
    range.skip_first(1, 0).unwrap();
    slice.set_range(range);
    shifted[i].stack[slot] = tycho_vm::SafeRc::new_dyn_value(slice);
    let report = oracle::compare(&shifted, &run, &node);
    let d = report
        .first_disagreement
        .as_ref()
        .expect("a shifted slice noticed");
    assert_eq!((d.step, d.field), (i, "stack"), "{report}");
}
