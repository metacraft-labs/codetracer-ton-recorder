//! Strict trace tests: every fixture, recorded with each invocation its
//! header states, decoded with `ct-print --full`.
//!
//! The pins below were not copied from the recorder. The calls, arguments,
//! return values, exit codes and the lines that must or must not be stepped
//! were derived by hand from each fixture's source, then compared with what
//! the recorder wrote; they agreed everywhere except where a pin says
//! otherwise. Raw cell renderings were recomputed from the bits each
//! fixture stores. `source_steps` is the exact count of source steps the
//! compiler's location marks yield along the execution — a regression pin
//! (its shape is checked by the must/never lines and the loop trails).
//!
//! Known limits, pinned as such rather than hidden:
//!
//! * An inlined call whose result goes straight into the caller's variable
//!   (`makePoint`, `Bag.create`) has its return value shown as
//!   `<no value>`: the compiler's marks do not place the returned slots on
//!   the stack at the return.
//! * A branch that compiles to no instruction of its own has no step:
//!   `match_test.tolk` line 26 (`Active => s.level`) is the empty arm the
//!   assembler elides, so it is absent from the must-step lines.
//! * Calls that a TVM exception unwound return `<no value>`.
//!
//! No mocks: the Tolk compiler, tycho-vm and `ct-print` all run for real.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use codetracer_ton_recorder::recorder::{record_with, RecordOutcome};
use common::{
    ct_print_absent, ct_print_path, ct_print_required, fixtures_dir, options_from_flags,
    recorded_invocations,
};

const CTFS_MAGIC: [u8; 5] = [0xC0, 0xDE, 0x72, 0xAC, 0xE2];

/// What one recording of one fixture must show.
struct Pin {
    file: &'static str,
    /// The invocation, exactly as the fixture's header states it.
    flags: &'static str,
    exit_code: i32,
    /// Source steps of the program (the `<toplevel>` step excluded).
    source_steps: usize,
    /// Every program call in entry order: `name(arg=value, ...) -> return`.
    calls: &'static [&'static str],
    /// Lines (of the fixture, or `other.tolk:line`) that must be stepped.
    must_step: &'static [&'static str],
    /// Lines holding statements the run does not execute.
    never_step: &'static [&'static str],
    /// Every io event, `Kind: text`, in order.
    io: &'static [&'static str],
}

const PINS: &[Pin] = &[
    Pin {
        file: "address_coins_test.tolk",
        flags: "--arg 51966 --arg 1500",
        exit_code: 0,
        source_steps: 40,
        calls: &[
            "main(hash=51966, nanotons=1500) -> 53511",
            "ownerBits(hash=51966) -> raw x{80000000000000000000000000000000000000000000000000000000000000195FD_} refs=0",
            // `withFee(…, 3)` is inlined with its constant folded in, so
            // `feePercent` has no stack slot.
            "withFee(amount=1500, feePercent=<no value>) -> 1545",
            "pack(owner=\"0:000000000000000000000000000000000000000000000000000000000000cafe\", amount=1545) -> raw x{80000000000000000000000000000000000000000000000000000000000000195FC40C13_} refs=0",
        ],
        must_step: &["25", "26", "27", "28", "29", "30", "31", "32", "33", "10", "14", "15", "16", "21"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "arg_passing_test.tolk",
        flags: "--arg 7 --arg 3",
        exit_code: 0,
        source_steps: 42,
        calls: &[
            "main(a=7, b=3) -> 624",
            "add(a=7, b=3) -> 10",
            "square(n=3) -> 9",
            "chain(seed=7, step=3) -> 605",
            "add(a=7, b=7) -> 14",
            "square(n=14) -> 196",
            "add(a=14, b=3) -> 17",
            "weighted(x=196, y=17, w=3) -> 605",
        ],
        must_step: &["31", "32", "33", "34", "8", "9", "14", "15", "20", "21", "25", "26", "27"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "bitwise_ops_test.tolk",
        flags: "--arg 240 --arg 15",
        exit_code: 0,
        source_steps: 134,
        calls: &[
            "main(a=240, b=15) -> 404408",
            "mix(a=240, b=15) -> 4044",
            "popCount(v=4044) -> 8",
        ],
        must_step: &["30", "31", "32", "17", "18", "19", "20", "21", "22", "23", "24", "25", "26", "8", "9", "10", "11", "13"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "branch_on_argument_test.tolk",
        flags: "--arg 20",
        exit_code: 0,
        source_steps: 13,
        calls: &[
            "main(x=20) -> 45",
            "bump(x=20) -> 46",
        ],
        must_step: &["12", "13", "14", "16", "7", "8"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "branch_on_argument_test.tolk",
        flags: "--arg 1",
        exit_code: 0,
        source_steps: 11,
        calls: &[
            "main(x=1) -> 8",
            "bump(x=1) -> 8",
        ],
        must_step: &["12", "13", "16", "7", "8"],
        never_step: &["14"],
        io: &[],
    },
    Pin {
        file: "builder_refs_test.tolk",
        flags: "--arg 7 --arg 3",
        exit_code: 0,
        source_steps: 56,
        calls: &[
            "main(a=7, b=3) -> 10751",
            "packOuter(a=7, b=3) -> raw x{0AC_} refs=3",
            "unpack(c=raw x{0AC_} refs=3) -> 10751",
        ],
        must_step: &["33", "34", "14", "15", "16", "17", "21", "22", "23", "24", "25", "26", "27", "28", "29"],
        never_step: &[],
        io: &[],
    },
    // encode(42, 99): uint32 42, int16 99, bool false, then the 49 bits so
    // far as uint8: 57 bits, x{0000002A006318C_}. decode gives
    // (42 + 99) * 1000 + 49; each storeAndLoad writes its value as 32 bits
    // and reads it back. Every c4 write and read is an io event, in order.
    Pin {
        file: "cell_ops_test.tolk",
        flags: "--arg 42 --arg 99",
        exit_code: 0,
        source_steps: 62,
        calls: &[
            "main(counter=42, delta=99) -> 141190",
            "encode(counter=42, delta=99) -> raw x{0000002A006318C_} refs=0",
            "decode(c=raw x{0000002A006318C_} refs=0) -> 141049",
            "storeAndLoad(value=42) -> 42",
            "storeAndLoad(value=99) -> 99",
        ],
        must_step: &["36", "37", "38", "39", "40", "41", "9", "10", "11", "12", "13", "14", "15", "19", "20", "21", "22", "23", "24", "25", "30", "31", "32"],
        never_step: &[],
        io: &[
            "Write: setData x{0000002A006318C_} refs=0",
            "Read: getData x{0000002A006318C_} refs=0",
            "Write: setData x{0000002A} refs=0",
            "Read: getData x{0000002A} refs=0",
            "Write: setData x{00000063} refs=0",
            "Read: getData x{00000063} refs=0",
        ],
    },
    Pin {
        file: "contract_entrypoints_test.tolk",
        flags: "--internal-message --msg-value 5000 --msg-body-hex 0000000100000007",
        exit_code: 0,
        source_steps: 21,
        calls: &[
            "onInternalMessage(in.body=raw x{0000000100000007} refs=0) -> void",
            "handleInternal(op=1, amount=7) -> 15",
        ],
        must_step: &["21", "22", "23", "24", "25", "10", "11", "12"],
        never_step: &["29", "30", "31", "32", "16", "17"],
        io: &["Write: setData x{0000000F} refs=0"],
    },
    Pin {
        file: "contract_entrypoints_test.tolk",
        flags: "--external-message --msg-body-hex 0000000300000009",
        exit_code: 0,
        source_steps: 16,
        calls: &[
            "onExternalMessage(inMsg=raw x{0000000300000009} refs=0) -> void",
            "handleExternal(seq=3, step=9) -> 12",
        ],
        must_step: &["29", "30", "31", "32", "16", "17"],
        never_step: &["21", "22", "23", "24", "25", "10", "11", "12"],
        io: &["Write: setData x{0000000C} refs=0"],
    },
    Pin {
        file: "control_flow_test.tolk",
        flags: "--arg 7 --arg 3",
        exit_code: 0,
        source_steps: 78,
        calls: &[
            "main(a=7, b=3) -> 58",
            "classify(raw=4) -> 1",
            "loopSum(limit=3) -> 3",
            "repeatCount(times=3) -> 6",
            "doubleUntil(start=3, bound=28) -> 48",
        ],
        must_step: &["45", "46", "47", "48", "49", "7", "8", "10", "13", "15", "19", "20", "21", "22", "23", "25", "29", "30", "31", "33", "37", "38", "39", "40", "41"],
        never_step: &["9", "11"],
        io: &[],
    },
    Pin {
        file: "error_paths_test.tolk",
        flags: "--arg 7 --arg 7",
        exit_code: 13,
        source_steps: 24,
        calls: &[
            "main(n=7, limit=7) -> <no value>",
            "risky(n=7) -> <no value>",
            "checkedDiv(a=107, b=0) -> <no value>",
        ],
        must_step: &["21", "22", "23", "24", "9", "26", "28", "14", "15"],
        never_step: &["10", "17", "29"],
        io: &["TraceLogEvent: TVM exception 7 caught (step 20)", "Error: TVM exception 13: the run ended with exit code 13"],
    },
    // divide(100, 0) raises integer overflow (4) at line 14; jumping to
    // the installed handler, which needs three stack values, raises a stack
    // underflow (2), which ends the run with code 2, as on the node.
    Pin {
        file: "double_exception_test.tolk",
        flags: "--arg 0",
        exit_code: 2,
        source_steps: 5,
        calls: &[
            "main(divisor=0) -> <no value>",
            "divide(a=100, b=0) -> <no value>",
        ],
        must_step: &["17", "18", "19", "13", "14"],
        never_step: &[],
        io: &[
            "TraceLogEvent: TVM exception 4 could not be handled (step 8): handling it raised exception 2",
            "Error: TVM exception 2: the run ended with exit code 2",
        ],
    },
    // 100 / 5: nothing is raised.
    Pin {
        file: "double_exception_test.tolk",
        flags: "--arg 5",
        exit_code: 0,
        source_steps: 6,
        calls: &["main(divisor=5) -> 20", "divide(a=100, b=5) -> 20"],
        must_step: &["17", "18", "19", "13", "14"],
        never_step: &[],
        io: &[],
    },
    // divide(100, 0) raises integer overflow (4) at line 10, which the catch
    // turns into 1004 at line 18; storeUint(1004, 3) then raises a range
    // check (5) at line 20 that nothing catches, so line 21 never runs.
    Pin {
        file: "implicit_exceptions_test.tolk",
        flags: "--arg 0 --arg 3",
        exit_code: 5,
        source_steps: 20,
        calls: &[
            "main(divisor=0, width=3) -> <no value>",
            "divide(a=100, b=0) -> <no value>",
        ],
        must_step: &["13", "14", "15", "16", "9", "10", "18", "20"],
        never_step: &["21"],
        io: &["TraceLogEvent: TVM exception 4 caught (step 18)", "Error: TVM exception 5: the run ended with exit code 5"],
    },
    // 100 / 2 = 50 fits 16 bits: the result is 50 + 16.
    Pin {
        file: "implicit_exceptions_test.tolk",
        flags: "--arg 2 --arg 16",
        exit_code: 0,
        source_steps: 22,
        calls: &[
            "main(divisor=2, width=16) -> 66",
            "divide(a=100, b=2) -> 50",
        ],
        must_step: &["13", "14", "15", "16", "9", "10", "20", "21"],
        never_step: &["18"],
        io: &[],
    },
    Pin {
        file: "flow_test.tolk",
        flags: "--arg 10 --arg 32",
        exit_code: 0,
        source_steps: 11,
        calls: &[
            "main(a=10, b=32) -> 94",
            "compute(a=10, b=32) -> 94",
        ],
        must_step: &["12", "5", "6", "7", "8"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "function_attributes_test.tolk",
        flags: "--arg 7 --arg 3",
        exit_code: 0,
        source_steps: 30,
        calls: &[
            "main(a=7, b=3) -> 12",
            "ownerScore(seed=7) -> 42",
            "addInline(a=7, b=3) -> 10",
            "scaleRef(x=10, factor=3) -> 30",
            "isPositive(x=-2) -> false",
        ],
        must_step: &["34", "35", "36", "37", "38", "9", "10", "15", "16", "21", "22", "27", "30"],
        never_step: &["28"],
        io: &[],
    },
    Pin {
        file: "generics_test.tolk",
        flags: "--arg 7 --arg 3",
        exit_code: 0,
        source_steps: 37,
        calls: &[
            "main(x=7, y=3) -> 34",
            "larger<int>(a=7, b=3) -> 7",
            "larger<int>(a=-7, b=-3) -> -3",
            "larger<coins>(a=7, b=30) -> 30",
            "makePair<int, coins>(a=7, b=30) -> {7, 30}",
        ],
        must_step: &["24", "25", "26", "27", "28", "29", "12", "13", "14", "16", "20"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "imports_test.tolk",
        flags: "--arg 5 --arg 4",
        exit_code: 0,
        source_steps: 19,
        calls: &[
            "main(x=5, y=4) -> 140",
            "double(x=5) -> 10",
            "Pair.sum(self={10, 4}) -> 14",
        ],
        must_step: &["8", "9", "10", "11", "12", "imports_helpers.tolk:12", "imports_helpers.tolk:13", "imports_helpers.tolk:17", "imports_helpers.tolk:18"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "match_test.tolk",
        flags: "--arg 7 --arg 3",
        exit_code: 0,
        source_steps: 98,
        calls: &[
            "main(a=7, b=3) -> -97",
            "pick(selector=7, payload=3) -> Active{6}",
            "score(s=Active{6}) -> 6",
            "pick(selector=8, payload=3) -> Failed{103}",
            "score(s=Failed{103}) -> -103",
            "pick(selector=9, payload=3) -> Pending{3}",
            "score(s=Pending{3}) -> 0",
        ],
        must_step: &["33", "34", "35", "36", "37", "38", "40", "14", "15", "17", "18", "20", "24", "25", "27", "29"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "method_receivers_test.tolk",
        flags: "--arg 7 --arg 3",
        exit_code: 0,
        source_steps: 23,
        calls: &[
            "main(x=7, y=3) -> 27",
            "Bag.create(a=7, b=3) -> <no value>",
            "Bag.add(self={7, 3}, extra=21) -> void",
            "Bag.total(self={28, 2}) -> 30",
            "int.clampTo(self=30, limit=25) -> 25",
        ],
        must_step: &["30", "31", "32", "33", "34", "13", "17", "21", "22", "26"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "multi_message_dispatch_test.tolk",
        flags: "--internal-message --msg-body-hex 0000000100000032",
        exit_code: 0,
        source_steps: 24,
        calls: &[
            "onInternalMessage(in.body=raw x{0000000100000032} refs=0) -> void",
            "handleDeposit(amount=50) -> 150",
        ],
        must_step: &["25", "26", "27", "28", "29", "30", "36", "10", "11"],
        never_step: &["31", "32", "34", "15", "16", "20", "21"],
        io: &["Write: setData x{0100000096} refs=0"],
    },
    Pin {
        file: "multi_message_dispatch_test.tolk",
        flags: "--internal-message --msg-body-hex 0000000200000032",
        exit_code: 0,
        source_steps: 28,
        calls: &[
            "onInternalMessage(in.body=raw x{0000000200000032} refs=0) -> void",
            "handleWithdraw(amount=50) -> 250",
        ],
        must_step: &["25", "26", "27", "28", "29", "31", "32", "36", "15", "16"],
        never_step: &["30", "34", "10", "11", "20", "21"],
        io: &["Write: setData x{02000000FA} refs=0"],
    },
    Pin {
        file: "multi_message_dispatch_test.tolk",
        flags: "--internal-message --msg-body-hex 0000000300000032",
        exit_code: 0,
        source_steps: 28,
        calls: &[
            "onInternalMessage(in.body=raw x{0000000300000032} refs=0) -> void",
            "handleQuery(amount=50) -> 350",
        ],
        must_step: &["25", "26", "27", "28", "29", "31", "34", "36", "20", "21"],
        never_step: &["30", "32", "10", "11", "15", "16"],
        io: &["Write: setData x{030000015E} refs=0"],
    },
    Pin {
        file: "multiline_struct_test.tolk",
        flags: "--arg 3 --arg 4",
        exit_code: 0,
        source_steps: 25,
        calls: &[
            "main(a=3, b=4) -> 2518",
            "makePoint(a=3, b=4) -> <no value>",
            "makeTriple(a=3, b=4) -> (7, 12, -1)",
        ],
        must_step: &["29", "30", "31", "32", "33", "12", "16", "20", "25"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "nested_calls_test.tolk",
        flags: "--arg 7 --arg 3",
        exit_code: 0,
        source_steps: 20,
        calls: &[
            "main(seed=7, k=3) -> 389",
            "outer(seed=7, k=3) -> 396",
            "middle(x=7, y=3) -> 32",
            "inner(a=7, b=3) -> 22",
        ],
        must_step: &["24", "25", "18", "19", "20", "12", "13", "14", "7", "8"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "persistent_storage_test.tolk",
        flags: "--arg 7 --arg 42",
        exit_code: 0,
        source_steps: 30,
        calls: &[
            "main(counter=7, owner=42) -> 14056",
            "Storage.save(self={7, 42}) -> void",
            "bumpCounter(by=7) -> 14",
            "Storage.load() -> {7, 42}",
            "Storage.save(self={14, 42}) -> void",
            "Storage.load() -> {14, 42}",
        ],
        must_step: &["28", "29", "30", "31", "32", "21", "22", "23", "24", "13", "17"],
        never_step: &[],
        // Storage is uint32 counter then uint64 owner: {7, 42} is
        // x{00000007000000000000002A}, {14, 42} x{0000000E000000000000002A}.
        io: &[
            "Write: setData x{00000007000000000000002A} refs=0",
            "Read: getData x{00000007000000000000002A} refs=0",
            "Write: setData x{0000000E000000000000002A} refs=0",
            "Read: getData x{0000000E000000000000002A} refs=0",
        ],
    },
    Pin {
        file: "string_literals_test.tolk",
        flags: "--arg 1",
        exit_code: 0,
        source_steps: 28,
        calls: &[
            "main(which=1) -> 10213040",
            "pick(which=1) -> \"hello, ton\"",
        ],
        must_step: &["17", "18", "19", "20", "21", "22", "23", "24", "10", "13"],
        never_step: &["11"],
        io: &[],
    },
    Pin {
        file: "throw_unless_throw_if_test.tolk",
        flags: "--arg 5 --arg 1",
        exit_code: 36,
        source_steps: 12,
        calls: &[
            "main(amount=5, probe=1) -> <no value>",
            "check(amount=5, probe=1) -> <no value>",
            "guardAmount(value=5) -> 10",
            "guardThreshold(probe=1) -> <no value>",
        ],
        must_step: &["27", "18", "8", "9", "19", "13"],
        never_step: &["14", "20", "21", "23"],
        io: &["Error: TVM exception 36: the run ended with exit code 36"],
    },
    Pin {
        file: "tuples_structs_test.tolk",
        flags: "--arg 3 --arg 5",
        exit_code: 0,
        source_steps: 34,
        calls: &[
            "main(a=3, b=5) -> 81",
            "sumPair(pair=(3, 5)) -> 8",
            "sumTuple(t=(3, 5, 8)) -> 39",
            "distanceSq(p={3, 5}) -> 34",
        ],
        must_step: &["28", "29", "30", "31", "32", "33", "34", "12", "13", "17", "18", "19", "23", "24"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "tvm_primitives_test.tolk",
        flags: "--arg 60",
        exit_code: 0,
        source_steps: 23,
        calls: &[
            "main(offset=60) -> 16393442",
            "secondsUntil(deadline=1700000060) -> 60",
        ],
        must_step: &["14", "15", "16", "17", "18", "19", "8", "9", "10"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "type_aliases_casting_test.tolk",
        flags: "--arg 100 --arg 7",
        exit_code: 0,
        source_steps: 17,
        calls: &[
            "main(amount=100, fee=7) -> 92",
            "applyFee(amount=100, fee=7) -> 93",
            "route(wc=-1, value=93) -> 92",
        ],
        must_step: &["20", "21", "22", "23", "24", "25", "10", "11", "15", "16"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "typed_untyped_cells_test.tolk",
        flags: "--arg 5",
        exit_code: 0,
        source_steps: 10,
        calls: &[
            "main(a=5) -> ({5, 7}, raw x{0005} refs=0)",
        ],
        must_step: &["11", "12", "13", "14"],
        never_step: &[],
        io: &[],
    },
    Pin {
        file: "variant_constructors_test.tolk",
        flags: "--arg 7",
        exit_code: 0,
        source_steps: 25,
        calls: &[
            "main(x=7) -> 15",
            "classify(x=7) -> Active{14}",
            "score(s=Active{14}) -> 15",
        ],
        must_step: &["38", "39", "40", "19", "22", "23", "29", "31", "34"],
        never_step: &["20", "25", "30", "32"],
        io: &[],
    },
];

/// Render a decoded value compactly: `7`, `true`, `"text"`, `{7, 3}`,
/// `(7, 12)`, `Active{6}`, `raw x{..} refs=n`, `<no value>`, `null`, `void`.
fn render(v: &serde_json::Value) -> String {
    let all = |key: &str| -> String {
        v[key]
            .as_array()
            .expect("elements")
            .iter()
            .map(render)
            .collect::<Vec<_>>()
            .join(", ")
    };
    match v["kind"].as_str().unwrap_or("?") {
        "Int" => v["i"].to_string(),
        "Bool" => v["b"].to_string(),
        "String" => v["text"].to_string(),
        "Struct" => format!("{{{}}}", all("field_values")),
        "Tuple" => format!("({})", all("elements")),
        "Variant" => format!(
            "{}{}",
            v["discriminator"].as_str().unwrap(),
            render(&v["contents"])
        ),
        "Raw" => format!("raw {}", v["r"].as_str().unwrap()),
        "Error" => "<no value>".into(),
        "None" => "null".into(),
        "Void" => "void".into(),
        other => panic!("a value kind these pins do not cover: {other} ({v}); extend `render`"),
    }
}

fn events(doc: &serde_json::Value) -> &Vec<serde_json::Value> {
    doc["events"].as_array().expect("events")
}

/// Record `file` with `flags` and decode the trace. `None` only when
/// ct-print is absent and not required (a `SKIP:` line was printed).
fn record(test: &str, file: &str, flags: &str) -> Option<(serde_json::Value, RecordOutcome)> {
    let ct_print = ct_print_path();
    if ct_print_absent(test, &ct_print, ct_print_required()) {
        return None;
    }
    let flags: Vec<String> = flags.split_whitespace().map(str::to_string).collect();
    let tmp = tempfile::tempdir().unwrap();
    let outcome = record_with(
        &fixtures_dir().join(file),
        tmp.path(),
        &options_from_flags(&flags),
    )
    .unwrap_or_else(|e| panic!("recording {file} failed: {e:#}"));
    let ct = std::fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|x| x == "ct"))
        .expect("a .ct container");
    let bytes = std::fs::read(&ct).unwrap();
    assert_eq!(&bytes[..5], &CTFS_MAGIC, "{file}: CTFS magic");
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

/// The program's calls, `name(arg=value, ...) -> return`, in entry order.
fn rendered_calls(doc: &serde_json::Value) -> Vec<String> {
    let mut entries: Vec<(i64, String)> = Vec::new();
    let mut returns = std::collections::HashMap::new();
    for e in events(doc) {
        if e["function"] == "<toplevel>" {
            continue;
        }
        let key = e["call_key"].as_i64().unwrap_or(-1);
        if e["kind"] == "call_entry" {
            let args: Vec<String> = e["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| format!("{}={}", a["varname"].as_str().unwrap(), render(&a["value"])))
                .collect();
            entries.push((
                key,
                format!("{}({})", e["function"].as_str().unwrap(), args.join(", ")),
            ));
        } else if e["kind"] == "call_exit" {
            assert!(
                returns.insert(key, render(&e["return_value"])).is_none(),
                "call {key} exits twice"
            );
        }
    }
    entries
        .into_iter()
        .map(|(key, call)| {
            let ret = returns
                .get(&key)
                .unwrap_or_else(|| panic!("{call} has no call_exit"));
            format!("{call} -> {ret}")
        })
        .collect()
}

/// Stepped (file name, line) pairs of the program, in order.
fn stepped(doc: &serde_json::Value) -> Vec<(String, i64)> {
    events(doc)
        .iter()
        .filter(|e| e["kind"] == "step" && e["function"] != "<toplevel>")
        .map(|e| {
            let path = e["path"].as_str().unwrap();
            let name = Path::new(path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            (name, e["line"].as_i64().unwrap())
        })
        .collect()
}

/// `"12"` (a line of `file`) or `"other.tolk:12"`.
fn line_ref(file: &str, r: &str) -> (String, i64) {
    match r.split_once(':') {
        Some((f, l)) => (f.to_string(), l.parse().unwrap()),
        None => (file.to_string(), r.parse().unwrap()),
    }
}

/// Values a variable takes in `function`'s steps, consecutive repeats
/// dropped (absences are skipped, not shown as a value).
fn trail(doc: &serde_json::Value, function: &str, var: &str) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::new();
    for e in events(doc) {
        if e["kind"] != "step" || e["function"] != function {
            continue;
        }
        for v in e["vars"].as_array().unwrap() {
            if v["varname"] == var {
                let i = v["value"]["i"].as_i64().expect("an Int");
                if out.last() != Some(&i) {
                    out.push(i);
                }
            }
        }
    }
    out
}

fn check(test: &str, pin: &Pin) -> Option<serde_json::Value> {
    let label = format!("{} {}", pin.file, pin.flags);
    let (doc, outcome) = record(test, pin.file, pin.flags)?;

    assert_eq!(outcome.exit_code, pin.exit_code, "{label}: exit code");
    assert_eq!(
        outcome.trace_steps, pin.source_steps,
        "{label}: source steps"
    );
    assert_eq!(
        doc["counts"]["steps"].as_u64(),
        Some(pin.source_steps as u64 + 1),
        "{label}: steps in the container (the program's and <toplevel>'s)"
    );
    assert_eq!(rendered_calls(&doc), pin.calls, "{label}: calls");

    let lines = stepped(&doc);
    for r in pin.must_step {
        let want = line_ref(pin.file, r);
        assert!(
            lines.contains(&want),
            "{label}: line {r} must be stepped: {lines:?}"
        );
    }
    for r in pin.never_step {
        let want = line_ref(pin.file, r);
        assert!(
            !lines.contains(&want),
            "{label}: line {r} does not execute: {lines:?}"
        );
    }
    // Every stepped line holds code: not blank, not only a comment.
    for (file, line) in &lines {
        let text = std::fs::read_to_string(fixtures_dir().join(file)).unwrap();
        let src = text.lines().nth(*line as usize - 1).unwrap_or("").trim();
        assert!(
            !src.is_empty() && !src.starts_with("//"),
            "{label}: {file}:{line} is stepped but holds no code"
        );
    }

    let io: Vec<String> = events(&doc)
        .iter()
        .filter(|e| e["kind"] == "io")
        .map(|e| {
            format!(
                "{}: {}",
                e["io_kind"].as_str().unwrap(),
                e["text"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(io, pin.io, "{label}: io events");

    let indices: Vec<i64> = events(&doc)
        .iter()
        .filter(|e| e["kind"] == "step")
        .map(|e| e["step_index"].as_i64().unwrap())
        .collect();
    assert!(
        indices.windows(2).all(|w| w[0] < w[1]),
        "{label}: step order"
    );

    let flags: Vec<&str> = pin.flags.split_whitespace().collect();
    let args: Vec<String> = flags
        .windows(2)
        .filter(|w| w[0] == "--arg")
        .map(|w| w[1].to_string())
        .collect();
    let recorded: Vec<String> = doc["metadata"]["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_string())
        .collect();
    assert_eq!(recorded, args, "{label}: metadata.args");
    assert!(
        doc["metadata"]["program"]
            .as_str()
            .unwrap()
            .ends_with(pin.file),
        "{label}: metadata.program"
    );
    Some(doc)
}

/// Check every pinned invocation of `file`.
fn check_file(test: &str, file: &str) -> Vec<serde_json::Value> {
    let pins: Vec<&Pin> = PINS.iter().filter(|p| p.file == file).collect();
    assert!(!pins.is_empty(), "{file} has no pin");
    pins.into_iter().filter_map(|p| check(test, p)).collect()
}

macro_rules! fixture_tests {
    ($($name:ident => $file:literal,)*) => {
        $(
            #[test]
            fn $name() {
                check_file(stringify!($name), $file);
            }
        )*
    };
}

fixture_tests! {
    test_address_coins_test_via_ct_print_full => "address_coins_test.tolk",
    test_arg_passing_test_via_ct_print_full => "arg_passing_test.tolk",
    test_bitwise_ops_test_via_ct_print_full => "bitwise_ops_test.tolk",
    test_branch_on_argument_test_via_ct_print_full => "branch_on_argument_test.tolk",
    test_builder_refs_test_via_ct_print_full => "builder_refs_test.tolk",
    test_cell_ops_test_via_ct_print_full => "cell_ops_test.tolk",
    test_contract_entrypoints_test_via_ct_print_full => "contract_entrypoints_test.tolk",
    test_control_flow_test_via_ct_print_full => "control_flow_test.tolk",
    test_double_exception_test_via_ct_print_full => "double_exception_test.tolk",
    test_error_paths_test_via_ct_print_full => "error_paths_test.tolk",
    test_flow_test_via_ct_print_full => "flow_test.tolk",
    test_implicit_exceptions_test_via_ct_print_full => "implicit_exceptions_test.tolk",
    test_function_attributes_test_via_ct_print_full => "function_attributes_test.tolk",
    test_generics_test_via_ct_print_full => "generics_test.tolk",
    test_imports_test_via_ct_print_full => "imports_test.tolk",
    test_method_receivers_test_via_ct_print_full => "method_receivers_test.tolk",
    test_multi_message_dispatch_test_via_ct_print_full => "multi_message_dispatch_test.tolk",
    test_multiline_struct_test_via_ct_print_full => "multiline_struct_test.tolk",
    test_nested_calls_test_via_ct_print_full => "nested_calls_test.tolk",
    test_persistent_storage_test_via_ct_print_full => "persistent_storage_test.tolk",
    test_string_literals_test_via_ct_print_full => "string_literals_test.tolk",
    test_throw_unless_throw_if_test_via_ct_print_full => "throw_unless_throw_if_test.tolk",
    test_tuples_structs_test_via_ct_print_full => "tuples_structs_test.tolk",
    test_tvm_primitives_test_via_ct_print_full => "tvm_primitives_test.tolk",
    test_type_aliases_casting_test_via_ct_print_full => "type_aliases_casting_test.tolk",
    test_typed_untyped_cells_test_via_ct_print_full => "typed_untyped_cells_test.tolk",
    test_variant_constructors_test_via_ct_print_full => "variant_constructors_test.tolk",
}

/// Restored from the Tolk M9 suite: storage writes and reads surface as
/// `Write` / `Read` io events tagged `TonSetData` / `TonGetData`, and the
/// value read back reaches the `loaded` variable. Here they come from the
/// VM's own `POP c4` / `PUSH c4`, not from the source text.
#[test]
fn test_cell_ops_test_storage_io_events() {
    let Some((doc, _)) = record(
        "test_cell_ops_test_storage_io_events",
        "cell_ops_test.tolk",
        "--arg 42 --arg 99",
    ) else {
        return;
    };
    let counts = &doc["counts"];
    assert!(
        counts["io_events"].as_u64().unwrap_or(0) >= 2,
        "expected >=2 io_events (setData + getData); counts={counts}"
    );
    let io: Vec<(String, String)> = events(&doc)
        .iter()
        .filter(|e| e["kind"] == "io")
        .map(|e| {
            (
                e["io_kind"].as_str().unwrap().to_string(),
                e["metadata"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let write = ("Write".to_string(), "TonSetData".to_string());
    let read = ("Read".to_string(), "TonGetData".to_string());
    assert_eq!(
        io,
        vec![
            write.clone(),
            read.clone(),
            write.clone(),
            read.clone(),
            write,
            read
        ]
    );

    // `loaded` holds what each storeAndLoad read back from storage.
    assert_eq!(trail(&doc, "storeAndLoad", "loaded"), vec![42, 99]);
}

/// Restored from the Tolk M9 suite: the run's `throw` surfaces as an io
/// event. Now only an exception that was raised appears: the caught
/// `assert ... throw 7` and the uncaught `throw 13`, with their codes.
#[test]
fn test_error_paths_test_emits_throw_event() {
    let Some((doc, _)) = record(
        "test_error_paths_test_emits_throw_event",
        "error_paths_test.tolk",
        "--arg 7 --arg 7",
    ) else {
        return;
    };
    let counts = &doc["counts"];
    assert!(
        counts["io_events"].as_u64().unwrap_or(0) >= 1,
        "expected at least one io_event for the `throw`/`assert` path; counts={counts}"
    );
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
    assert_eq!(
        io,
        vec![
            (
                "TraceLogEvent".to_string(),
                "TVM exception 7 caught (step 20)".to_string()
            ),
            (
                "Error".to_string(),
                "TVM exception 13: the run ended with exit code 13".to_string()
            ),
        ]
    );
}

/// Restored from the Tolk M9 suite: tensors, tuples and structs appear as
/// `Tuple` / `Struct` values, not stringified, and the functions return
/// what the source computes for (3, 5).
#[test]
fn test_tuples_structs_test_value_kinds_present() {
    let Some((doc, _)) = record(
        "test_tuples_structs_test_value_kinds_present",
        "tuples_structs_test.tolk",
        "--arg 3 --arg 5",
    ) else {
        return;
    };
    let mut kinds = std::collections::BTreeSet::new();
    for ev in events(&doc) {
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
    let returns: Vec<i64> = events(&doc)
        .iter()
        .filter(|e| e["kind"] == "call_exit" && e["function"] != "<toplevel>")
        .map(|e| e["return_value"]["i"].as_i64().expect("Int.i"))
        .collect();
    // sumPair 3 + 5, sumTuple 3 * (5 + 8), distanceSq 9 + 25, then main.
    assert_eq!(returns, vec![8, 39, 34, 81]);
}

/// Restored from the Tolk M9 suite, as a pin plus loops: each loop
/// variable's trail, iteration by iteration, as derived from the source.
#[test]
fn test_control_flow_test_loops_and_branches_executed() {
    for doc in check_file(
        "test_control_flow_test_loops_and_branches_executed",
        "control_flow_test.tolk",
    ) {
        assert_eq!(trail(&doc, "loopSum", "total"), vec![0, 1, 3]);
        assert_eq!(trail(&doc, "loopSum", "i"), vec![0, 1, 2, 3]);
        assert_eq!(trail(&doc, "repeatCount", "counter"), vec![0, 2, 4, 6]);
        assert_eq!(trail(&doc, "doubleUntil", "x"), vec![3, 6, 12, 24, 48]);
    }
}

#[test]
fn test_bitwise_ops_test_loop_trail() {
    for doc in check_file("test_bitwise_ops_test_loop_trail", "bitwise_ops_test.tolk") {
        assert_eq!(trail(&doc, "popCount", "bits"), (0..=8).collect::<Vec<_>>());
        assert_eq!(
            trail(&doc, "popCount", "v"),
            vec![4044, 2022, 1011, 505, 252, 126, 63, 31, 15, 7, 3, 1, 0]
        );
    }
}

#[test]
fn test_match_test_via_ct_print_full() {
    for doc in check_file("test_match_test_via_ct_print_full", "match_test.tolk") {
        assert_eq!(trail(&doc, "main", "total"), vec![0, 6, -97]);
        assert_eq!(trail(&doc, "main", "i"), vec![0, 1, 2, 3]);
    }
}

/// The canonical cross-recorder values: a=10, b=32, sum_val=42,
/// doubled=84, final_result=94.
#[test]
fn test_flow_test_canonical_values() {
    for doc in check_file("test_flow_test_canonical_values", "flow_test.tolk") {
        assert_eq!(trail(&doc, "compute", "sum_val"), vec![42]);
        assert_eq!(trail(&doc, "compute", "doubled"), vec![84]);
        assert_eq!(trail(&doc, "compute", "final_result"), vec![94]);
    }
}

/// Every invocation a fixture header states is pinned here, and every pin
/// is an invocation a header states: no fixture runs unchecked.
#[test]
fn test_every_fixture_invocation_is_pinned() {
    let not_runnable = ["imports_helpers.tolk", "rejected_by_compiler_test.tolk"];
    let mut stated = Vec::new();
    for entry in std::fs::read_dir(fixtures_dir()).unwrap() {
        let path: PathBuf = entry.unwrap().path();
        if path.extension().is_none_or(|x| x != "tolk") {
            continue;
        }
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        let invocations = recorded_invocations(&path);
        if not_runnable.contains(&file.as_str()) {
            assert!(invocations.is_empty());
            continue;
        }
        assert!(!invocations.is_empty(), "{file} states no invocation");
        for flags in invocations {
            stated.push((file.clone(), flags.join(" ")));
        }
    }
    for (file, flags) in &stated {
        assert!(
            PINS.iter().any(|p| p.file == file && p.flags == flags),
            "{file} {flags} is not pinned"
        );
    }
    for p in PINS {
        assert!(
            stated.iter().any(|(f, fl)| f == p.file && fl == p.flags),
            "{} {} is pinned but not stated in the fixture's header",
            p.file,
            p.flags
        );
    }
}

/// The CLI records a fixture into a CTFS container.
#[test]
fn test_ton_cli_record() {
    let tmp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let out_dir = tmp_dir.path().join("cli-traces");
    let output = Command::new(env!("CARGO_BIN_EXE_codetracer-ton-recorder"))
        .arg("record")
        .arg(fixtures_dir().join("flow_test.tolk"))
        .args(["--arg", "10", "--arg", "32", "--out-dir"])
        .arg(&out_dir)
        .env_remove("CODETRACER_TON_RECORDER_DISABLED")
        .env_remove("CODETRACER_TON_RECORDER_OUT_DIR")
        .output()
        .expect("failed to run");
    assert!(
        output.status.success(),
        "record should succeed, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("TVM exit code 0, 8 VM steps"),
        "the CLI reports the execution: {stderr}"
    );
    let ct: Vec<_> = std::fs::read_dir(&out_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "ct"))
        .collect();
    assert_eq!(ct.len(), 1, "one .ct container");
    assert_eq!(&std::fs::read(&ct[0]).unwrap()[..5], &CTFS_MAGIC);
}

/// The CLI's `check` runs the oracle and reports agreement.
#[test]
fn test_ton_cli_check() {
    let output = Command::new(env!("CARGO_BIN_EXE_codetracer-ton-recorder"))
        .arg("check")
        .arg(fixtures_dir().join("flow_test.tolk"))
        .args(["--arg", "10", "--arg", "32"])
        .output()
        .expect("failed to run");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "agreement on all 8 steps (tycho-vm 8, node 8)"
    );
}
