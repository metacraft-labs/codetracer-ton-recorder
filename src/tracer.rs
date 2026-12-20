//! Tracer implementation for Tolk/TON programs.
//!
//! Parses a Tolk source file to extract function definitions, variable
//! declarations (var/val), assignments, and return statements, evaluates
//! them via a real TVM (using `tycho-vm`), and emits CodeTracer trace
//! events (steps, calls, returns, variables).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use codetracer_trace_types::{EventLogKind, Line, TypeId, TypeKind, ValueRecord, NONE_VALUE};
use codetracer_trace_writer_nim::trace_writer::TraceWriter;
use codetracer_trace_writer_nim::{create_trace_writer, TraceEventsFileFormat};
use eyre::{eyre, Context, Result};

use crate::source_map::SourceMap;
use crate::stack_tracker::{self, StackTracker};
use crate::tvm::ContextParam;

// The recorder is CTFS-only per `Recorder-CLI-Conventions.md` §4 (see
// `codetracer-specs`).  We pin every `create_trace_writer` call site to
// this constant so the tracer surface no longer carries a `format`
// parameter and the writer cannot accidentally drift away from the
// canonical multi-stream container.
const CTFS_FORMAT: TraceEventsFileFormat = TraceEventsFileFormat::Ctfs;

// ---------------------------------------------------------------------------
// Tolk AST types
// ---------------------------------------------------------------------------

/// A parsed Tolk function definition.
#[derive(Debug, Clone)]
#[allow(dead_code)]
struct FunctionDef {
    /// Function name (e.g. "main", "compute").
    name: String,
    /// Return type name (e.g. "int", "bool").
    return_type: Option<String>,
    /// Parameter list: (name, type_name) pairs.
    params: Vec<(String, String)>,
    /// Generic type parameters (`fun max<T>(...)` → `["T"]`).  A call
    /// site's explicit type arguments (`max<coin>(...)`) substitute for
    /// them; see `evaluate_function`.
    type_params: Vec<String>,
    /// Body statements.
    body: Vec<Statement>,
    /// 1-based line number where the function definition starts.
    line: u32,
    /// `@method_id(N)` value when the function carries one, otherwise
    /// `None`.  Real-world Tolk contracts attach `@method_id` to
    /// every getter so the on-chain dispatch table can route requests
    /// by method id; the recorder preserves it on the function entry
    /// so future channels (calltrace metadata, frontend filters) can
    /// surface it without re-parsing the source.
    method_id: Option<i64>,
    /// Absolute path to the source file this function was parsed
    /// from.  Cross-file fixtures (`import "helpers.tolk";`) carry
    /// the imported file's path here so step events emitted from the
    /// imported helper land under the correct source path on the
    /// frontend's source pane.  See `imports_test.tolk` for the
    /// canonical fixture.
    source_path: PathBuf,
}

/// A parsed statement in a Tolk function body.
#[derive(Debug, Clone)]
#[allow(clippy::enum_variant_names)]
enum Statement {
    /// `var <name>[: <type>] = <expr>;` or `val <name>[: <type>] = <expr>;`
    ///
    /// `type_name` is `None` for the typeless `var b = beginCell();`
    /// shape that Tolk allows for Cell / Slice / Builder bindings —
    /// the recorder defaults the on-trace type id to `int` so these
    /// continue to round-trip through `register_variable_with_full_value`
    /// even when no annotation is present.
    VarBinding {
        name: String,
        type_name: Option<String>,
        expr: String,
        line: u32,
    },
    /// `<name> = <expr>;` — bare assignment to an already-bound
    /// variable.  Required for loop bodies like `total = total + i;`
    /// and branch-arm rebindings like `sign = -1;`.
    Assign {
        name: String,
        expr: String,
        line: u32,
    },
    /// `return <expr>;`
    Return { expr: String, line: u32 },
    /// `throw <code>;` — Tolk's program-level failure marker.  Per
    /// `metacraft-specs/policies/recorder-test-requirements.md` §2,
    /// reaching this statement MUST surface an
    /// `EventLogKind::Error` io_event carrying the thrown exception
    /// code.  The recorder today only follows the call chain from
    /// `main()`, so `throw` is currently surfaced via a static
    /// post-execution sweep (`emit_error_events_for_program`) — once
    /// the recorder gains control-flow execution of every reachable
    /// throw, the inline arm in `evaluate_function` should emit the
    /// event live and the sweep should dedupe.
    Throw {
        /// The raw exception-code expression (e.g. `"7"`, `"42"`).
        code: String,
        #[allow(dead_code)]
        line: u32,
    },
    /// `assert (<cond>, <code>);` — Tolk's runtime assertion.  Per
    /// the same recorder-test-requirements policy this MUST surface
    /// as an `EventLogKind::Error` io_event when the assertion would
    /// fail.  Same static-sweep limitation as `Throw` above applies.
    Assert {
        /// The raw condition expression (e.g. `"probe > 0"`).  Held
        /// for the future runtime-aware emit path (see the
        /// `Statement::Assert` arm in `evaluate_function`) where we
        /// will evaluate the condition via the TVM and only emit the
        /// Error io_event when it would fail.  Until that lands the
        /// static sweep ignores this field and emits unconditionally.
        #[allow(dead_code)]
        condition: String,
        /// The raw exception-code expression (e.g. `"13"`).
        code: String,
        #[allow(dead_code)]
        line: u32,
    },
    /// `if (cond) { ... } [else if (cond) { ... }]* [else { ... }]?`
    ///
    /// The recorder's brace-tracking parser collapses
    /// `else if (cond) { ... }` into a chained `If` whose `else_block`
    /// is a single-element `Vec<Statement>` containing another `If`.
    /// `then_block` always exists; `else_block` is empty when no
    /// `else` arm is present.
    If {
        cond: String,
        then_block: Vec<Statement>,
        else_block: Vec<Statement>,
        line: u32,
    },
    /// `while (cond) { ... }` — top-tested loop.
    While {
        cond: String,
        body: Vec<Statement>,
        line: u32,
    },
    /// `repeat (count) { ... }` — fixed-count loop.  `count_expr` is
    /// evaluated once before the loop starts.
    Repeat {
        count_expr: String,
        body: Vec<Statement>,
        line: u32,
    },
    /// `do { ... } until (cond);` — bottom-tested loop.  The body is
    /// always executed at least once; `cond` is checked after each
    /// iteration and the loop exits when it evaluates truthy.
    DoUntil {
        body: Vec<Statement>,
        cond: String,
        line: u32,
    },
    /// `<callee>(...);` invoked as a statement (return value
    /// discarded).  Used for storage-mutation calls like
    /// `set_data(c);`.
    ExprStatement { expr: String, line: u32 },
    /// `throwIf(<code>, <cond>);` / `throwUnless(<code>, <cond>);`
    /// (and the FunC-era spellings `throw_if` / `throw_unless`)
    /// — Tolk's pervasive guard idiom.  Unlike the unconditional
    /// `Throw` / static-sweep `Assert` variants, these MUST evaluate
    /// the condition at runtime and only fire the Error io_event
    /// when the gate actually trips (the `mode` field selects which
    /// truth value trips it).  The event is tagged `TolkThrowIf` /
    /// `TolkThrowUnless` so it stays distinct from the static-sweep
    /// `TolkThrow`.  Implemented inline in `execute_statement`;
    /// deliberately NOT walked by `emit_error_events_for_program` so
    /// a non-tripping gate does not produce a spurious io_event the
    /// way the static `throw` / `assert` sweep does for unreachable
    /// failure markers.
    GatedThrow {
        /// Raw exception-code expression (e.g. `"40"`, `"36"`).
        code: String,
        /// Raw condition expression (e.g. `"value == 0"`,
        /// `"probe >= 7"`).
        condition: String,
        /// Selects whether the gate trips on a true or false
        /// condition.  `Mode::If` = throw when cond is truthy
        /// (TON's `throwIf`); `Mode::Unless` = throw when cond is
        /// falsy (TON's `throwUnless`).
        mode: GateMode,
        /// The guard's name as written in the source (`throwIf`,
        /// `throw_if`, ...), echoed in the io_event text.
        spelling: &'static str,
        line: u32,
    },
    /// `match (scrutinee) { Constructor => { ... }; Constructor(payload)
    /// => { ... }; ... }` — Tolk's pattern-matching dispatch over a
    /// user-defined sum type.  At runtime we evaluate the scrutinee
    /// to a `Value::Struct` (whose `type_name` is the variant's
    /// constructor name), pick the arm whose `constructor` matches
    /// (NOT a lexical last-arm-wins fallback), bind any
    /// `payload_binding` to the variant's first field, and execute
    /// that arm's body in the surrounding `env`.  See
    /// `match_test.tolk` for the canonical fixture.
    Match {
        scrutinee: String,
        arms: Vec<MatchArm>,
        line: u32,
    },
}

/// Selector for `Statement::GatedThrow` — see its doc comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GateMode {
    /// `throwIf(<code>, <cond>);` — trip when cond is truthy.
    If,
    /// `throwUnless(<code>, <cond>);` — trip when cond is falsy.
    Unless,
}

impl GateMode {
    /// The io_event metadata tag of a tripped guard.
    fn event_tag(self) -> &'static str {
        match self {
            GateMode::If => "TolkThrowIf",
            GateMode::Unless => "TolkThrowUnless",
        }
    }
}

/// A single arm of a `match` statement.  `constructor` is the
/// variant tag (e.g. `Pending`, `Active`); `payload_binding` is the
/// optional local-name binder for the variant's first field
/// (`Active(n)` binds `n` to the variant's first field for the arm
/// body); `body` is the block that runs when this arm fires.
#[derive(Debug, Clone)]
struct MatchArm {
    constructor: String,
    payload_binding: Option<String>,
    body: Vec<Statement>,
    #[allow(dead_code)]
    line: u32,
}

/// A run-time Tolk value flowing through the hand-rolled evaluator.
///
/// The recorder grew out of an int-only proof-of-concept where the
/// evaluation env was `HashMap<String, i64>`.  That was enough for
/// the pure-arithmetic fixtures (`flow_test.tolk`, `nested_calls_test.tolk`,
/// `control_flow_test.tolk`), but `tuples_structs_test.tolk` exercises
/// two structured shapes — tuple literal `(10, 20)` and struct literal
/// `Point { x: 3, y: 4 }` — that the trace MUST surface as
/// `ValueRecord::Tuple` / `ValueRecord::Struct` per
/// `metacraft-specs/policies/recorder-test-requirements.md`.
///
/// `Value` is the smallest superset that lets the same env carry both
/// scalars (for the existing TVM arithmetic pipeline) and the new
/// structured shapes.  Conversion to `ValueRecord` happens at the
/// `register_variable_with_full_value` boundary; conversion back to
/// `i64` (for `tvm_eval_expr_checked`) happens via `Value::as_i64`
/// (used to project the env down to the int sub-env).
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Int(i64),
    /// Tolk tuple literal — emitted as `ValueRecord::Tuple`.
    Tuple(Vec<Value>),
    /// A TVM `tuple`: a list of values that grows with `push`, read
    /// with `size()` / `get<T>(i)`.  Emitted as `ValueRecord::Sequence`
    /// of type `tuple`, the trace format's ordered collection, since
    /// unlike a tensor its length is not part of its type.
    TvmTuple(Vec<Value>),
    /// The outcome of a TON call that raised a TVM exception, already
    /// on the trace as an `Error` io_event: there is no value.  Never
    /// stored or recorded; `eval_expr_to_value` turns it into `None`,
    /// as it does for a failed TVM arithmetic evaluation.
    Missing,
    /// Tolk struct literal — emitted as `ValueRecord::Struct`.  The
    /// type name is needed so we can `ensure_type_id` the right
    /// `TypeKind::Struct`; field names are kept for `p.field` access.
    Struct {
        type_name: String,
        fields: Vec<(String, Value)>,
    },
    /// In-progress TON Builder: the items handed to `storeInt` /
    /// `storeUint` / `storeCoins` / `storeAddress` in the order they
    /// were appended, and the sub-cells appended by `storeRef` /
    /// `storeMaybeRef`.  The Slice produced by `cell.beginParse()`
    /// reads them back in the same order.  This is a recorder-side
    /// abstraction — no real cell bits are constructed — but it is
    /// sufficient to round-trip the values the fixtures store.
    Builder(CellData),
    /// Finalised cell, produced by `Builder::endCell` or a chained
    /// `beginCell().storeInt(...).endCell()` expression.
    Cell(CellData),
    /// Read-cursor slice produced by `Cell::beginParse`: the data the
    /// originating cell carried, with `pos` advancing as `load*` calls
    /// consume items and `ref_pos` as `loadRef` / `loadMaybeRef`
    /// consume refs.
    Slice {
        data: CellData,
        pos: usize,
        ref_pos: usize,
    },
    /// A `slice` produced from a Tolk source-level string literal —
    /// either UTF-8 text (`"abc"`) or hex bytes (`0x"abcd"`).  The
    /// recorder keeps the encoding tag so the resulting
    /// `ValueRecord::Raw` payload can render `Slice<text> ...`
    /// vs `Slice<hex> ...` and downstream consumers can tell the
    /// two literal flavours apart.  See `string_literals_test.tolk`
    /// for the canonical fixture.
    SliceLit {
        encoding: SliceEncoding,
        bytes: Vec<u8>,
    },
    /// Tolk's `coin` domain type — a tagged Int whose semantic
    /// distinction from a plain `int` is preserved at the
    /// `ValueRecord` boundary via a dedicated `coin` `type_id`.
    /// See `address_coins_test.tolk` and `tvm_primitives_test.tolk`
    /// for the canonical fixtures: `coin` arises both from formal
    /// parameter declarations (`fun ...(myBalance: coin, ...)`) and
    /// from the TVM context primitive `myBalance()`.  The underlying
    /// `i64` flows through `as_i64` so coin participates in the
    /// arithmetic pipeline transparently.
    Coin(i64),
    /// Tolk's `address` domain type — TON's account address modelled
    /// as a (workchain, hash) pair.  Surfaces as a structured
    /// `ValueRecord::Struct` with two named fields so frontend /
    /// address-decoder consumers can render the pair as
    /// `<wc>:<hex-hash>`.  Arises from formal parameter declarations
    /// (`fun ...(sender: address)`), from the TVM context primitives
    /// `msgSender()` / `myAddress()`, and from `var x: address =
    /// slice.loadAddress();` annotations that drive the recorder's
    /// int-to-Address lift.
    Address {
        workchain: i64,
        hash: i64,
    },
    /// Tolk's `null` literal before it meets a declared type.
    Null,
    /// A value of a nullable type `T?` (`int?` = `int | null`): `inner`
    /// is the declared `T`, and `value` is `None` for `null`.  Surfaces
    /// as `ValueRecord::Variant` whose discriminator names the case the
    /// value is in (`"int"` or `"null"`), under the type `T?`.
    Nullable {
        inner: String,
        value: Option<Box<Value>>,
    },
}

/// One item of a cell's data, in store order.  Each `store*` call
/// appends one item and the matching `load*` call reads it back; the
/// item keeps the kind it was stored as, so a cell shows an address as
/// an address rather than as a bare integer.
#[derive(Debug, Clone, PartialEq)]
enum CellItem {
    /// `storeInt` / `storeUint`.
    Int(i64),
    /// `storeCoins`.
    Coins(i64),
    /// `storeAddress`.
    Address { workchain: i64, hash: i64 },
}

impl CellItem {
    /// The item's numeric value, for the integer loaders.
    fn as_i64(&self) -> i64 {
        match self {
            CellItem::Int(i) | CellItem::Coins(i) => *i,
            CellItem::Address { hash, .. } => *hash,
        }
    }

    fn render(&self) -> String {
        match self {
            CellItem::Int(i) => i.to_string(),
            CellItem::Coins(i) => format!("coins({i})"),
            CellItem::Address { workchain, hash } => format!("addr({workchain}, {hash})"),
        }
    }
}

/// The contents of a TON cell: its data items and its refs, both in
/// store order.  A ref is `None` where `storeMaybeRef` stored `null`.
#[derive(Debug, Clone, Default, PartialEq)]
struct CellData {
    items: Vec<CellItem>,
    refs: Vec<Option<CellData>>,
}

impl CellData {
    /// What a slice has not consumed yet, as a cell of its own.
    fn remainder(&self, pos: usize, ref_pos: usize) -> CellData {
        CellData {
            items: self.items.get(pos..).unwrap_or_default().to_vec(),
            refs: self.refs.get(ref_pos..).unwrap_or_default().to_vec(),
        }
    }
}

/// Encoding selector for `Value::SliceLit`.  Tolk's source-level
/// surface is `"abc"` (text) and `0x"abcd"` (hex); both lift to the
/// same wire-level `slice` value but the recorder must surface the
/// distinction so the trace pins each literal flavour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SliceEncoding {
    /// `"abc"` — UTF-8 codepoints, byte-for-byte.
    Text,
    /// `0x"abcd"` — hex nibbles parsed into the raw byte stream.
    Hex,
}

impl Value {
    /// Project to `i64` for the TVM arithmetic pipeline.  Only the
    /// `Int` variant has a meaningful answer; structured values can't
    /// be substituted into a TVM PUSHINT/ADD/MUL/... program.
    fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            // `coin` is a tagged Int; it round-trips through the TVM
            // arithmetic pipeline transparently so `myBalance +
            // msgValue` (both `coin`) computes a meaningful sum.
            Value::Coin(i) => Some(*i),
            // A non-null `T?` takes part in arithmetic as its `T`.
            Value::Nullable { value: Some(v), .. } => v.as_i64(),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// The main tracer
// ---------------------------------------------------------------------------

/// The main tracer struct that captures Tolk execution traces.
pub struct TolkTracer {
    writer: Box<dyn TraceWriter + Send>,
    /// Registered type IDs for Tolk types.
    type_ids: HashMap<String, codetracer_trace_types::TypeId>,
    /// In-memory shadow of the on-chain persistent storage cell, set
    /// via `set_data(c)` and re-fetched via `get_data()`.  This is a
    /// recorder-side abstraction — no real TVM persistent storage is
    /// touched — but it is sufficient to round-trip the values used
    /// in `cell_ops_test.tolk`.  A `None` value means storage hasn't
    /// been written yet (the recorder still synthesises an empty
    /// `Cell` on read so downstream code doesn't blow up).
    storage_data: Option<Value>,
    /// Set of struct names that participate in a `type X = A | B | C;`
    /// union declaration.  When one of these names appears as a
    /// constructor (`Pending { ... }`, `Active { n: 7 }`), the value
    /// is emitted as `ValueRecord::Variant` with the name as the
    /// discriminator instead of as a plain `ValueRecord::Struct`.
    /// Pre-populated by `parse_variant_constructors` at trace start.
    variant_constructors: std::collections::HashSet<String>,
    /// Verbatim entry-file source text.  Retained so the recorder
    /// can scan for source-level directives (currently only the
    /// `// @recorder:messages ...` multi-message dispatcher hint
    /// consumed by `evaluate_program`).  See
    /// `parse_multi_message_directive` for the parser.
    source_text: Option<String>,
    /// Payload bindings a `match` arm introduced (`Active(n)` binds
    /// `n`) that are not yet on the trace.  They are in scope only
    /// inside the arm, so `step` registers them right after the arm
    /// body's first step; whatever the body never steps through is
    /// dropped when the arm ends.
    pending_arm_bindings: Vec<(String, Value)>,
    /// Type-parameter substitutions of the frames being evaluated,
    /// innermost last: a generic callee called as `max<coin>(...)` runs
    /// with `T -> coin`, so its typed locals (`var winner: T = a;`)
    /// resolve `T` to the instantiated type.
    type_substs: Vec<HashMap<String, String>>,
    /// The declared type of each local of the frames being evaluated,
    /// innermost last: a formal's or a typed binding's declared type
    /// (with the frame's substitution applied), or the type an
    /// untyped binding's first value has (`T?`, `coin`, `address`).
    /// A later assignment to the local is lifted to it, so `x = 5` on
    /// an `int?` local records an `int?`, as the declaration did.
    declared_types: Vec<HashMap<String, String>>,
    /// The contract context installed in TVM's c7 register; `now()`,
    /// `myBalance()`, `myAddress()` and `msgSender()` run the matching
    /// TVM instructions against it.
    context: crate::tvm::ContractContext,
}

impl TolkTracer {
    /// Trace a Tolk program and write CodeTracer output files.
    ///
    /// 1. Parses the source file for function definitions.
    /// 2. Evaluates function bodies starting from `main()` via the real TVM.
    /// 3. Emits Step events at source lines and Value events with variable values.
    /// 4. Writes a CTFS multi-stream `.ct` bundle plus `trace_metadata.json`
    ///    and `trace_paths.json` to `out_dir`.
    ///
    /// The program runs in the recorder's default contract context
    /// ([`crate::tvm::ContractContext::default`]); see
    /// [`TolkTracer::trace_program_with_context`] to choose another.
    pub fn trace_program(source_path: &Path, source_code: &str, out_dir: &Path) -> Result<()> {
        Self::trace_program_with_context(
            source_path,
            source_code,
            out_dir,
            crate::tvm::ContractContext::default(),
        )
    }

    /// [`TolkTracer::trace_program`], with `context` installed in TVM's
    /// c7 register as the contract context the program reads.  A
    /// context that fails [`crate::tvm::ContractContext::validate`] is
    /// refused before anything is written.
    pub fn trace_program_with_context(
        source_path: &Path,
        source_code: &str,
        out_dir: &Path,
        context: crate::tvm::ContractContext,
    ) -> Result<()> {
        context.validate()?;

        // -- 1. Parse the Tolk source.  Cross-file fixtures use
        // `import "<path>";` to pull in helper modules; those are
        // loaded recursively (each imported file is parsed once,
        // tagged with its own source path, and merged into the
        // function pool).  See `imports_test.tolk` for the canonical
        // multi-file fixture.
        let _source_map = SourceMap::from_source(source_path, source_code);
        let mut functions = parse_functions(source_code, source_path);
        let mut already_imported: std::collections::HashSet<PathBuf> =
            std::collections::HashSet::new();
        already_imported.insert(source_path.to_path_buf());
        let mut imported_sources: Vec<String> = Vec::new();
        load_imports_recursive(
            source_path,
            source_code,
            &mut functions,
            &mut already_imported,
            &mut imported_sources,
        );

        eprintln!("Parsed {} functions", functions.len());

        // -- 2. Create the trace writer (CTFS only) --
        let program_str = source_path.to_string_lossy();
        // Collect variant-constructor names from BOTH the entry file
        // and every imported file.  This keeps the
        // `Pending`/`Active`/`Failed` lift to `ValueRecord::Variant`
        // working when the union declaration lives in an imported
        // helper module.
        let mut variant_ctors = parse_variant_constructors(source_code);
        for src in &imported_sources {
            for name in parse_variant_constructors(src) {
                variant_ctors.insert(name);
            }
        }
        let mut tracer = TolkTracer {
            writer: create_trace_writer(&program_str, &[], CTFS_FORMAT),
            type_ids: HashMap::new(),
            storage_data: None,
            variant_constructors: variant_ctors,
            source_text: Some(source_code.to_string()),
            pending_arm_bindings: Vec::new(),
            type_substs: Vec::new(),
            declared_types: Vec::new(),
            context,
        };

        // -- 3. Initialise output files --
        std::fs::create_dir_all(out_dir)
            .with_context(|| format!("cannot create output dir: {}", out_dir.display()))?;

        // CTFS-only writer — events stream lives in `trace.bin`.
        let events_path = out_dir.join("trace.bin");

        TraceWriter::begin_writing_trace_events(&mut *tracer.writer, &events_path)
            .map_err(|e| eyre!("{e}"))?;

        // -- 4. Start the trace --
        TraceWriter::start(&mut *tracer.writer, source_path, Line(1));

        // Register common Tolk types.
        for type_name in &["int", "bool"] {
            let type_id =
                TraceWriter::ensure_type_id(&mut *tracer.writer, TypeKind::Int, type_name);
            tracer.type_ids.insert(type_name.to_string(), type_id);
        }
        // Pre-register the generic structured-value type names used by
        // the literal-emitting paths.  Per-struct-type names (e.g.
        // "Point") are registered lazily in `value_to_record` the
        // first time a literal of that shape lands in the trace.
        let tuple_type_id =
            TraceWriter::ensure_type_id(&mut *tracer.writer, TypeKind::Seq, "Tuple");
        tracer.type_ids.insert("Tuple".to_string(), tuple_type_id);

        // -- 5. Evaluate and emit trace events --
        tracer.evaluate_program(source_path, &functions)?;

        // Surface every `throw <code>` / `assert (<cond>, <code>)`
        // statement in the program as an `EventLogKind::Error`
        // io_event.  Per
        // `metacraft-specs/policies/recorder-test-requirements.md` §2
        // any program-level failure marker (panic / abort / throw /
        // fail / revert / assert) MUST produce an Error io_event
        // carrying the failure reason text.  The recorder today only
        // follows the call chain from `main()` (a separate recorder
        // gap pinned by `test_error_paths_test_via_ct_print_full`),
        // so functions like `failing_compute` / `caught_compute` /
        // `assert_compute` are never reached at runtime — hence the
        // post-execution sweep over all parsed function bodies.
        // Mirrors the precedent in commit 7e5a177 of the cardano
        // recorder for Aiken `fail`.  When the Tolk recorder later
        // gains "execute every reachable throw/assert" support, the
        // inline `Statement::Throw` / `Statement::Assert` arms in
        // `evaluate_function` should emit the event live and this
        // sweep should dedupe against fails already surfaced from
        // the executed path.
        tracer.emit_error_events_for_program(&functions);

        // Close the <toplevel> call that start() opened.
        TraceWriter::register_return(&mut *tracer.writer, NONE_VALUE);

        // -- 6. Finish writing --
        TraceWriter::finish_writing_trace_events(&mut *tracer.writer).map_err(|e| eyre!("{e}"))?;
        tracer
            .writer
            .write_meta_dat("codetracer-ton-recorder")
            .map_err(|e| eyre!("{e}"))?;
        tracer.writer.close().map_err(|e| eyre!("{e}"))?;

        Ok(())
    }

    /// Emit one `EventLogKind::Error` io_event per `throw <code>` /
    /// `assert (<cond>, <code>)` statement found anywhere in the
    /// parsed program.  The metadata tags (`"TolkThrow"` /
    /// `"TolkAssert"`) mirror the conventions established by the
    /// cardano `"AikenFail"` (commit 7e5a177), move `"ABORTED: ..."`
    /// (commit 4041840) and wasm trap-reason audits — the frontend
    /// can route on them to distinguish source-level Tolk failures
    /// from generic TVM runtime exceptions (which carry
    /// `"tvm_exception"`).
    ///
    /// LIMITATION: this is a *static sweep*, not a runtime trigger.
    /// It emits one Error io_event per syntactically-present
    /// `throw`/`assert` whether or not the containing function is
    /// actually reachable from `main()`.  The error_paths_test.tolk
    /// fixture has exactly one `throw` and one `assert` in unreached
    /// functions, so the sweep is the only way to surface them
    /// without first fixing the orthogonal recorder gap that drops
    /// every function not transitively called from `main()`.  When
    /// that gap is fixed, the inline arms in `evaluate_function`
    /// should emit live and this sweep should dedupe.
    fn emit_error_events_for_program(&mut self, functions: &[FunctionDef]) {
        for func in functions {
            for stmt in &func.body {
                match stmt {
                    Statement::Throw { code, .. } => {
                        let message = format!("throw {code}");
                        TraceWriter::register_special_event(
                            &mut *self.writer,
                            EventLogKind::Error,
                            "TolkThrow",
                            &message,
                        );
                    }
                    Statement::Assert { code, .. } => {
                        let message = format!("assert: code {code}");
                        TraceWriter::register_special_event(
                            &mut *self.writer,
                            EventLogKind::Error,
                            "TolkAssert",
                            &message,
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    /// Evaluate the program starting from its entry point.
    ///
    /// Tolk's actual on-chain entry points are
    /// `onInternalMessage(...)` (called when the contract receives an
    /// internal message from another contract) and
    /// `onExternalMessage(...)` (called when the contract receives an
    /// external message from outside the chain).  Real-world contracts
    /// don't declare a `main()` — the TVM invokes whichever hook is
    /// appropriate for the incoming message.  The legacy hand-rolled
    /// fixtures here still use `main()` as a synthetic dispatch point,
    /// so we keep that resolver and only fall back to the TON
    /// entry-point hooks when no `main` is declared.  When BOTH
    /// hooks are present we evaluate them in the canonical order
    /// (internal-before-external) so the trace shape is deterministic.
    fn evaluate_program(&mut self, source_path: &Path, functions: &[FunctionDef]) -> Result<()> {
        // Build a function lookup table.
        let func_map: HashMap<String, &FunctionDef> =
            functions.iter().map(|f| (f.name.clone(), f)).collect();

        let mut env: HashMap<String, Value> = HashMap::new();

        // Preferred entry: `main()`, used by the legacy linear
        // fixtures.  Merged into <toplevel> (is_entry_point=true) so
        // its body runs at depth 0 — see the comment in the original
        // arm for the navigation rationale.
        if let Some(main_fn) = func_map.get("main") {
            self.evaluate_function(source_path, main_fn, &func_map, &mut env, true, &[], &[])?;
            return Ok(());
        }

        // No main() declared: fall back to TON's actual entry points.
        // Tolk contracts may declare either or both of these hooks;
        // we drive each one in canonical order with the arguments TVM
        // would pass it (see `synthesize_entry_args`) so the body executes
        // and surfaces step + var events.
        let entry_names = ["onInternalMessage", "onExternalMessage"];
        let present: Vec<&str> = entry_names
            .iter()
            .copied()
            .filter(|n| func_map.contains_key(*n))
            .collect();

        if present.is_empty() {
            return Err(eyre!(
                "no entry point found in Tolk program: declare \
                 `main()`, `onInternalMessage(...)`, or \
                 `onExternalMessage(...)`"
            ));
        }

        // What TVM hands a message hook comes from the contract context
        // in c7, read the way the program's own primitives read it: the
        // contract's balance (`myBalance()`), the message's value, its
        // sender (`msgSender()`) and its destination, the contract
        // itself (`myAddress()`).
        let balance = self.read_context_int(ContextParam::Balance)?;
        let msg_value = self.read_context_int(ContextParam::MsgValue)?;
        let read_address =
            |param: ContextParam, name: &str| match self.context.read(param)?.as_slice() {
                [workchain, hash] => Ok((*workchain, *hash)),
                other => Err(eyre!("{name}(): unexpected TVM stack {other:?}")),
            };
        let sender = read_address(ContextParam::Sender, "msgSender")?;
        let address = read_address(ContextParam::MyAddress, "myAddress")?;

        for name in present.iter() {
            let entry_fn = func_map.get(*name).expect("present-filter");
            // An external message carries no value.
            let message = HookMessage {
                balance,
                value: if *name == "onExternalMessage" {
                    0
                } else {
                    msg_value
                },
                sender,
                address,
            };
            // A TON entry hook is the transaction's real entry function,
            // so each invocation opens its own frame directly under the
            // writer's `<toplevel>` root: a call_entry carrying the
            // synthesised message arguments and a call_exit carrying the
            // hook's return value.  Unlike the legacy synthetic
            // `main()`, whose body is absorbed into `<toplevel>`, no hook
            // invocation is merged into the root, so the first message
            // has the same frame shape as every later one.
            //
            // Multi-message dispatcher: opt-in via a source-level
            // `// @recorder:messages 1 2 3` directive.  When present
            // (and only on the `onInternalMessage` arm), the recorder
            // re-invokes the handler once per op_code, threading each
            // op_code into the synthesised `msgBody: slice` payload
            // so the body's `msgBody.loadInt(32)` dispatch routes
            // through a different branch on each call: one frame, and
            // so one trace segment, per op_code.  Without the directive
            // (the common case) the handler runs once with the default
            // synthetic args.
            let op_codes: Vec<Option<i64>> = match (
                *name,
                parse_multi_message_directive(self.source_text.as_deref()),
            ) {
                ("onInternalMessage", Some(codes)) if !codes.is_empty() => {
                    codes.into_iter().map(Some).collect()
                }
                _ => vec![None],
            };
            for op in op_codes {
                // Each formal takes the value TVM passes in its stack
                // slot (see `synthesize_entry_args`), with the
                // per-message op_code as the body's first item.
                let args = synthesize_entry_args(&entry_fn.params, &message, op);
                self.evaluate_function(
                    source_path,
                    entry_fn,
                    &func_map,
                    &mut env,
                    false,
                    &args,
                    &[],
                )?;
            }
        }

        Ok(())
    }

    /// A type as the innermost frame sees it: its type parameters
    /// replaced by the frame's instantiation (`T` → `coin` inside
    /// `max_or_zero<coin>`).
    fn resolve_type(&self, ty: &str) -> String {
        match self.type_substs.last() {
            Some(subst) => substitute_type(ty, subst),
            None => ty.trim().to_string(),
        }
    }

    /// A call's explicit type arguments, resolved in the calling frame,
    /// so a generic function passing its own `T` on (`max<T>(a, 0)`)
    /// instantiates the callee with the type `T` stands for.
    fn resolved_call_type_args(&self, expr: &str) -> Vec<String> {
        call_type_args(expr)
            .iter()
            .map(|t| self.resolve_type(t))
            .collect()
    }

    /// Read a context value that is a single integer (`Now`,
    /// `Balance`, `MsgValue`) from c7 on TVM.
    fn read_context_int(&self, param: ContextParam) -> Result<i64> {
        match self.context.read(param)?.as_slice() {
            [value] => Ok(*value),
            other => Err(eyre!("{param:?}: unexpected TVM stack {other:?}")),
        }
    }

    /// The `ValueRecord` a binding (or a later assignment to it)
    /// records for `val`: an `Int` takes the type id of the binding's
    /// declared type when that name is registered (an alias such as
    /// `type Coins = int` registers none, so it records as `int`);
    /// every other value records as `value_to_record` gives it.
    fn binding_record(&mut self, declared: Option<&str>, val: &Value) -> ValueRecord {
        match val {
            Value::Int(i) => {
                let type_id = declared
                    .and_then(|n| self.type_ids.get(n).copied())
                    .unwrap_or_else(|| self.type_ids.get("int").copied().unwrap());
                ValueRecord::Int { i: *i, type_id }
            }
            _ => self.value_to_record(val),
        }
    }

    /// Convert a structured `Value` to its on-trace `ValueRecord`
    /// shape and register the necessary type ids on first use.
    ///
    /// `Int` → `ValueRecord::Int { type_id: type_ids["int"] }`.
    /// `Tuple` → `ValueRecord::Tuple { type_id: type_ids["Tuple"] }`.
    /// `Struct { type_name }` → `ValueRecord::Struct { type_id: type_ids[type_name] }`,
    ///   lazily registering `type_name` as `TypeKind::Struct` the first
    ///   time it's seen.  Field names are dropped at the
    ///   `ValueRecord::Struct` boundary (the wire format only carries
    ///   `field_values: Vec<ValueRecord>`); the per-type
    ///   `TypeSpecificInfo::Struct { fields }` registration that
    ///   carries the names is handled inside the Nim writer.
    fn value_to_record(&mut self, val: &Value) -> ValueRecord {
        match val {
            Value::Int(i) => {
                let type_id = self.type_ids.get("int").copied().unwrap_or(TypeId(0));
                ValueRecord::Int { i: *i, type_id }
            }
            Value::Tuple(elements) => {
                let elements: Vec<ValueRecord> =
                    elements.iter().map(|v| self.value_to_record(v)).collect();
                let type_id = self.type_ids.get("Tuple").copied().unwrap_or(TypeId(0));
                ValueRecord::Tuple { elements, type_id }
            }
            Value::TvmTuple(elements) => {
                let elements: Vec<ValueRecord> =
                    elements.iter().map(|v| self.value_to_record(v)).collect();
                let type_id = match self.type_ids.get("tuple") {
                    Some(id) => *id,
                    None => {
                        let id =
                            TraceWriter::ensure_type_id(&mut *self.writer, TypeKind::Seq, "tuple");
                        self.type_ids.insert("tuple".to_string(), id);
                        id
                    }
                };
                ValueRecord::Sequence {
                    elements,
                    is_slice: false,
                    type_id,
                }
            }
            Value::Struct { type_name, fields } => {
                let field_values: Vec<ValueRecord> = fields
                    .iter()
                    .map(|(_n, v)| self.value_to_record(v))
                    .collect();
                let type_id = if let Some(id) = self.type_ids.get(type_name).copied() {
                    id
                } else {
                    let id =
                        TraceWriter::ensure_type_id(&mut *self.writer, TypeKind::Struct, type_name);
                    self.type_ids.insert(type_name.clone(), id);
                    id
                };
                // If `type_name` was registered as a variant
                // constructor (via a `type X = A | B | C;` union
                // declaration scanned at trace start), wrap the
                // struct contents in a `ValueRecord::Variant` whose
                // discriminator carries the constructor name.  The
                // contents `Struct { ... }` round-trips the field
                // tuple unchanged so the downstream consumer sees
                // both the variant tag AND the per-constructor data.
                let struct_record = ValueRecord::Struct {
                    field_values,
                    type_id,
                };
                if self
                    .variant_constructors
                    .contains(strip_generic_args(type_name))
                {
                    ValueRecord::Variant {
                        discriminator: type_name.clone(),
                        contents: Box::new(struct_record),
                        type_id,
                    }
                } else {
                    struct_record
                }
            }
            // `null` / `T?`: a nullable is a two-case union, so it
            // surfaces as `ValueRecord::Variant` under the type `T?`
            // (`TypeKind::Variant`), its discriminator naming the case:
            // `"int"` with the Int as contents, or `"null"` with a
            // `None` of type `null` as contents.  A bare `null` that
            // never met a declared type is just that `None`.
            Value::Null => {
                let type_id = self.ensure_type_id_of_kind(TypeKind::None, "null");
                ValueRecord::None { type_id }
            }
            // Never stored (see `Value::Missing`); should one reach the
            // trace, it says so rather than passing for a value.
            Value::Missing => {
                let type_id = self.ensure_type_id_of_kind(TypeKind::None, "null");
                ValueRecord::Error {
                    msg: "no value: the expression raised a TVM exception".to_string(),
                    type_id,
                }
            }
            Value::Nullable { inner, value } => {
                let type_id = self.ensure_type_id_of_kind(TypeKind::Variant, &format!("{inner}?"));
                let (discriminator, contents) = match value {
                    Some(v) => (inner.clone(), self.value_to_record(v)),
                    None => ("null".to_string(), self.value_to_record(&Value::Null)),
                };
                ValueRecord::Variant {
                    discriminator,
                    contents: Box::new(contents),
                    type_id,
                }
            }
            // TON Builder / Cell / Slice surface as `ValueRecord::Raw`
            // with a human-readable payload summary.  Each of the
            // three names is registered lazily as `TypeKind::Raw` so
            // the trace carries a stable `type_id` per shape and the
            // ct-print decode produces `kind: "Raw"` rows that the
            // strict test in `tests/test_tracer.rs` asserts on.  We
            // keep the payload surface minimal (the ordered int list
            // round-tripped through `storeInt` / `loadInt`) — the
            // recorder doesn't model the bit-level cell wire format,
            // but the int round-trip is what `cell_ops_test.tolk`
            // exercises and the only payload downstream tools render
            // today.
            Value::Builder(data) => {
                let type_id = self.ensure_raw_type_id("TolkBuilder");
                ValueRecord::Raw {
                    r: format_cell("Builder", data),
                    type_id,
                }
            }
            Value::Cell(data) => {
                let type_id = self.ensure_raw_type_id("TolkCell");
                ValueRecord::Raw {
                    r: format_cell("Cell", data),
                    type_id,
                }
            }
            Value::Slice { data, pos, ref_pos } => {
                let type_id = self.ensure_raw_type_id("TolkSlice");
                let mut text = format_cell("Slice", data);
                text.push_str(&format!(" @{pos}/r{ref_pos}"));
                ValueRecord::Raw { r: text, type_id }
            }
            // Tolk's `coin` domain type — surfaces as a tagged Int.
            // The integer value flows through unchanged; what changes
            // vs the plain `Int` arm is the `type_id`, which resolves
            // to the lazily-registered `coin` slot (`TypeKind::Int`,
            // separate type_id) so downstream consumers can route on
            // the type before formatting the value as nanoton / TON.
            Value::Coin(i) => {
                let type_id = self.ensure_int_alias_type_id("coin");
                ValueRecord::Int { i: *i, type_id }
            }
            // Tolk's `address` domain type — surfaces as a structured
            // `ValueRecord::Struct` with two fields (`workchain: int`,
            // `hash: int`).  The struct type registers lazily under
            // the canonical name `TolkAddress`; field values use the
            // generic `int` type_id so they decode as plain integers
            // on the consumer side.
            Value::Address { workchain, hash } => {
                let type_id = if let Some(id) = self.type_ids.get("TolkAddress").copied() {
                    id
                } else {
                    let id = TraceWriter::ensure_type_id(
                        &mut *self.writer,
                        TypeKind::Struct,
                        "TolkAddress",
                    );
                    self.type_ids.insert("TolkAddress".to_string(), id);
                    id
                };
                let int_type_id = self.type_ids.get("int").copied().unwrap_or(TypeId(0));
                let field_values = vec![
                    ValueRecord::Int {
                        i: *workchain,
                        type_id: int_type_id,
                    },
                    ValueRecord::Int {
                        i: *hash,
                        type_id: int_type_id,
                    },
                ];
                ValueRecord::Struct {
                    field_values,
                    type_id,
                }
            }
            Value::SliceLit { encoding, bytes } => {
                // Source-level literal slices register under their
                // encoding-specific type name so the trace's `type_id`
                // is stable per flavour and a downstream consumer can
                // route on the type before even looking at the
                // payload string.  The payload string is rendered as
                // `Slice<text> "abc"` (text) or `Slice<hex> 0x"abcd"`
                // (hex) — both shapes round-trip the original source
                // form so the test corpus pins them exactly.
                let (type_name, payload_text) = match encoding {
                    SliceEncoding::Text => {
                        let body = String::from_utf8(bytes.clone()).unwrap_or_else(|_| {
                            // Fall back to a byte-oriented dump if
                            // the literal isn't valid UTF-8 (Tolk
                            // does allow `"\\xNN"` escapes that
                            // could break this; we don't see any
                            // in the current fixtures).
                            bytes
                                .iter()
                                .map(|b| format!("{:02x}", b))
                                .collect::<String>()
                        });
                        ("TolkSliceText", format!("Slice<text> \"{body}\""))
                    }
                    SliceEncoding::Hex => {
                        let nibbles: String = bytes.iter().map(|b| format!("{:02x}", b)).collect();
                        ("TolkSliceHex", format!("Slice<hex> 0x\"{nibbles}\""))
                    }
                };
                let type_id = self.ensure_raw_type_id(type_name);
                ValueRecord::Raw {
                    r: payload_text,
                    type_id,
                }
            }
        }
    }

    /// Lazily register a type of `kind` under `name` and return its
    /// TypeId.
    fn ensure_type_id_of_kind(&mut self, kind: TypeKind, name: &str) -> TypeId {
        if let Some(id) = self.type_ids.get(name).copied() {
            return id;
        }
        let id = TraceWriter::ensure_type_id(&mut *self.writer, kind, name);
        self.type_ids.insert(name.to_string(), id);
        id
    }

    /// Lazily register a `TypeKind::Raw` type for the given Tolk-
    /// specific opaque name (`TolkBuilder`, `TolkCell`, `TolkSlice`)
    /// and return the registered TypeId.
    fn ensure_raw_type_id(&mut self, name: &str) -> TypeId {
        if let Some(id) = self.type_ids.get(name).copied() {
            return id;
        }
        let id = TraceWriter::ensure_type_id(&mut *self.writer, TypeKind::Raw, name);
        self.type_ids.insert(name.to_string(), id);
        id
    }

    /// Lazily register a `TypeKind::Int` slot under a Tolk-specific
    /// alias name (`coin`, etc.) and return the registered TypeId.
    /// Distinct from `ensure_raw_type_id` because the underlying
    /// `TypeKind` differs — alias types carry the same wire shape as
    /// plain `int` but a different `type_id`, so consumers can route
    /// on the type before formatting the value.
    fn ensure_int_alias_type_id(&mut self, name: &str) -> TypeId {
        if let Some(id) = self.type_ids.get(name).copied() {
            return id;
        }
        let id = TraceWriter::ensure_type_id(&mut *self.writer, TypeKind::Int, name);
        self.type_ids.insert(name.to_string(), id);
        id
    }

    /// Evaluate a single function, emitting trace events.
    /// Returns the function's return value if any.
    ///
    /// When `is_entry_point` is true, the Call/Return events for this function
    /// are suppressed — its body is evaluated directly at the caller's depth
    /// (merged into `<toplevel>`).  Only the legacy synthetic `main()` is
    /// run this way; TON entry hooks open their own frame.
    ///
    /// `args` carries the resolved `Value`s for the function's formal
    /// parameters (in source order).  They are bound into the callee's
    /// local env BEFORE the body executes, so the body can reference
    /// each parameter by name.  Mirrors the cardano `a393608` arg-
    /// passing pattern.  Extra args (more than `func.params.len()`)
    /// are ignored; missing args leave the corresponding param unbound
    /// (the body falls through any reference to that name as an
    /// unknown identifier rather than panicking).
    ///
    /// `type_args` are the call site's explicit type arguments
    /// (`max<coin>(...)` → `["coin"]`).  They substitute for the
    /// callee's type parameters, so a generic function runs
    /// monomorphised: each actual is lifted to its formal's declared
    /// (substituted) type the same way a typed `var` binding lifts its
    /// value (`lift_to_declared_type`), and the body's typed locals
    /// resolve `T` to the instantiated type.
    #[allow(clippy::too_many_arguments)]
    fn evaluate_function(
        &mut self,
        _caller_source_path: &Path,
        func: &FunctionDef,
        func_map: &HashMap<String, &FunctionDef>,
        _parent_env: &mut HashMap<String, Value>,
        is_entry_point: bool,
        args: &[Value],
        type_args: &[String],
    ) -> Result<Option<Value>> {
        // Per-function source path: cross-file fixtures
        // (`import "helpers.tolk";`) tag each `FunctionDef` with the
        // file it was parsed from, so step events emitted from the
        // imported helper land under the correct source path on the
        // frontend.  Pre-this-fixture every step inherited the entry
        // file's path regardless of where the function actually
        // lived; see `imports_test.tolk` for the canonical fixture.
        let source_path: &Path = func.source_path.as_path();
        let type_subst: HashMap<String, String> = func
            .type_params
            .iter()
            .cloned()
            .zip(type_args.iter().cloned())
            .collect();
        let args: Vec<Value> = args
            .iter()
            .enumerate()
            .map(|(idx, v)| match func.params.get(idx) {
                Some((_, ty)) => {
                    lift_to_declared_type(&substitute_type(ty, &type_subst), v.clone())
                }
                None => v.clone(),
            })
            .collect();
        let args = args.as_slice();
        // Register function metadata (for function list / calltrace).
        let fn_id = TraceWriter::ensure_function_id(
            &mut *self.writer,
            &func.name,
            source_path,
            Line(func.line as i64),
        );
        // Only emit Call event for non-entry-point functions. The entry point
        // (`main()`) is merged into <toplevel> to keep its body at depth 0.
        if !is_entry_point {
            // Stage canonical Call args via writer.arg(name, value).
            //
            // The Tolk source carries a formal parameter list per
            // function (`fun foo(a: int, b: int): int`).  Now that
            // `parse_call_with_args` threads the resolved actuals
            // through to the callee (see `eval_expr_to_value` /
            // `eval_expr`), we surface each one as a real
            // `ValueRecord` instead of the historical `NONE_VALUE`
            // placeholder.  Formals without a matching actual still
            // surface as `NONE_VALUE` so the calltrace row remains
            // present (matches the "best-effort, never panic"
            // discipline used elsewhere in the recorder).
            for (idx, (param_name, _param_type)) in func.params.iter().enumerate() {
                let arg_value = match args.get(idx) {
                    Some(v) => self.value_to_record(v),
                    None => NONE_VALUE,
                };
                let _ = TraceWriter::arg(&mut *self.writer, param_name, arg_value);
            }
            TraceWriter::register_call(&mut *self.writer, fn_id, vec![]);
        }

        // Local variable environment for this function.
        let mut env: HashMap<String, Value> = HashMap::new();
        // Bind formal params to actual arg values.  Zip on shorter so
        // calls with too-few actuals still produce a (degraded but
        // consistent) trace rather than panicking.  This is the
        // recorder-side counterpart to the cardano `a393608` pattern.
        for ((param_name, _param_type), arg_val) in func.params.iter().zip(args.iter()) {
            env.insert(param_name.clone(), arg_val.clone());
        }
        // Symbolic stack tracker: mirrors TVM execution to reconstruct
        // source-level variable names from stack positions.  Currently
        // only consulted by the int-arithmetic path — control-flow
        // arms don't update it because the historical bookkeeping was
        // only meaningful for the linear var-binding stream.
        let mut sym_stack = StackTracker::new();

        let formal_types: HashMap<String, String> = func
            .params
            .iter()
            .map(|(name, ty)| (name.clone(), substitute_type(ty, &type_subst)))
            .collect();
        self.type_substs.push(type_subst);
        self.declared_types.push(formal_types);
        let exit = self.execute_block(source_path, &func.body, func_map, &mut env, &mut sym_stack);
        self.declared_types.pop();
        let type_subst = self.type_substs.pop().unwrap_or_default();
        let exit = exit?;
        let return_value = match exit {
            BlockExit::Returned(v) => v,
            _ => None,
        };
        // A returned value takes the function's declared return type
        // (`fun bonus_for(...): int?` returns `30` as a non-null `int?`).
        let return_value = return_value.map(|v| match &func.return_type {
            Some(rt) => lift_to_declared_type(&substitute_type(rt, &type_subst), v),
            None => v,
        });

        // Emit Return event (skip for entry point — its steps live under
        // <toplevel> which is closed separately).
        if !is_entry_point {
            match &return_value {
                Some(val) => {
                    let value = self.value_to_record(val);
                    TraceWriter::register_return(&mut *self.writer, value);
                }
                None => {
                    TraceWriter::register_return(&mut *self.writer, NONE_VALUE);
                }
            }
        }

        Ok(return_value)
    }

    /// Evaluate an expression in the current environment.
    /// Handles function calls, literals, variable references, and binary ops.
    /// All arithmetic is performed by the real TVM via `tycho-vm`.
    ///
    /// This is the int-only fallback path; structured shapes (tuple /
    /// struct literals, field accesses) are intercepted in
    /// `eval_expr_to_value` BEFORE reaching here.  Field accesses that
    /// resolve to scalar Ints are pre-substituted by
    /// `resolve_field_accesses` so the TVM compiler (which only knows
    /// about identifiers and integer literals) sees an int-only
    /// expression.
    fn eval_expr(
        &mut self,
        expr: &str,
        env: &mut HashMap<String, Value>,
        source_path: &Path,
        func_map: &HashMap<String, &FunctionDef>,
    ) -> Result<Option<i64>> {
        // Strip the value-level `as <T>` suffix — see the matching
        // comment in `eval_expr_to_value`.
        let stripped_owned = strip_as_casts(expr);
        let expr = stripped_owned.trim();

        if expr.is_empty() {
            return Ok(None);
        }

        // Field-access pre-pass: rewrite every `<ident>.<field>`
        // (where `<ident>` is bound in `env` to a `Value::Struct` or
        // `Value::Tuple`) to the resolved scalar literal, so the
        // downstream TVM compiler sees an int-only expression.
        // Without this, `p.x * p.x + p.y * p.y` would be unresolvable
        // — `parse_expr` doesn't understand dotted names — and
        // `point_distance_sq` would silently return `None`.
        let resolved = resolve_field_accesses(expr, env);
        let expr_str: &str = &resolved;

        // Check for function call: `<name>(<args>)` — zero-or-more
        // args.  Each actual is evaluated in the caller's env BEFORE
        // recursing into the callee, mirroring the cardano `a393608`
        // arg-passing pattern.  An actual that fails to evaluate
        // aborts the call (the body falls through to the TVM compile
        // path so callees referencing the param surface as unknown
        // identifiers — same best-effort discipline used everywhere
        // else in the recorder).
        if let Some((call_name, arg_exprs)) = parse_call_with_args(expr_str) {
            if let Some(callee) = func_map.get(call_name) {
                let callee = (*callee).clone();
                let mut arg_vals: Vec<Value> = Vec::with_capacity(arg_exprs.len());
                let mut all_args_ok = true;
                for arg_expr in &arg_exprs {
                    match self.eval_expr_to_value(arg_expr, env, source_path, func_map)? {
                        Some(v) => arg_vals.push(v),
                        None => {
                            all_args_ok = false;
                            break;
                        }
                    }
                }
                if all_args_ok {
                    let mut dummy_env: HashMap<String, Value> = HashMap::new();
                    let type_args = self.resolved_call_type_args(expr_str);
                    let result = self.evaluate_function(
                        source_path,
                        &callee,
                        func_map,
                        &mut dummy_env,
                        false,
                        &arg_vals,
                        &type_args,
                    )?;
                    // Only Int return values feed back into the TVM
                    // arithmetic pipeline; structured returns surface
                    // via `eval_expr_to_value` directly.
                    return Ok(result.and_then(|v| v.as_i64()));
                }
            }
        }

        // Calls written inside arithmetic or a comparison
        // (`t.size() + 1`, `twice(3) + twice(4)`, `cs.loadInt(8) * 10 +
        // cs.loadInt(8)`) run first, left to right as TVM runs them,
        // each through the resolver like a call written alone; the
        // integer each returns takes its place.  A call that yields no
        // integer leaves the whole expression without a value.
        let Some(substituted) =
            self.substitute_nested_calls(expr_str, env, source_path, func_map)?
        else {
            return Ok(None);
        };
        let expr_str: &str = &substituted;

        // Build the int-only sub-env that `tvm_eval_expr_checked`
        // expects, projecting structured `Value`s through `as_i64`
        // (which returns `None` for non-`Int` shapes — they're
        // simply absent from the TVM substitution map, matching the
        // behaviour of any other unknown identifier).
        let int_env = value_env_to_i64_map(env);

        // Evaluate via real TVM execution.  Use the checked variant
        // so we can route TVM execution failures (overflow, gas
        // exhaustion, divide-by-zero, etc.) through the structured
        // event channel instead of dropping them silently.
        match crate::tvm::tvm_eval_expr_checked(expr_str, &int_env) {
            Ok(value) => Ok(value),
            Err(err) => {
                let message = format!("{err}");
                eprintln!("TVM execution error in '{expr_str}': {message}");
                TraceWriter::register_special_event(
                    &mut *self.writer,
                    EventLogKind::Error,
                    "tvm_exception",
                    &message,
                );
                // Treat as missing-value for downstream evaluation;
                // the partial trace continues to finalise cleanly
                // (matches Miden 1.56's "capture and break" pattern).
                Ok(None)
            }
        }
    }

    /// `expr` with each call written inside it (see `nested_call_spans`)
    /// replaced by the integer it returns, the calls run left to right
    /// as TVM runs them.  A bracketed group holding `&&`, `||`, `!` or
    /// `?:` is one such span, which evaluates lazily (`eval_lazy`), so a
    /// call it does not reach never runs.  `expr` comes back unchanged
    /// when it makes no such call, or is itself one call (which the
    /// resolver has already tried).  `None` when a call yields no
    /// integer: no value, or one of another kind.
    fn substitute_nested_calls(
        &mut self,
        expr: &str,
        env: &mut HashMap<String, Value>,
        source_path: &Path,
        func_map: &HashMap<String, &FunctionDef>,
    ) -> Result<Option<String>> {
        let spans = nested_call_spans(expr);
        if spans
            .iter()
            .any(|span| expr[span.clone()].trim() == expr.trim())
        {
            return Ok(Some(expr.to_string()));
        }
        let mut out = String::with_capacity(expr.len());
        let mut done = 0;
        for span in spans {
            let call = &expr[span.clone()];
            let Some(n) = self
                .eval_expr_to_value(call, env, source_path, func_map)?
                .and_then(|value| value.as_i64())
            else {
                return Ok(None);
            };
            out.push_str(&expr[done..span.start]);
            if n < 0 {
                out.push_str(&format!("({n})"));
            } else {
                out.push_str(&n.to_string());
            }
            done = span.end;
        }
        out.push_str(&expr[done..]);
        Ok(Some(out))
    }

    /// Evaluate a lazily evaluated operator (see `split_lazy_operator`)
    /// as Tolk does: the condition or left operand first, then only the
    /// operand the result depends on, so a call in an operand it does not
    /// reach never runs.  A truth value is 1 or 0, as a comparison's is.
    /// An operand with no integer value leaves the result without one,
    /// and nothing after it runs.
    fn eval_lazy(
        &mut self,
        op: LazyOp<'_>,
        env: &mut HashMap<String, Value>,
        source_path: &Path,
        func_map: &HashMap<String, &FunctionDef>,
    ) -> Result<Option<Value>> {
        let truth_value = |holds: bool| Some(Value::Int(i64::from(holds)));
        Ok(match op {
            LazyOp::Conditional {
                cond,
                then,
                otherwise,
            } => match self.eval_truth(cond, env, source_path, func_map)? {
                Some(true) => self.eval_expr_to_value(then, env, source_path, func_map)?,
                Some(false) => self.eval_expr_to_value(otherwise, env, source_path, func_map)?,
                None => None,
            },
            LazyOp::Or(lhs, rhs) => match self.eval_truth(lhs, env, source_path, func_map)? {
                Some(true) => truth_value(true),
                Some(false) => self
                    .eval_truth(rhs, env, source_path, func_map)?
                    .and_then(truth_value),
                None => None,
            },
            LazyOp::And(lhs, rhs) => match self.eval_truth(lhs, env, source_path, func_map)? {
                Some(false) => truth_value(false),
                Some(true) => self
                    .eval_truth(rhs, env, source_path, func_map)?
                    .and_then(truth_value),
                None => None,
            },
            LazyOp::Not(operand) => self
                .eval_truth(operand, env, source_path, func_map)?
                .and_then(|holds| truth_value(!holds)),
        })
    }

    /// Evaluate a `match` expression (see `parse_match_expression`) as
    /// Tolk does: the scrutinee once, then the value of the first arm
    /// whose pattern fits it, so a call or a load in any other arm never
    /// runs.  A pattern is `else`, `null`, a type (a struct's, or the
    /// `T` of a `T?` that holds a value) or a value compared with an
    /// integer scrutinee.  A struct's pattern may bind its first field,
    /// as a `match` statement's does (`Active(n) => n`); the name holds
    /// it while the arm's value is evaluated, and no longer.  `None` when
    /// no arm fits, or when a pattern cannot be decided; then no arm runs.
    fn eval_match_expression(
        &mut self,
        scrutinee: &str,
        arms: &[(&str, &str)],
        env: &mut HashMap<String, Value>,
        source_path: &Path,
        func_map: &HashMap<String, &FunctionDef>,
    ) -> Result<Option<Value>> {
        let Some(subject) = self.eval_expr_to_value(scrutinee, env, source_path, func_map)? else {
            return Ok(None);
        };
        let payload = match &subject {
            Value::Nullable {
                value: Some(held), ..
            } => held.as_ref(),
            subject => subject,
        };
        let payload = match payload {
            Value::Struct { fields, .. } => fields.first().map(|(_, field)| field.clone()),
            _ => None,
        };
        for &(pattern, value) in arms {
            let (pattern, binder) = if payload.is_some() {
                split_payload_pattern(pattern)
            } else {
                (pattern, None)
            };
            let fits = match (pattern, &subject) {
                ("else", _) => Some(true),
                ("null", subject) => Some(matches!(
                    subject,
                    Value::Null | Value::Nullable { value: None, .. }
                )),
                (_, Value::Null | Value::Nullable { value: None, .. }) => Some(false),
                (_, Value::Struct { type_name, .. }) => {
                    Some(strip_generic_args(type_name) == strip_generic_args(pattern))
                }
                (
                    _,
                    Value::Nullable {
                        inner,
                        value: Some(held),
                    },
                ) => {
                    let held_type = match held.as_ref() {
                        Value::Struct { type_name, .. } => type_name.as_str(),
                        _ => inner.as_str(),
                    };
                    Some(strip_generic_args(pattern) == strip_generic_args(held_type))
                }
                (_, subject) => {
                    let wanted = self
                        .eval_expr_to_value(pattern, env, source_path, func_map)?
                        .and_then(|value| value.as_i64());
                    wanted.zip(subject.as_i64()).map(|(want, got)| want == got)
                }
            };
            match fits {
                Some(true) => {
                    let Some((binder, field)) = binder.zip(payload.clone()) else {
                        return self.eval_expr_to_value(value, env, source_path, func_map);
                    };
                    let shadowed = env.insert(binder.to_string(), field);
                    let result = self.eval_expr_to_value(value, env, source_path, func_map);
                    match shadowed {
                        Some(previous) => env.insert(binder.to_string(), previous),
                        None => env.remove(binder),
                    };
                    return result;
                }
                Some(false) => {}
                None => return Ok(None),
            }
        }
        Ok(None)
    }

    /// Whether `expr` holds: its integer value is not zero.  `None` when
    /// it has no integer value.
    fn eval_truth(
        &mut self,
        expr: &str,
        env: &mut HashMap<String, Value>,
        source_path: &Path,
        func_map: &HashMap<String, &FunctionDef>,
    ) -> Result<Option<bool>> {
        Ok(self
            .eval_expr_to_value(expr, env, source_path, func_map)?
            .and_then(|value| value.as_i64())
            .map(|n| n != 0))
    }

    /// Evaluate a Tolk expression to a `Value`, supporting both
    /// structured shapes (tuple / struct literals, field accesses,
    /// calls returning structured values) and the existing int-only
    /// TVM arithmetic pipeline.
    ///
    /// Resolution order (first match wins):
    /// 1. Struct literal `Type { f: v, g: w }` → `Value::Struct { ... }`.
    /// 2. Tuple literal `(a, b[, c...])` (paren-wrapped, 2+ comma-
    ///    separated elements) → `Value::Tuple(...)`.
    /// 3. Bare variable reference — read from `env` (preserves
    ///    structured shape, no TVM round-trip).
    /// 4. Field access `<lhs>.<field>` — `Value::Struct` (named
    ///    field) or `Value::Tuple` (numeric index) projection.
    /// 5. Function call `f()` — recurse into `evaluate_function`,
    ///    return the callee's `Value` result.
    /// 6. Fallback — delegate to `eval_expr` (the int-only TVM
    ///    arithmetic pipeline) and lift the `i64` result back into
    ///    a `Value::Int`.
    fn eval_expr_to_value(
        &mut self,
        expr: &str,
        env: &mut HashMap<String, Value>,
        source_path: &Path,
        func_map: &HashMap<String, &FunctionDef>,
    ) -> Result<Option<Value>> {
        // Strip Tolk's value-level `as <T>` cast suffix at the top
        // level — Tolk treats it as a no-op at the value level (the
        // alias `type Coins = int;` doesn't introduce a new wire
        // shape, just a friendlier source-level name), so we recover
        // the bare expression for the downstream evaluator.  See
        // `type_aliases_casting_test.tolk` for the canonical fixture.
        let stripped_owned = strip_as_casts(expr);
        let expr = stripped_owned.trim();
        if expr.is_empty() {
            return Ok(None);
        }
        // `(e)` is `e`.
        if let Some(inner) = strip_enclosing_parens(expr) {
            return self.eval_expr_to_value(inner, env, source_path, func_map);
        }

        // 0a. String slice literals — Tolk's `"abc"` (UTF-8 text) and
        // `0x"abcd"` (hex bytes).  Both lift to `Value::SliceLit`
        // with the encoding tag preserved so the resulting
        // `ValueRecord::Raw` payload renders distinctly per flavour
        // (see `value_to_record`).  Recognised before the call /
        // struct / tuple arms because the literal text starts with a
        // `"` (or `0x"`) which none of those arms accept anyway, but
        // the explicit arm makes the resolution order obvious.
        if let Some(lit) = parse_slice_literal(expr) {
            return Ok(Some(lit));
        }
        if expr == "null" {
            return Ok(Some(Value::Null));
        }
        // `c ? a : b`, `a || b`, `a && b`, `!a`: evaluated lazily, before
        // anything splits the expression at an operator they bind looser
        // than (see `eval_lazy`).
        if let Some(op) = split_lazy_operator(expr) {
            return self.eval_lazy(op, env, source_path, func_map);
        }
        // `match (<scrutinee>) { <pattern> => <value>, ... }`: the
        // scrutinee, then one arm (see `eval_match_expression`).
        if let Some((scrutinee, arms)) = parse_match_expression(expr) {
            return self.eval_match_expression(scrutinee, &arms, env, source_path, func_map);
        }
        // `x == null` / `x != null`, either way round: whether a
        // nullable holds a value (TVM's `ISNULL`).  The int-only
        // arithmetic pipeline below has no `null` to compare with, and
        // a comparison it cannot evaluate would read as false.
        if let Some((lhs, negated, rhs)) = split_top_level_equality(expr) {
            let operand = match (lhs, rhs) {
                ("null", other) | (other, "null") => Some(other),
                _ => None,
            };
            if let Some(operand) = operand {
                let Some(value) = self.eval_expr_to_value(operand, env, source_path, func_map)?
                else {
                    return Ok(None);
                };
                let is_null = matches!(value, Value::Null | Value::Nullable { value: None, .. });
                return Ok(Some(Value::Int(i64::from(is_null != negated))));
            }
        }

        // 0. Method-chain calls (`<lhs>.<method>(<args>)`) and TON
        // global helpers (`beginCell()`, `set_data(...)`,
        // `get_data()`).  These must be intercepted BEFORE the struct-
        // literal / tuple-literal / field-access arms because they
        // share syntax (a top-level `.` for method chains, parenthesised
        // arg lists, etc.) and would otherwise be misclassified.
        if let Some(v) = self.try_eval_ton_call(expr, env, source_path, func_map)? {
            return Ok(match v {
                Value::Missing => None,
                v => Some(v),
            });
        }

        // 1. Struct literal: `Type { f: v, g: w }`.  A generic struct's
        // literal names its instantiation (`Box<int> { ... }`, or
        // `Box<T> { ... }` inside a generic function, resolved through
        // the frame's substitution): each instantiation is a type of its
        // own.
        if let Some((type_name, fields)) = parse_struct_literal(expr) {
            let type_name = self.resolve_type(&type_name);
            let mut out_fields = Vec::with_capacity(fields.len());
            for (fname, fexpr) in fields {
                match self.eval_expr_to_value(&fexpr, env, source_path, func_map)? {
                    Some(v) => out_fields.push((fname, v)),
                    None => return Ok(None),
                }
            }
            return Ok(Some(Value::Struct {
                type_name,
                fields: out_fields,
            }));
        }

        // 2. Tuple literal: `(a, b[, c...])` — must be paren-wrapped
        // and contain at least one top-level comma at depth 1.
        if let Some(elems) = parse_tuple_literal(expr) {
            let mut out = Vec::with_capacity(elems.len());
            for e in elems {
                match self.eval_expr_to_value(&e, env, source_path, func_map)? {
                    Some(v) => out.push(v),
                    None => return Ok(None),
                }
            }
            return Ok(Some(Value::Tuple(out)));
        }

        // 3. Bare variable reference — preserves structured shape.
        if is_simple_identifier(expr) {
            if let Some(v) = env.get(expr) {
                return Ok(Some(v.clone()));
            }
            // Fall through to TVM for unknown identifiers (will
            // surface as an evaluation error rather than panicking).
        }

        // 4. Field access: `<lhs>.<field>` — top-level dot, where
        // `<lhs>` resolves to a `Value::Struct` or `Value::Tuple`
        // and `<field>` is either a field name (Struct) or numeric
        // index (Tuple).
        if let Some((lhs, field)) =
            split_top_level_dot(expr).filter(|(lhs, _)| is_postfix_chain(lhs))
        {
            if let Some(base) = self.eval_expr_to_value(lhs, env, source_path, func_map)? {
                match (&base, field) {
                    (Value::Struct { fields, .. }, fname) => {
                        if let Some((_, v)) = fields.iter().find(|(n, _)| n == fname) {
                            return Ok(Some(v.clone()));
                        }
                    }
                    (Value::Tuple(elements), idx_str) => {
                        if let Ok(idx) = idx_str.parse::<usize>() {
                            if let Some(v) = elements.get(idx) {
                                return Ok(Some(v.clone()));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // 5. Function call.  Once `parse_call_with_args` identifies
        // `<name>(<args>)` AND `<name>` resolves to a known
        // user-defined function in `func_map`, we own the evaluation
        // entirely — the result (Some or None) is returned directly
        // so we don't accidentally re-invoke the callee from the
        // int-only `eval_expr` fallback below.  This matters for
        // calls that abort via a runtime-tripping
        // `Statement::GatedThrow` (the callee's `BlockExit::Aborted`
        // becomes `Ok(None)` here): without the explicit `return`,
        // the fallback would re-invoke the callee and double-emit
        // the Error io_event.
        if let Some((call_name, arg_exprs)) = parse_call_with_args(expr) {
            if let Some(callee) = func_map.get(call_name) {
                let callee = (*callee).clone();
                let mut arg_vals: Vec<Value> = Vec::with_capacity(arg_exprs.len());
                let mut all_args_ok = true;
                for arg_expr in &arg_exprs {
                    match self.eval_expr_to_value(arg_expr, env, source_path, func_map)? {
                        Some(v) => arg_vals.push(v),
                        None => {
                            all_args_ok = false;
                            break;
                        }
                    }
                }
                if all_args_ok {
                    let mut dummy_env: HashMap<String, Value> = HashMap::new();
                    let type_args = self.resolved_call_type_args(expr);
                    let result = self.evaluate_function(
                        source_path,
                        &callee,
                        func_map,
                        &mut dummy_env,
                        false,
                        &arg_vals,
                        &type_args,
                    )?;
                    return Ok(result);
                }
            }
        }

        // 6. Fallback — int-only TVM arithmetic.  Lift the resulting
        // `i64` (if any) back into a `Value::Int`.
        let result = self.eval_expr(expr, env, source_path, func_map)?;
        Ok(result.map(Value::Int))
    }

    /// Execute a sequence of statements (function body, if-arm, loop
    /// body, ...) in order.  Returns a `BlockExit` that tells the
    /// caller whether the block fell through, hit a `return`, or
    /// hit a `throw`/`assert` (which short-circuits enclosing loops
    /// and branches as well).
    fn execute_block(
        &mut self,
        source_path: &Path,
        stmts: &[Statement],
        func_map: &HashMap<String, &FunctionDef>,
        env: &mut HashMap<String, Value>,
        sym_stack: &mut StackTracker,
    ) -> Result<BlockExit> {
        for stmt in stmts {
            match self.execute_statement(source_path, stmt, func_map, env, sym_stack)? {
                BlockExit::Fallthrough => continue,
                other => return Ok(other),
            }
        }
        Ok(BlockExit::Fallthrough)
    }

    /// Execute a single statement.  See `execute_block` for the
    /// `BlockExit` semantics.
    fn execute_statement(
        &mut self,
        source_path: &Path,
        stmt: &Statement,
        func_map: &HashMap<String, &FunctionDef>,
        env: &mut HashMap<String, Value>,
        sym_stack: &mut StackTracker,
    ) -> Result<BlockExit> {
        match stmt {
            Statement::VarBinding {
                name,
                type_name,
                expr,
                line,
            } => {
                // Emit Step event.
                self.step(source_path, *line);

                let before = env.clone();
                if let Some(raw_val) = self.eval_expr_to_value(expr, env, source_path, func_map)? {
                    // Type-driven lift: when the LHS declares a Tolk
                    // domain type (`coin`, `address`) and the
                    // expression evaluated to a plain `Int`, repackage
                    // the value in the matching `Value::Coin` /
                    // `Value::Address` variant so the resulting
                    // `ValueRecord` carries the right type tag (and
                    // shape, in the address case — `Struct{wc, hash}`).
                    // The source-level construction surface stays
                    // unchanged: `var sender: address =
                    // sender_slice.loadAddress();` just declares the
                    // intended domain type and the recorder honours it
                    // here.  See `address_coins_test.tolk`.
                    //
                    // A generic function's locals may be declared with
                    // its type parameter (`var winner: T = a;`); the
                    // frame's substitution resolves `T` first.
                    let declared: Option<String> =
                        type_name.as_deref().map(|t| self.resolve_type(t));
                    let val = match declared.as_deref() {
                        Some(t) => lift_to_declared_type(t, raw_val),
                        None => raw_val,
                    };
                    if let Some(int_val) = val.as_i64() {
                        let int_env = value_env_to_i64_map(env);
                        let expr_tracker = stack_tracker::track_expr(expr, &int_env, int_val);
                        let _derived = expr_tracker.variables_at_step();
                        sym_stack.push(int_val, Some(name.clone()));
                    }

                    let value = self.binding_record(declared.as_deref(), &val);
                    // Remember the local's type for later assignments:
                    // the declared one, or else the type its first
                    // value carries.
                    let local_type = declared.or_else(|| inferred_type_of(&val));
                    if let Some(frame) = self.declared_types.last_mut() {
                        match local_type {
                            Some(t) => frame.insert(name.clone(), t),
                            None => frame.remove(name),
                        };
                    }
                    env.insert(name.clone(), val);
                    TraceWriter::register_variable_with_full_value(&mut *self.writer, name, value);
                }
                self.record_changed_locals(&before, env, Some(name));
                Ok(BlockExit::Fallthrough)
            }
            Statement::Assign { name, expr, line } => {
                // Emit Step event for the assignment line.
                self.step(source_path, *line);

                let before = env.clone();
                if let Some(raw_val) = self.eval_expr_to_value(expr, env, source_path, func_map)? {
                    // The local keeps the type it was declared with
                    // (`x = 5` on an `int?` local is an `int?`).
                    let declared: Option<String> = self
                        .declared_types
                        .last()
                        .and_then(|frame| frame.get(name))
                        .cloned();
                    let val = match declared.as_deref() {
                        Some(t) => lift_to_declared_type(t, raw_val),
                        None => raw_val,
                    };
                    let value = self.binding_record(declared.as_deref(), &val);
                    env.insert(name.clone(), val);
                    TraceWriter::register_variable_with_full_value(&mut *self.writer, name, value);
                }
                self.record_changed_locals(&before, env, Some(name));
                Ok(BlockExit::Fallthrough)
            }
            Statement::Return { expr, line } => {
                self.step(source_path, *line);

                let val = self.eval_expr_to_value(expr, env, source_path, func_map)?;
                Ok(BlockExit::Returned(val))
            }
            Statement::Throw { .. } | Statement::Assert { .. } => {
                // See the original-arm comment: today these are
                // surfaced as Error io_events via the post-execution
                // static sweep.  We propagate `Aborted` so enclosing
                // loops / branches stop executing instead of running
                // dead code past the failure marker.
                Ok(BlockExit::Aborted)
            }
            Statement::If {
                cond,
                then_block,
                else_block,
                line,
            } => {
                // Emit a Step event for the if-header line so the
                // branch shows up in the calltrace pane.
                self.step(source_path, *line);
                let cond_val = self.eval_cond(cond, env, source_path, func_map)?;
                let arm = if cond_val { then_block } else { else_block };
                self.execute_block(source_path, arm, func_map, env, sym_stack)
            }
            Statement::While { cond, body, line } => {
                // Emit a Step event for the loop header so the loop
                // construct itself shows up in the trace.
                self.step(source_path, *line);
                let mut iters = 0u32;
                loop {
                    if iters >= LOOP_ITERATION_BOUND {
                        eprintln!(
                            "while loop at line {line} exceeded {LOOP_ITERATION_BOUND} \
                             iterations; aborting recorder-side evaluation"
                        );
                        break;
                    }
                    if !self.eval_cond(cond, env, source_path, func_map)? {
                        break;
                    }
                    match self.execute_block(source_path, body, func_map, env, sym_stack)? {
                        BlockExit::Fallthrough => {}
                        other => return Ok(other),
                    }
                    iters += 1;
                }
                Ok(BlockExit::Fallthrough)
            }
            Statement::Repeat {
                count_expr,
                body,
                line,
            } => {
                self.step(source_path, *line);
                let count = self
                    .eval_expr_to_value(count_expr, env, source_path, func_map)?
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                let count = count.max(0) as u64;
                let bound = LOOP_ITERATION_BOUND as u64;
                let actual = count.min(bound);
                if count > bound {
                    eprintln!(
                        "repeat loop at line {line} requested {count} iterations; \
                         clamping to recorder-side bound {bound}"
                    );
                }
                for _ in 0..actual {
                    match self.execute_block(source_path, body, func_map, env, sym_stack)? {
                        BlockExit::Fallthrough => {}
                        other => return Ok(other),
                    }
                }
                Ok(BlockExit::Fallthrough)
            }
            Statement::DoUntil { body, cond, line } => {
                self.step(source_path, *line);
                let mut iters = 0u32;
                loop {
                    if iters >= LOOP_ITERATION_BOUND {
                        eprintln!(
                            "do/until loop at line {line} exceeded \
                             {LOOP_ITERATION_BOUND} iterations; aborting \
                             recorder-side evaluation"
                        );
                        break;
                    }
                    match self.execute_block(source_path, body, func_map, env, sym_stack)? {
                        BlockExit::Fallthrough => {}
                        other => return Ok(other),
                    }
                    iters += 1;
                    if self.eval_cond(cond, env, source_path, func_map)? {
                        break;
                    }
                }
                Ok(BlockExit::Fallthrough)
            }
            Statement::ExprStatement { expr, line } => {
                // Emit a Step event for the call line and run the
                // expression for its side effects (`set_data(c);`,
                // method-chain mutations on a builder, etc.).  The
                // returned value is intentionally discarded.
                self.step(source_path, *line);
                // A method call on a local or a field of one
                // (`items.push(10);`, `bag.items.push(10);`) updates
                // that local in place; its new value is recorded at this
                // statement's step.
                let before = env.clone();
                let _ = self.eval_expr_to_value(expr, env, source_path, func_map)?;
                self.record_changed_locals(&before, env, None);
                Ok(BlockExit::Fallthrough)
            }
            Statement::GatedThrow {
                code,
                condition,
                mode,
                spelling,
                line,
            } => {
                // Emit a Step event for the guard line so the branch
                // shows up in the calltrace pane regardless of whether
                // the gate trips.
                self.step(source_path, *line);
                // Evaluate the condition.  `eval_cond` already
                // normalises any TVM-side `-1` ("true") and missing
                // values to a Rust `bool`; we then route that against
                // the gate selector.
                let cond_val = self.eval_cond(condition, env, source_path, func_map)?;
                let trips = match mode {
                    GateMode::If => cond_val,
                    GateMode::Unless => !cond_val,
                };
                if trips {
                    let message = format!("{spelling}: code {code}");
                    TraceWriter::register_special_event(
                        &mut *self.writer,
                        EventLogKind::Error,
                        mode.event_tag(),
                        &message,
                    );
                    // Propagate Aborted so enclosing loops / branches
                    // stop executing past the failure marker.  Unlike
                    // the unconditional `Throw` case, the caller can
                    // recover by short-circuiting the current function
                    // (Tolk has no try/catch in the recorder's view).
                    Ok(BlockExit::Aborted)
                } else {
                    Ok(BlockExit::Fallthrough)
                }
            }
            Statement::Match {
                scrutinee,
                arms,
                line,
            } => {
                // Emit a Step event for the match-header line so the
                // dispatch shows up in the calltrace pane.
                self.step(source_path, *line);
                // Resolve the scrutinee to a `Value::Struct` so we
                // can read its variant tag (the `type_name`) and any
                // payload field.  A non-struct scrutinee produces no
                // arm dispatch — we simply fall through (mirroring
                // the recorder's "best-effort, never panic"
                // discipline).
                let scrutinee_val =
                    self.eval_expr_to_value(scrutinee, env, source_path, func_map)?;
                let (ctor_tag, first_field): (Option<String>, Option<Value>) = match &scrutinee_val
                {
                    Some(Value::Struct { type_name, fields }) => (
                        Some(strip_generic_args(type_name).to_string()),
                        fields.first().map(|(_n, v)| v.clone()),
                    ),
                    _ => (None, None),
                };
                let Some(tag) = ctor_tag else {
                    return Ok(BlockExit::Fallthrough);
                };
                // Pick the spec-correct arm: the one whose
                // constructor name matches the scrutinee's tag.
                // First match wins; this is NOT a lexical
                // last-arm-wins fallback.
                let arm = arms.iter().find(|a| a.constructor == tag);
                let Some(arm) = arm else {
                    // Unmatched scrutinee — no arm fires.  Mirrors
                    // the cardano recorder's "missing arm =
                    // fallthrough" behaviour.
                    return Ok(BlockExit::Fallthrough);
                };
                // Bind the variant payload (if the arm names one)
                // before executing the body.  Tolk's `Active(n)`
                // form binds `n` to the variant's first field for
                // the duration of the arm.  The binding reaches the
                // trace on the arm body's first step, where it is in
                // scope.
                if let (Some(binder), Some(payload)) = (&arm.payload_binding, &first_field) {
                    env.insert(binder.clone(), payload.clone());
                    self.pending_arm_bindings
                        .push((binder.clone(), payload.clone()));
                }
                let exit = self.execute_block(source_path, &arm.body, func_map, env, sym_stack);
                self.pending_arm_bindings.clear();
                exit
            }
        }
    }

    /// Record, at the current step, each local other than `bound` (the
    /// one the statement binds, which it records itself) whose value
    /// evaluating the statement changed in place — a slice a `load*`
    /// advanced, a tuple a `push` grew, a struct whose field one of them
    /// updated — so the trace shows the new value rather than a stale
    /// one.  `before` is the env as it was before the evaluation; the
    /// locals are recorded in name order.  A binding, an assignment and
    /// an expression statement do this; a condition or a `return` does
    /// not.
    fn record_changed_locals(
        &mut self,
        before: &HashMap<String, Value>,
        env: &HashMap<String, Value>,
        bound: Option<&str>,
    ) {
        let mut changed: Vec<&String> = env
            .iter()
            .filter(|(name, value)| {
                Some(name.as_str()) != bound && before.get(name.as_str()) != Some(*value)
            })
            .map(|(name, _)| name)
            .collect();
        changed.sort();
        for name in changed {
            let declared: Option<String> = self
                .declared_types
                .last()
                .and_then(|frame| frame.get(name))
                .cloned();
            let value = self.binding_record(declared.as_deref(), &env[name]);
            TraceWriter::register_variable_with_full_value(&mut *self.writer, name, value);
        }
    }

    /// Register a Step event at `line`, followed by any `match`-arm
    /// payload bindings waiting for the arm body's first step (see
    /// `pending_arm_bindings`).
    fn step(&mut self, source_path: &Path, line: u32) {
        TraceWriter::register_step(&mut *self.writer, source_path, Line(line as i64));
        for (name, value) in std::mem::take(&mut self.pending_arm_bindings) {
            let record = self.value_to_record(&value);
            TraceWriter::register_variable_with_full_value(&mut *self.writer, &name, record);
        }
    }

    /// Evaluate a condition expression to a Rust `bool`.  Anything
    /// non-zero (including the TVM convention `-1` for "true" and the
    /// recorder's normalised `1`) counts as truthy; missing /
    /// unparseable conditions default to `false` so loops terminate
    /// rather than spin forever.
    fn eval_cond(
        &mut self,
        cond: &str,
        env: &mut HashMap<String, Value>,
        source_path: &Path,
        func_map: &HashMap<String, &FunctionDef>,
    ) -> Result<bool> {
        Ok(self
            .eval_truth(cond, env, source_path, func_map)?
            .unwrap_or(false))
    }

    /// Recognise and evaluate the small set of TON-specific calls used
    /// by `cell_ops_test.tolk` — global helpers (`beginCell()`,
    /// `set_data(<expr>)`, `get_data()`) and Builder/Slice/Cell method
    /// chains (`<lhs>.storeInt(<v>, <bits>)`, `<lhs>.endCell()`,
    /// `<lhs>.beginParse()`, `<lhs>.loadInt(<bits>)`).  Returns
    /// `Ok(Some(_))` if the expression matched and was handled,
    /// `Ok(None)` otherwise so the caller falls through to the rest
    /// of the resolver chain.
    ///
    /// `set_data(c)` and `get_data()` register an io_event each
    /// (`EventLogKind::Write` tagged `"TonSetData"` / `EventLogKind::Read`
    /// tagged `"TonGetData"`) whose text carries the cell's typed
    /// payload, so the trace shows every read and write of the
    /// contract's persistent data cell and what it held.
    fn try_eval_ton_call(
        &mut self,
        expr: &str,
        env: &mut HashMap<String, Value>,
        source_path: &Path,
        func_map: &HashMap<String, &FunctionDef>,
    ) -> Result<Option<Value>> {
        let expr = expr.trim();

        // Global helpers: `beginCell()`, `get_data()`,
        // `set_data(<expr>)`.  A contract usually wraps the data-cell
        // primitives in its own `load_data()` / `save_data()` that
        // decode and encode a `Storage` struct (see
        // `persistent_storage_test.tolk`); those run as ordinary
        // functions.  Only when the program defines no function of
        // that name is `load_data()` / `save_data(<cell>)` read as
        // another spelling of `get_data()` / `set_data(<cell>)` (see
        // `persistent_storage_builtins_test.tolk`).  Both surface as
        // the same Read / Write io_events tagged `"TonGetData"` /
        // `"TonSetData"`, whose text names the spelling used.
        if let Some((name, args)) = parse_call_with_args(expr) {
            // TVM context primitives backed by continuation register
            // c7: each runs its TVM instruction (`NOW`, `BALANCE`,
            // `MYADDR`, `INMSG_SRC`) against the recorder's contract
            // context and surfaces with its domain type (`int` for
            // `now()`, `coin` for `myBalance()`, `address` for
            // `myAddress()` / `msgSender()`).  See
            // `tvm_primitives_test.tolk` for the canonical fixture.
            let param = match name {
                "now" => Some(ContextParam::Now),
                "myBalance" => Some(ContextParam::Balance),
                "myAddress" => Some(ContextParam::MyAddress),
                "msgSender" => Some(ContextParam::Sender),
                _ => None,
            };
            if let (Some(param), true) = (param, args.is_empty()) {
                let ints = self.context.read(param)?;
                return Ok(Some(match (param, ints.as_slice()) {
                    (ContextParam::Now, [time]) => Value::Int(*time),
                    (ContextParam::Balance, [balance]) => Value::Coin(*balance),
                    (ContextParam::MyAddress | ContextParam::Sender, [workchain, hash]) => {
                        Value::Address {
                            workchain: *workchain,
                            hash: *hash,
                        }
                    }
                    _ => {
                        return Err(eyre!("{name}(): unexpected TVM stack {ints:?}"));
                    }
                }));
            }

            if name == "beginCell" && args.is_empty() {
                return Ok(Some(Value::Builder(CellData::default())));
            }
            if name == "createEmptyTuple" && args.is_empty() {
                return Ok(Some(Value::TvmTuple(Vec::new())));
            }
            let primitive = |builtin: &str, alias: &str| {
                name == builtin || (name == alias && !func_map.contains_key(alias))
            };
            if primitive("get_data", "load_data") && args.is_empty() {
                let data = match &self.storage_data {
                    Some(Value::Cell(data)) | Some(Value::Builder(data)) => data.clone(),
                    _ => CellData::default(),
                };
                let summary = format_cell("Cell", &data);
                TraceWriter::register_special_event(
                    &mut *self.writer,
                    EventLogKind::Read,
                    "TonGetData",
                    &format!("{name}: {summary}"),
                );
                return Ok(Some(Value::Cell(data)));
            }
            if primitive("set_data", "save_data") && args.len() == 1 {
                if let Some(val) = self.eval_expr_to_value(&args[0], env, source_path, func_map)? {
                    let summary = match &val {
                        Value::Cell(data) => format_cell("Cell", data),
                        Value::Builder(data) => format_cell("Builder", data),
                        _ => "<non-cell>".to_string(),
                    };
                    TraceWriter::register_special_event(
                        &mut *self.writer,
                        EventLogKind::Write,
                        "TonSetData",
                        &format!("{name}: {summary}"),
                    );
                    self.storage_data = Some(val);
                }
                // `set_data(c);` / `save_data(c);` are statement-
                // shaped; we still return something concrete so the
                // surrounding expression doesn't accidentally fall
                // through to the int-only TVM path.  An empty `Cell`
                // is harmless because the call doesn't show up on a
                // value-bearing RHS.
                return Ok(Some(Value::Cell(CellData::default())));
            }
        }

        // Method chains: `<lhs>.<method>(<args>)`.  Use the rightmost
        // top-level dot as the split point so chained calls
        // (`beginCell().storeInt(42, 32).endCell()`) recurse left-
        // first.
        if let Some((lhs_str, method, arg_strs)) = parse_method_call(expr) {
            // For ref-bearing methods (storeRef / storeMaybeRef /
            // storeSlice) we need the actual argument Value (a Cell
            // or Slice), not an int.  Evaluate the args BEFORE the
            // LHS so the resolution order matches the source-level
            // read: the arg side-effects run first.  Pre-M10 every
            // recognised method here took int args only, so the eager
            // int-projection below remained valid; the new arms
            // consult `arg_value_records` directly for the cell-bearing
            // args.
            let mut arg_value_records: Vec<Option<Value>> = Vec::with_capacity(arg_strs.len());
            for a in &arg_strs {
                let v = self.eval_expr_to_value(a, env, source_path, func_map)?;
                arg_value_records.push(v);
            }
            // Evaluate the LHS after the args (matches the historical
            // order — chained calls like `b.storeInt(...).endCell()`
            // recurse left-first via the dot split).
            let base = match self.eval_expr_to_value(lhs_str, env, source_path, func_map)? {
                // A `T?` receiver that holds a value (past a null
                // check) takes the method as its `T`.
                Some(Value::Nullable { value: Some(v), .. }) => *v,
                Some(v) => v,
                None => return Ok(None),
            };
            // The builder data a `store*` method appends to.
            let builder_data = |base: Value| match base {
                Value::Builder(data) | Value::Cell(data) => Some(data),
                _ => None,
            };
            match method {
                "storeInt" | "storeUint" | "storeCoins" | "storeAddress" => {
                    let Some(mut data) = builder_data(base) else {
                        return Ok(None);
                    };
                    let item = match (method, arg_value_records.first().cloned().flatten()) {
                        // `storeAddress` takes an `address`; a bare int
                        // is lifted to one the way a typed binding is.
                        ("storeAddress", Some(Value::Address { workchain, hash })) => {
                            Some(CellItem::Address { workchain, hash })
                        }
                        ("storeAddress", Some(v)) => v
                            .as_i64()
                            .map(|hash| CellItem::Address { workchain: 0, hash }),
                        ("storeCoins", Some(v)) => v.as_i64().map(CellItem::Coins),
                        (_, Some(v)) => v.as_i64().map(CellItem::Int),
                        (_, None) => None,
                    };
                    if let Some(item) = item {
                        data.items.push(item);
                    }
                    return Ok(Some(Value::Builder(data)));
                }
                // `storeRef(<cell>)`: append the entire ref-cell to
                // the builder's ref queue.  `storeMaybeRef(<cell?>)`:
                // the same for a cell, and a `null` ref for `null`
                // (TON's absent maybe-ref).  `storeSlice(<slice>)`:
                // append the slice's unconsumed items and refs to the
                // builder (Tolk's bit-level concat).
                "storeRef" | "storeMaybeRef" => {
                    let Some(mut data) = builder_data(base) else {
                        return Ok(None);
                    };
                    let stored = match arg_value_records.first().cloned().flatten() {
                        Some(Value::Cell(c)) | Some(Value::Builder(c)) => Some(c),
                        Some(Value::Nullable {
                            value: Some(inner), ..
                        }) => match *inner {
                            Value::Cell(c) | Value::Builder(c) => Some(c),
                            _ => None,
                        },
                        Some(Value::Slice {
                            data: sd,
                            pos,
                            ref_pos,
                        }) => Some(sd.remainder(pos, ref_pos)),
                        Some(Value::Null) | Some(Value::Nullable { value: None, .. })
                            if method == "storeMaybeRef" =>
                        {
                            None
                        }
                        Some(Value::Int(v)) => Some(CellData {
                            items: vec![CellItem::Int(v)],
                            refs: Vec::new(),
                        }),
                        _ => Some(CellData::default()),
                    };
                    data.refs.push(stored);
                    return Ok(Some(Value::Builder(data)));
                }
                "storeSlice" => {
                    let Some(mut data) = builder_data(base) else {
                        return Ok(None);
                    };
                    if let Some(Some(Value::Slice {
                        data: sd,
                        pos,
                        ref_pos,
                    })) = arg_value_records.first().cloned()
                    {
                        let rest = sd.remainder(pos, ref_pos);
                        data.items.extend(rest.items);
                        data.refs.extend(rest.refs);
                    }
                    return Ok(Some(Value::Builder(data)));
                }
                "endCell" => {
                    let Some(data) = builder_data(base) else {
                        return Ok(None);
                    };
                    return Ok(Some(Value::Cell(data)));
                }
                "beginParse" => {
                    let data = match base {
                        Value::Cell(data) | Value::Builder(data) => data,
                        Value::Slice { data, .. } => data,
                        _ => return Ok(None),
                    };
                    return Ok(Some(Value::Slice {
                        data,
                        pos: 0,
                        ref_pos: 0,
                    }));
                }
                // `loadInt` / `loadUint` / `loadCoins` / `loadAddress`:
                // read the next item as the loader's type.  A missing
                // item reads as 0 (the recorder's "best-effort, never
                // panic" discipline).
                "loadInt" | "loadUint" | "loadCoins" | "loadAddress" => {
                    let Value::Slice { data, pos, ref_pos } = base else {
                        return Ok(None);
                    };
                    let item = data.items.get(pos).cloned();
                    let value = match (method, item) {
                        ("loadAddress", Some(CellItem::Address { workchain, hash })) => {
                            Value::Address { workchain, hash }
                        }
                        ("loadAddress", other) => Value::Address {
                            workchain: 0,
                            hash: other.map(|i| i.as_i64()).unwrap_or(0),
                        },
                        ("loadCoins", other) => Value::Coin(other.map(|i| i.as_i64()).unwrap_or(0)),
                        (_, other) => Value::Int(other.map(|i| i.as_i64()).unwrap_or(0)),
                    };
                    let new_slice = Value::Slice {
                        data,
                        pos: pos + 1,
                        ref_pos,
                    };
                    // When the LHS names a local or a field of one,
                    // update it in place so later loads advance the
                    // cursor.  Anything else (a chained call) just
                    // yields the value — nothing can observe that
                    // slice afterwards.
                    assign_place(env, lhs_str, new_slice);
                    return Ok(Some(value));
                }
                // `loadRef()` / `loadMaybeRef()`: pop the next ref from
                // the slice's ref queue.  `loadMaybeRef` reads an absent
                // maybe-ref as `null`; an exhausted queue (or `loadRef`
                // on an absent ref) reads as an empty Cell, matching
                // the recorder's "best-effort, never panic" discipline.
                // As with the item loaders, update the LHS in place
                // when it names a local or a field of one, so later
                // loads see the advanced ref cursor.
                "loadRef" | "loadMaybeRef" => {
                    let Value::Slice { data, pos, ref_pos } = base else {
                        return Ok(None);
                    };
                    let popped = data.refs.get(ref_pos).cloned();
                    let new_slice = Value::Slice {
                        data,
                        pos,
                        ref_pos: ref_pos + 1,
                    };
                    assign_place(env, lhs_str, new_slice);
                    let cell = match (method, popped) {
                        (_, Some(Some(cell))) => Some(cell),
                        ("loadMaybeRef", Some(None)) => None,
                        _ => Some(CellData::default()),
                    };
                    // `loadMaybeRef()` returns a `cell?` whether or not
                    // the binding declares one.
                    return Ok(Some(match method {
                        "loadMaybeRef" => Value::Nullable {
                            inner: "cell".to_string(),
                            value: cell.map(|c| Box::new(Value::Cell(c))),
                        },
                        _ => Value::Cell(cell.unwrap_or_default()),
                    }));
                }
                // A TVM `tuple`: `push(v)` appends in place (the
                // receiver, when it names a local or a field of one,
                // is updated in the env),
                // `size()` counts the items and `get<T>(i)` reads one.
                // TVM refuses an index past the end with a range-check
                // error (exit code 5); the recorder reports it like any
                // other TVM exception, as an `Error` io_event tagged
                // `"tvm_exception"`, and the read yields no value.
                "push" | "size" | "get" if matches!(base, Value::TvmTuple(_)) => {
                    let Value::TvmTuple(mut items) = base else {
                        unreachable!("guarded by the match arm");
                    };
                    let index = match (method, arg_value_records.first().cloned().flatten()) {
                        ("get", Some(v)) => v.as_i64(),
                        _ => None,
                    };
                    return match method {
                        "push" => {
                            let Some(v) = arg_value_records.into_iter().next().flatten() else {
                                return Ok(None);
                            };
                            items.push(v);
                            assign_place(env, lhs_str, Value::TvmTuple(items));
                            Ok(Some(Value::Null))
                        }
                        "size" => Ok(Some(Value::Int(items.len() as i64))),
                        _ => {
                            let item = index
                                .and_then(|i| usize::try_from(i).ok())
                                .and_then(|i| items.get(i).cloned());
                            match item {
                                // `get<T>` reads the item as its type
                                // argument `T`.
                                Some(v) => Ok(Some(match method_type_args(expr).first() {
                                    Some(t) => lift_to_declared_type(&self.resolve_type(t), v),
                                    None => v,
                                })),
                                None => {
                                    let message = format!(
                                        "{expr}: index {} is past the end of a tuple of length {} \
                                         (range check error, exit code 5)",
                                        index
                                            .map_or_else(|| arg_strs.join(", "), |i| i.to_string()),
                                        items.len()
                                    );
                                    TraceWriter::register_special_event(
                                        &mut *self.writer,
                                        EventLogKind::Error,
                                        "tvm_exception",
                                        &message,
                                    );
                                    Ok(Some(Value::Missing))
                                }
                            }
                        }
                    };
                }
                _ => {
                    // Fall through to user-defined method dispatch.  A
                    // method-receiver helper is registered under the
                    // qualified name `<Type>.<method>`; we resolve the
                    // base's struct type and look up the qualified
                    // name in `func_map`.  When the base is not a
                    // struct (or the qualified name isn't registered),
                    // this returns Ok(None) so the caller's resolver
                    // chain continues.
                    if let Value::Struct { type_name, .. } = &base {
                        let qualified = format!("{}.{method}", strip_generic_args(type_name));
                        if let Some(callee) = func_map.get(qualified.as_str()) {
                            let callee = (*callee).clone();
                            // Build the actuals: receiver first, then
                            // the parsed positional args.
                            let mut arg_vals: Vec<Value> = Vec::with_capacity(arg_strs.len() + 1);
                            arg_vals.push(base.clone());
                            let mut all_args_ok = true;
                            for (i, a) in arg_strs.iter().enumerate() {
                                match arg_value_records.get(i).cloned().flatten() {
                                    Some(v) => arg_vals.push(v),
                                    None => {
                                        // Re-evaluate (the first pass
                                        // is best-effort and may have
                                        // returned None for a
                                        // non-int-flat shape).
                                        match self.eval_expr_to_value(
                                            a,
                                            env,
                                            source_path,
                                            func_map,
                                        )? {
                                            Some(v) => arg_vals.push(v),
                                            None => {
                                                all_args_ok = false;
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                            if all_args_ok {
                                let mut dummy_env: HashMap<String, Value> = HashMap::new();
                                let result = self.evaluate_function(
                                    source_path,
                                    &callee,
                                    func_map,
                                    &mut dummy_env,
                                    false,
                                    &arg_vals,
                                    &[],
                                )?;
                                return Ok(result);
                            }
                        }
                    }
                    return Ok(None);
                }
            }
        }

        Ok(None)
    }
}

/// Outcome of executing a block of statements.  Encodes whether the
/// block ran to completion, hit a `return`, or aborted (via
/// `throw`/`assert`).  Bubbles out of nested loops / branches so a
/// `return` inside a `while` body terminates the enclosing function
/// rather than just the loop iteration.
#[derive(Debug)]
enum BlockExit {
    /// Block ran every statement to completion; caller continues with
    /// the next statement at the same nesting level.
    Fallthrough,
    /// Block hit a `return <expr>;`.  `Some(v)` if the return carried
    /// a value, `None` for `return;` or evaluation failures.
    Returned(Option<Value>),
    /// Block hit a `throw`/`assert` (or a nested block did).  Caller
    /// should stop evaluating further statements at every enclosing
    /// level — there's no "catch" arm in the current AST.
    Aborted,
}

/// Maximum number of iterations the recorder-side interpreter will
/// run a `while` / `repeat` / `do/until` loop for before giving up.
/// Acts as a safety net against runaway loops in case the condition
/// expression doesn't evaluate the way the program author intended.
/// Picked at 10_000 to comfortably cover the small fixtures in
/// `test-programs/tolk/` while still keeping the recorder bounded.
const LOOP_ITERATION_BOUND: u32 = 10_000;

/// Format a Builder/Cell/Slice as a human-readable string for the
/// on-trace `ValueRecord::Raw.r` field: `Kind([items])` in store order
/// (an int as itself, `coins(N)`, `addr(<workchain>, <hash>)`), then
/// ` refs=[...]` when the cell has refs, each a nested `Cell(...)` or
/// `null` for an absent maybe-ref.
fn format_cell(kind: &'static str, data: &CellData) -> String {
    let items: Vec<String> = data.items.iter().map(CellItem::render).collect();
    let head = format!("{kind}([{}])", items.join(", "));
    if data.refs.is_empty() {
        return head;
    }
    let refs: Vec<String> = data
        .refs
        .iter()
        .map(|r| match r {
            Some(cell) => format_cell("Cell", cell),
            None => "null".to_string(),
        })
        .collect();
    format!("{head} refs=[{}]", refs.join(", "))
}

/// Project a structured `Value` env down to the int-only sub-env that
/// `tvm_eval_expr_checked` consumes for variable substitution.  Non-`Int`
/// values are dropped (they simply won't be found by the TVM compiler,
/// matching the historical "unknown identifier → leave the substitution
/// hole" behaviour).
fn value_env_to_i64_map(env: &HashMap<String, Value>) -> HashMap<String, i64> {
    env.iter()
        .filter_map(|(k, v)| v.as_i64().map(|i| (k.clone(), i)))
        .collect()
}

/// The local a place path starts from and the field names or indices
/// below it: `bag` and [] for `bag`, `bag` and [`items`] for
/// `bag.items`, `pair` and [`0`] for `pair.0`.  Brackets around the
/// place or its local name the same place (`(cs)`, `(bag).items`,
/// `(bag.items)`).  `None` for anything else (a call result, an
/// expression).
fn place_path(place: &str) -> Option<(&str, Vec<&str>)> {
    let is_segment =
        |segment: &str| is_simple_identifier(segment) || segment.parse::<usize>().is_ok();
    let mut place = place.trim();
    while let Some(inner) = strip_enclosing_parens(place) {
        place = inner;
    }
    if place.starts_with('(') {
        // A bracketed place with more fields after it: `(o.inner).items`.
        let close = matching_paren(place.as_bytes(), 0)?;
        let (root, mut path) = place_path(&place[1..close])?;
        for segment in place[close + 1..].trim().strip_prefix('.')?.split('.') {
            let segment = segment.trim();
            if !is_segment(segment) {
                return None;
            }
            path.push(segment);
        }
        return Some((root, path));
    }
    let mut segments = place.split('.').map(str::trim);
    let root = segments.next()?;
    let path: Vec<&str> = segments.collect();
    (is_simple_identifier(root) && path.iter().all(|segment| is_segment(segment)))
        .then_some((root, path))
}

/// Store `value` in the place `place` names — a local (`items`) or a
/// field of one at any depth (`bag.items`, `pair.0`) — the way a
/// mutating method (`push`, `load*`) updates its receiver in place.  A
/// nullable place that holds a value keeps its `T?` type.  Returns
/// `false`, changing nothing, when `place` is not such a path (a call
/// result, which nothing can observe afterwards) or names a field the
/// local does not have.
fn assign_place(env: &mut HashMap<String, Value>, place: &str, value: Value) -> bool {
    let Some((root, path)) = place_path(place) else {
        return false;
    };
    if path.is_empty() && !env.contains_key(root) {
        env.insert(root.to_string(), value);
        return true;
    }
    let Some(mut slot) = env.get_mut(root) else {
        return false;
    };
    for segment in path {
        slot = match slot {
            Value::Struct { fields, .. } => {
                match fields.iter_mut().find(|(name, _)| name == segment) {
                    Some((_, field)) => field,
                    None => return false,
                }
            }
            Value::Tuple(elements) => {
                match segment
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| elements.get_mut(i))
                {
                    Some(element) => element,
                    None => return false,
                }
            }
            _ => return false,
        };
    }
    match slot {
        Value::Nullable {
            value: Some(inner), ..
        } => **inner = value,
        other => *other = value,
    }
    true
}

/// Strip Tolk's value-level `as <T>` cast suffix from an expression.
/// Returns the input unchanged when no matching ` as <ident>` token
/// is present.
///
/// Tolk's `as` keyword is a value-level no-op when it crosses a
/// `type Coins = int;` style alias (and in real-world contracts that
/// is the only shape that actually reaches the recorder — the more
/// adventurous `as` shapes touch storage layout, which the recorder
/// doesn't model).  So the right thing for the int-only TVM
/// evaluator and for the `Value`-aware evaluator is the same: drop
/// the cast and forward the underlying expression unchanged.
///
/// We walk the expression byte-by-byte and recognise ` as ` at any
/// bracket depth (Tolk semantics: an `as` cast is a no-op whether it
/// sits at the top level or nested inside a parenthesised
/// sub-expression).  The pattern repeats so chained casts like
/// `(x as A) as B` collapse fully.
fn strip_as_casts(input: &str) -> String {
    let s = input;
    // Fast path: no `as` substring at all.
    if !s.contains(" as ") {
        return s.to_string();
    }
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < bytes.len() {
        // Recognise ` as ` (whitespace-bounded `as` keyword) and skip
        // past the trailing type identifier.  The leading space is
        // consumed (not re-emitted) so `balance as Coins` becomes
        // `balance` rather than `balance ` (no trailing space).
        if i + 4 <= bytes.len() && &bytes[i..i + 4] == b" as " {
            let mut j = i + 4;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            // The type's own arguments (`as Box<int>`) and a nullable
            // `?` (`as int?`) belong to the cast too.
            if bytes.get(j) == Some(&b'<') {
                let mut depth = 0i32;
                while j < bytes.len() {
                    match bytes[j] {
                        b'<' => depth += 1,
                        b'>' => depth -= 1,
                        _ => {}
                    }
                    j += 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            if bytes.get(j) == Some(&b'?') {
                j += 1;
            }
            i = j;
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

/// Rewrite every `<ident>.<field-or-index>` subterm of `expr` (where
/// `<ident>` is bound in `env` to a `Value::Struct` or `Value::Tuple`)
/// to the resolved scalar literal text.  Used by `eval_expr` to bridge
/// the field-access syntax to the int-only TVM substitution map that
/// `tvm_eval_expr_checked` expects.
///
/// Walks the expression byte-by-byte, identifying maximal runs of
/// `<ident>.<field>` shape at safe positions (i.e. the head of the
/// `<ident>` must be at a word boundary).  Only `Int`-valued field
/// projections are substituted; structured-valued projections stay
/// in place (they'd just hit the same "unknown identifier" wall
/// downstream).
fn resolve_field_accesses(expr: &str, env: &HashMap<String, Value>) -> String {
    let bytes = expr.as_bytes();
    let mut out = String::with_capacity(expr.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let prev = if i == 0 { None } else { Some(bytes[i - 1]) };
        let at_word_boundary = match prev {
            None => true,
            Some(p) => !(p.is_ascii_alphanumeric() || p == b'_' || p == b'.'),
        };
        if at_word_boundary && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
            let ident_start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = &expr[ident_start..i];
            if i < bytes.len() && bytes[i] == b'.' {
                // `<ident>.<field>` — gather the field run (alnum / _).
                let field_start = i + 1;
                let mut j = field_start;
                while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                    j += 1;
                }
                if j > field_start {
                    let field = &expr[field_start..j];
                    if let Some(base) = env.get(ident) {
                        let resolved: Option<i64> = match base {
                            Value::Struct { fields, .. } => fields
                                .iter()
                                .find(|(n, _)| n == field)
                                .and_then(|(_, v)| v.as_i64()),
                            Value::Tuple(elements) => field
                                .parse::<usize>()
                                .ok()
                                .and_then(|idx| elements.get(idx))
                                .and_then(|v| v.as_i64()),
                            _ => None,
                        };
                        if let Some(n) = resolved {
                            out.push_str(&n.to_string());
                            i = j;
                            continue;
                        }
                    }
                }
            }
            out.push_str(ident);
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

// ---------------------------------------------------------------------------
// Tolk source parser helpers
// ---------------------------------------------------------------------------

/// Parse function definitions from Tolk source code.
///
/// Handles the pattern: `fun <name>(<params>): <type> { ... }`
/// and recursively parses control-flow blocks (`if`, `else`, `while`,
/// `repeat`, `do`/`until`) inside each body.
/// Recursively load every `import "<path>";` declaration found in
/// `source` (the contents of `from_path`).  Each imported file is
/// resolved relative to `from_path`'s parent directory (Tolk's
/// canonical lookup: imports are sibling-relative, not project-root
/// relative).  Already-loaded files are tracked in `already_imported`
/// so a diamond `A imports B imports A` doesn't re-parse anything.
/// Functions parsed from each imported file are appended to
/// `functions` with their own source-path tag preserved (so step
/// events emit under the correct path).
fn load_imports_recursive(
    from_path: &Path,
    source: &str,
    functions: &mut Vec<FunctionDef>,
    already_imported: &mut std::collections::HashSet<PathBuf>,
    imported_sources: &mut Vec<String>,
) {
    let parent = from_path.parent().unwrap_or_else(|| Path::new("."));
    for raw in source.lines() {
        let line = raw.trim();
        // Tolk's canonical import shape is `import "path";`; tolerate
        // optional trailing semicolons and surrounding whitespace.
        let after = match line.strip_prefix("import") {
            Some(s) => s.trim(),
            None => continue,
        };
        // Strip the open quote, then capture up to the close quote.
        let after = match after.strip_prefix('"') {
            Some(s) => s,
            None => continue,
        };
        let close = match after.find('"') {
            Some(p) => p,
            None => continue,
        };
        let rel_path = &after[..close];
        if rel_path.is_empty() {
            continue;
        }
        let import_path = parent.join(rel_path);
        let canonical = import_path
            .canonicalize()
            .unwrap_or_else(|_| import_path.clone());
        if !already_imported.insert(canonical.clone()) {
            continue;
        }
        let imported_source = match std::fs::read_to_string(&import_path) {
            Ok(s) => s,
            Err(err) => {
                eprintln!(
                    "warn: import \"{}\" from {} failed: {err}",
                    rel_path,
                    from_path.display()
                );
                continue;
            }
        };
        let imported_funcs = parse_functions(&imported_source, &import_path);
        functions.extend(imported_funcs);
        imported_sources.push(imported_source.clone());
        load_imports_recursive(
            &import_path,
            &imported_source,
            functions,
            already_imported,
            imported_sources,
        );
    }
}

fn parse_functions(source: &str, source_path: &Path) -> Vec<FunctionDef> {
    let mut functions = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    let mut i = 0;
    // Pending attribute decorators that have been seen but not yet
    // attached to a `fun` declaration.  Tolk uses `@method_id(N)`,
    // `@inline`, `@inline_ref`, `@pure` (and a handful of others) on
    // the line(s) preceding a `fun` line.  Today we recognise
    // `@method_id(N)` specifically and fold N onto the next function
    // declaration; every other attribute is skipped silently so the
    // function still parses normally.  Multiple consecutive attribute
    // lines stack — the canonical TON style is one attribute per line.
    let mut pending_method_id: Option<i64> = None;

    while i < lines.len() {
        let trimmed = lines[i].trim();
        let line_num = (i + 1) as u32;

        // Function-attribute lines.  Each `@<name>` (with optional
        // `(<args>)`) is recognised and the parser advances; the
        // attribute may carry a `@method_id(N)` payload that we
        // capture for the next-declared function.  Trailing junk
        // beyond the closing paren (rare) is tolerated — the line is
        // still consumed.
        if trimmed.starts_with('@') {
            if let Some(name_and_args) = trimmed.strip_prefix('@') {
                if let Some(paren_open) = name_and_args.find('(') {
                    let name = name_and_args[..paren_open].trim();
                    if name == "method_id" {
                        if let Some(paren_close) = name_and_args[paren_open + 1..].find(')') {
                            let arg =
                                name_and_args[paren_open + 1..paren_open + 1 + paren_close].trim();
                            if let Ok(n) = arg.parse::<i64>() {
                                pending_method_id = Some(n);
                            }
                        }
                    }
                }
                // Any other `@attr` (including `@inline`, `@pure`,
                // `@inline_ref`) is acknowledged and skipped — the
                // recorder doesn't care about inlining decisions, only
                // that the next `fun` line is still recognised.
            }
            i += 1;
            continue;
        }

        // Check for function definition: `fun <name>(...)`
        let after_keyword = if let Some(rest) = trimmed.strip_prefix("fun ") {
            rest
        } else {
            i += 1;
            continue;
        };

        // Method-receiver syntax: `fun (self <Type>) <name>(<params>): ...`.
        // The leading `(self <Type>)` is split off and the function is
        // registered under the qualified name `<Type>.<name>` so call
        // sites like `bag.length()` resolve via the receiver's type.
        // The `self` identifier is added as the first formal so the
        // body sees `self.field` accesses against the caller's struct.
        let (receiver_type, after_receiver) = parse_receiver_prefix(after_keyword);
        let after_keyword = after_receiver;

        // Parse function name.  Strip any generic-parameter suffix
        // (`fun max<T>(...)` registers under the bare name `max`) so
        // the call-site lookup symmetrically resolves
        // `max<int>(3, 5)` → declared `max`.  See `strip_generic_args`
        // for the semantics.
        let name_end = after_keyword.find('(').unwrap_or(after_keyword.len());
        let bare_name = strip_generic_args(after_keyword[..name_end].trim()).to_string();
        let type_params = generic_args(&after_keyword[..name_end]);
        let name = match &receiver_type {
            Some(t) => format!("{t}.{bare_name}"),
            None => bare_name,
        };

        // Parse parameters.
        let mut params = if let Some(paren_start) = after_keyword.find('(') {
            if let Some(paren_end) = after_keyword.find(')') {
                let params_str = &after_keyword[paren_start + 1..paren_end];
                parse_param_list(params_str)
            } else {
                vec![]
            }
        } else {
            vec![]
        };
        // Prepend `self` as the implicit first formal for receiver
        // methods so the call-site resolver can pass the LHS through
        // unchanged.
        if let Some(rt) = &receiver_type {
            params.insert(0, ("self".to_string(), rt.clone()));
        }

        // Parse return type: look for ): <type> {
        let return_type = if let Some(paren_end) = after_keyword.find(')') {
            let after_paren = after_keyword[paren_end + 1..].trim();
            if let Some(stripped) = after_paren.strip_prefix(':') {
                let after_colon = stripped.trim();
                let type_end = after_colon.find('{').unwrap_or(after_colon.len());
                let rt = after_colon[..type_end].trim().to_string();
                if rt.is_empty() {
                    None
                } else {
                    Some(rt)
                }
            } else {
                None
            }
        } else {
            None
        };

        // The function definition line carries the opening `{`; the
        // recursive block parser starts on the next source line and
        // returns the index of the matching `}`.
        let body_start = i + 1;
        let (body, body_end) = parse_block(&lines, body_start);

        if !name.is_empty() {
            functions.push(FunctionDef {
                name,
                return_type,
                params,
                type_params,
                body,
                line: line_num,
                method_id: pending_method_id.take(),
                source_path: source_path.to_path_buf(),
            });
        } else {
            // No name resolved — drop any pending attribute so the
            // next valid declaration starts clean.
            pending_method_id = None;
        }

        i = body_end + 1;
    }

    functions
}

/// Parse a `{ ... }` block of statements starting at `start` (the
/// first line *inside* the block).  Returns the parsed statements plus
/// the line index of the closing `}` (so the caller can resume from
/// `closing + 1`).
///
/// Recognises the following block-introducing constructs:
///   * `if (cond) { ... }` plus chained `else if (cond) { ... }` and
///     `else { ... }`.
///   * `while (cond) { ... }`.
///   * `repeat (count) { ... }`.
///   * `do { ... } until (cond);`.
///
/// Other lines inside the block are handed to `parse_statement` so
/// `var` / `val` / `return` / `throw` / `assert` / bare assignment /
/// `<call>(...)` expression statements all surface.
fn parse_block(lines: &[&str], start: usize) -> (Vec<Statement>, usize) {
    let mut body = Vec::new();
    let mut idx = start;
    while idx < lines.len() {
        let raw_line = lines[idx];
        let trimmed = raw_line.trim();
        let line_num = (idx + 1) as u32;

        // Any line that starts with `}` closes the current block.
        // The trailing tokens (e.g. `} else if (cond) {` /
        // `} else {` / `} until (cond);`) are inspected by the
        // higher-level handler that originally called us so it can
        // chain the next block in the same construct.  We do NOT fall
        // through to statement parsing for these lines — that would
        // misclassify them as noise expressions.
        if trimmed.starts_with('}') {
            return (body, idx);
        }

        // `if (cond) {` opens a then-block; we then look for chained
        // `else if (cond) {` / `else {` clauses and fold them into
        // the same If node.
        if let Some(cond) = strip_block_header(trimmed, "if") {
            let (then_block, then_end) = parse_block(lines, idx + 1);
            // Probe for trailing `else` / `else if` clauses.  The
            // `}` line may carry a trailing `else if (...)` /
            // `else {` token (e.g. `} else if (raw == 0) {`); fall
            // back to the next line for the `else { ... }` form.
            let (else_block, advance_to) = parse_else_clauses(lines, then_end);
            body.push(Statement::If {
                cond,
                then_block,
                else_block,
                line: line_num,
            });
            idx = advance_to + 1;
            continue;
        }

        if let Some(cond) = strip_block_header(trimmed, "while") {
            let (loop_body, end) = parse_block(lines, idx + 1);
            body.push(Statement::While {
                cond,
                body: loop_body,
                line: line_num,
            });
            idx = end + 1;
            continue;
        }

        if let Some(count_expr) = strip_block_header(trimmed, "repeat") {
            let (loop_body, end) = parse_block(lines, idx + 1);
            body.push(Statement::Repeat {
                count_expr,
                body: loop_body,
                line: line_num,
            });
            idx = end + 1;
            continue;
        }

        // `match (scrutinee) {` opens a pattern-matching dispatch.
        // Each line inside is one arm of the form
        // `Constructor => { ... };` or `Constructor(payload) => { ... };`.
        // The arm body itself is parsed via `parse_block` recursively.
        if let Some(scrutinee) = strip_block_header(trimmed, "match") {
            let (arms, end) = parse_match_arms(lines, idx + 1);
            body.push(Statement::Match {
                scrutinee,
                arms,
                line: line_num,
            });
            idx = end + 1;
            continue;
        }

        // `do {` opens a loop body that ends with `} until (cond);`.
        // The `}` line itself carries the `until (cond);` suffix that
        // we need to capture as the loop's condition.
        if trimmed == "do" || trimmed == "do {" {
            let (loop_body, end_line) = parse_block(lines, idx + 1);
            // The closing `}` may have a trailing `until (cond);`.
            let close_line = lines[end_line].trim();
            // Strip the leading `}`, then `until`, then the
            // parenthesised condition.
            let after_brace = close_line.strip_prefix('}').unwrap_or(close_line).trim();
            let cond = if let Some(rest) = after_brace.strip_prefix("until") {
                let rest = rest.trim();
                rest.strip_prefix('(')
                    .and_then(|r| r.rfind(')').map(|p| &r[..p]))
                    .map(|c| c.trim().to_string())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            body.push(Statement::DoUntil {
                body: loop_body,
                cond,
                line: line_num,
            });
            idx = end_line + 1;
            continue;
        }

        // Fall back to statement parsing for non-block lines.
        // Multi-line literal support: if the trimmed line opens a
        // bracket pair (`(`, `[`, `{`) that is not closed on the same
        // line, join successive lines until the brackets balance.  This
        // lets `var p: Point = Point {\n    x: 3,\n    y: 4\n};` parse
        // as a single VarBinding whose RHS is the equivalent
        // single-line struct literal.  We only consume continuation
        // lines (no `}`-only lines that would close an enclosing
        // block); the join stops at the line whose net depth returns to
        // zero.
        let (joined, lines_consumed) = gather_logical_line(lines, idx);
        if lines_consumed > 1 {
            if let Some(stmt) = parse_statement(&joined, line_num) {
                body.push(stmt);
            }
            idx += lines_consumed;
            continue;
        }
        if let Some(stmt) = parse_statement(trimmed, line_num) {
            body.push(stmt);
        }
        idx += 1;
    }
    (body, idx)
}

/// Track bracket depth across a starting line and return the joined
/// text plus the number of source lines consumed.  Returns
/// `(<single-line>, 1)` when the starting line's bracket depth is
/// already balanced (the common case); otherwise keeps appending
/// successive lines until the running depth returns to zero (or we
/// hit a line that would CLOSE a higher-level block — `}` at depth 0
/// — in which case we stop early to avoid swallowing the enclosing
/// block).
///
/// Used by `parse_block` to support multi-line struct / tuple
/// literals (`Point {\n    x: 3,\n    y: 4\n};` and
/// `(\n    a,\n    b,\n    c\n)`) that the strict
/// `parse_statement` path would otherwise reject as unclosed
/// expressions.
fn gather_logical_line(lines: &[&str], start: usize) -> (String, usize) {
    let first = lines[start].trim();
    let depth = bracket_depth(first);
    if depth == 0 {
        return (first.to_string(), 1);
    }
    let mut joined = first.to_string();
    let mut running = depth;
    let mut consumed = 1usize;
    let mut i = start + 1;
    while i < lines.len() && running != 0 {
        let next = lines[i].trim();
        // Don't swallow an enclosing block's closing brace.  A standalone
        // `}` at the start of a line drops the running depth by 1; we
        // only follow it if our current literal is still unbalanced
        // (running > 0), which is exactly the multi-line literal case.
        joined.push(' ');
        joined.push_str(next);
        running += bracket_depth(next);
        consumed += 1;
        i += 1;
        if running == 0 {
            break;
        }
    }
    (joined, consumed)
}

/// Net bracket-depth change across a single line, counting `(`, `[`,
/// and `{` as +1 and the matching closers as -1.  Strings and comments
/// are NOT special-cased — the recorder's source corpus is small and
/// hand-written, so the simpler accounting is sufficient.
fn bracket_depth(line: &str) -> i32 {
    let mut d = 0i32;
    for &b in line.as_bytes() {
        match b {
            b'(' | b'[' | b'{' => d += 1,
            b')' | b']' | b'}' => d -= 1,
            _ => {}
        }
    }
    d
}

/// Parse zero or more `else` / `else if` clauses that may follow an
/// `if` block's closing `}`.  Returns the chained `else_block` (which
/// is either empty, a single-element `Vec` containing another `If`,
/// or the body of the terminal plain `else { ... }`) plus the line
/// index where the chain ends (so the caller resumes from
/// `end + 1`).
fn parse_else_clauses(lines: &[&str], close_idx: usize) -> (Vec<Statement>, usize) {
    let close_line = lines[close_idx].trim();
    // Case 1: `} else if (cond) {` on the same line.
    if let Some(rest) = close_line.strip_prefix('}') {
        let rest = rest.trim();
        if let Some(cond) = rest
            .strip_prefix("else if")
            .or_else(|| rest.strip_prefix("else  if"))
        {
            // Recover the parenthesised condition.
            let cond_text = strip_paren_block_header(cond.trim());
            if let Some(cond) = cond_text {
                let (then_block, end) = parse_block(lines, close_idx + 1);
                let line = (close_idx + 1) as u32;
                let (chained_else, end2) = parse_else_clauses(lines, end);
                return (
                    vec![Statement::If {
                        cond,
                        then_block,
                        else_block: chained_else,
                        line,
                    }],
                    end2,
                );
            }
        }
        if rest == "else {" || rest == "else{" {
            let (else_block, end) = parse_block(lines, close_idx + 1);
            return (else_block, end);
        }
    }
    // Case 2: `}` on one line, `else if (...)` / `else {` on the next.
    if close_idx + 1 < lines.len() {
        let next = lines[close_idx + 1].trim();
        if let Some(cond) = next
            .strip_prefix("else if")
            .or_else(|| next.strip_prefix("else  if"))
        {
            let cond_text = strip_paren_block_header(cond.trim());
            if let Some(cond) = cond_text {
                let (then_block, end) = parse_block(lines, close_idx + 2);
                let line = (close_idx + 2) as u32;
                let (chained_else, end2) = parse_else_clauses(lines, end);
                return (
                    vec![Statement::If {
                        cond,
                        then_block,
                        else_block: chained_else,
                        line,
                    }],
                    end2,
                );
            }
        }
        if next == "else {" || next == "else{" {
            let (else_block, end) = parse_block(lines, close_idx + 2);
            return (else_block, end);
        }
    }
    (Vec::new(), close_idx)
}

/// Parse the body of a `match (scrutinee) { ... }` block.  Each arm
/// is one source line of the shape:
///
///   `Constructor => { <stmt>; <stmt>; };`
///   `Constructor(payload) => { <stmt>; ... };`
///
/// Multi-line arm bodies are also accepted (the joiner gathers
/// continuations until the brace pair balances).  Returns the
/// collected `MatchArm`s plus the line index of the closing `}`.
///
/// The recorder only consumes one statement per arm body in
/// practice (the canonical shape is `Active(n) => { result = n; };`),
/// but the parser is happy to take a multi-statement arm — the
/// runtime arm-execution path walks the full statement list.
fn parse_match_arms(lines: &[&str], start: usize) -> (Vec<MatchArm>, usize) {
    let mut arms = Vec::new();
    let mut idx = start;
    while idx < lines.len() {
        let trimmed = lines[idx].trim();
        if trimmed.starts_with('}') {
            return (arms, idx);
        }
        if trimmed.is_empty() {
            idx += 1;
            continue;
        }
        // Gather any continuation lines so a multi-line arm body
        // (`Active(n) => {\n    result = n;\n};`) joins into a
        // single logical line.
        let (joined, consumed) = gather_logical_line(lines, idx);
        let line_num = (idx + 1) as u32;
        if let Some(arm) = parse_match_arm(&joined, line_num) {
            arms.push(arm);
        }
        idx += consumed;
    }
    (arms, idx)
}

/// Parse a single match arm of the form
/// `Constructor[(<binding>)] => { <body> };` (the trailing `;` is
/// optional).  Returns `None` if the line doesn't match.
fn parse_match_arm(line: &str, line_num: u32) -> Option<MatchArm> {
    let s = line.trim().trim_end_matches(';').trim();
    let arrow = s.find("=>")?;
    let lhs = s[..arrow].trim();
    let rhs = s[arrow + 2..].trim();
    // LHS shape: `Constructor` or `Constructor(<binding>)`.
    let (constructor, payload_binding) = if let Some(paren_open) = lhs.find('(') {
        let ctor = lhs[..paren_open].trim().to_string();
        let inner = lhs[paren_open + 1..].trim_end_matches(')').trim();
        if !is_simple_identifier(inner) {
            return None;
        }
        (ctor, Some(inner.to_string()))
    } else {
        (lhs.to_string(), None)
    };
    if !is_simple_identifier(&constructor) {
        return None;
    }
    // RHS: must be a `{ ... }` brace block.  Strip the outer braces
    // and parse the inner statements via the same per-line driver.
    let inner = rhs.strip_prefix('{')?.trim();
    let inner = inner.strip_suffix('}')?.trim();
    let mut body = Vec::new();
    for stmt_text in inner.split(';') {
        let stmt_text = stmt_text.trim();
        if stmt_text.is_empty() {
            continue;
        }
        // Re-attach the trailing `;` so `parse_statement` recognises
        // the shape (it strips it itself, but several arms only
        // accept the `<...>;` form).
        let with_semi = format!("{stmt_text};");
        if let Some(stmt) = parse_statement(&with_semi, line_num) {
            body.push(stmt);
        }
    }
    Some(MatchArm {
        constructor,
        payload_binding,
        body,
        line: line_num,
    })
}

/// Recognise a block-introducing line of the shape
/// `<keyword> (<expr>) {` and return the parenthesised expression.
/// Returns `None` if the line doesn't match the shape exactly.
fn strip_block_header(line: &str, keyword: &str) -> Option<String> {
    let rest = line.strip_prefix(keyword)?.trim_start();
    let rest = rest.strip_prefix('(')?;
    // Find the matching close paren at depth 0; everything after
    // must be `{` (optionally with whitespace).
    let mut depth = 1i32;
    let mut close: Option<usize> = None;
    let bytes = rest.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let cond = rest[..close].trim().to_string();
    let after = rest[close + 1..].trim();
    if after != "{" {
        return None;
    }
    Some(cond)
}

/// Strip a `(<expr>) {` suffix and return `<expr>`.  Used to recover
/// the condition of an `else if` clause whose preceding tokens have
/// already been consumed.
fn strip_paren_block_header(rest: &str) -> Option<String> {
    let rest = rest.strip_prefix('(')?;
    let mut depth = 1i32;
    let mut close: Option<usize> = None;
    let bytes = rest.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let cond = rest[..close].trim().to_string();
    let after = rest[close + 1..].trim();
    if after != "{" {
        return None;
    }
    Some(cond)
}

/// Scan a Tolk source for `type X = A | B | C;` union declarations
/// and return the set of right-hand-side variant names.  Each name
/// is treated as a variant constructor by the value-emission path:
/// when a constructor with one of these names appears (e.g.
/// `Active { n: 7 }`), the recorder emits `ValueRecord::Variant`
/// instead of `ValueRecord::Struct`.  Whitespace inside the union
/// body is normalised; trailing semicolons are tolerated.  Names
/// must be simple identifiers (Tolk's variant tags are constructor
/// names, not parameterised types).
fn parse_variant_constructors(source: &str) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    for raw in source.lines() {
        let line = raw.trim();
        let after_type = match line.strip_prefix("type ") {
            Some(s) => s,
            None => continue,
        };
        let eq_pos = match after_type.find('=') {
            Some(p) => p,
            None => continue,
        };
        let rhs = after_type[eq_pos + 1..].trim().trim_end_matches(';').trim();
        for part in rhs.split('|') {
            let name = part.trim();
            // Tolk allows `Active(int)` style payload signatures in
            // the union; we strip everything past the first `(`.
            let name = name.split('(').next().unwrap_or(name).trim();
            if !name.is_empty() && is_simple_identifier(name) {
                out.insert(name.to_string());
            }
        }
    }
    out
}

/// Recognise an optional `(self <Type>)` receiver prefix on a `fun `
/// declaration tail.  Returns `(<Type>, <rest-after-receiver>)` when
/// the prefix matches, or `(None, <unchanged-tail>)` when the
/// declaration doesn't carry one.  Tolk's exact source-level shape is
/// `fun (self Bag) length(): int { ... }` — the parser consumes the
/// `(self Bag) ` segment so the downstream "find name + params"
/// pipeline sees the conventional `length(): int { ... }` tail.
fn parse_receiver_prefix(rest: &str) -> (Option<String>, &str) {
    let rest = rest.trim_start();
    let inner_start = match rest.strip_prefix('(') {
        Some(s) => s,
        None => return (None, rest),
    };
    let close_pos = match inner_start.find(')') {
        Some(p) => p,
        None => return (None, rest),
    };
    let inner = inner_start[..close_pos].trim();
    let mut parts = inner.split_whitespace();
    let head = match parts.next() {
        Some(h) => h,
        None => return (None, rest),
    };
    if head != "self" {
        return (None, rest);
    }
    let type_name = match parts.next() {
        Some(t) => t.to_string(),
        None => return (None, rest),
    };
    if parts.next().is_some() {
        return (None, rest);
    }
    let after = inner_start[close_pos + 1..].trim_start();
    (Some(type_name), after)
}

/// Convert a value to the Tolk type a binding declares: a plain `Int`
/// becomes `Value::Coin` for `coin` and `Value::Address` (workchain 0,
/// the int as the hash) for `address`, a `Value::Coin` becomes a plain
/// `Int` for `int`, a `T?` that holds a value gives up that value for a
/// declared non-nullable built-in type (`int`, `coin`, `address`,
/// `cell`, `slice`, `builder`), and any value becomes a
/// `Value::Nullable` for a nullable `T?` (`null` as its null case, any
/// other value converted to `T` as its non-null case).  Every other
/// declared type and value passes through unchanged.  Applied to typed
/// bindings and to later assignments to them, to call actuals against
/// their formal's declared type, and to return values against the
/// function's declared return type.
fn lift_to_declared_type(type_name: &str, value: Value) -> Value {
    if let Some(inner) = type_name.trim().strip_suffix('?') {
        let inner = inner.trim();
        return match value {
            Value::Null => Value::Nullable {
                inner: inner.to_string(),
                value: None,
            },
            nullable @ Value::Nullable { .. } => nullable,
            other => Value::Nullable {
                inner: inner.to_string(),
                value: Some(Box::new(lift_to_declared_type(inner, other))),
            },
        };
    }
    match (type_name, value) {
        ("address", Value::Int(i)) => Value::Address {
            workchain: 0,
            hash: i,
        },
        ("coin", Value::Int(i)) => Value::Coin(i),
        ("int", Value::Coin(i)) => Value::Int(i),
        // A generic struct's literal written without its type
        // arguments takes the instantiation the binding declares.
        (declared, Value::Struct { type_name, fields })
            if declared != type_name && strip_generic_args(declared) == type_name =>
        {
            Value::Struct {
                type_name: declared.to_string(),
                fields,
            }
        }
        (
            "int" | "coin" | "address" | "cell" | "slice" | "builder",
            Value::Nullable { value: Some(v), .. },
        ) => lift_to_declared_type(type_name, *v),
        (_, value) => value,
    }
}

/// The type an untyped binding takes from its first value, for the
/// kinds a later assignment must keep: an `int`, a `T?`, a `coin`, an
/// `address`.  Every other value leaves the binding without a recorded
/// type.
fn inferred_type_of(value: &Value) -> Option<String> {
    match value {
        Value::Int(_) => Some("int".to_string()),
        Value::Nullable { inner, .. } => Some(format!("{inner}?")),
        Value::Coin(_) => Some("coin".to_string()),
        Value::Address { .. } => Some("address".to_string()),
        _ => None,
    }
}

/// What TVM hands a message hook, read from the contract context in
/// c7: the contract's balance, the message's value (0 for an external
/// message), the message's sender and the contract's own address, its
/// destination, each address as (workchain, account id).
struct HookMessage {
    balance: i64,
    value: i64,
    sender: (i64, i64),
    address: (i64, i64),
}

/// The 4 flag bits that open an internal message's header
/// (`int_msg_info$0 ihr_disabled:Bool bounce:Bool bounced:Bool`): IHR
/// disabled and bounceable, as a wallet sends a message to a contract,
/// and not itself a bounce.
const INTERNAL_MESSAGE_FLAGS: i64 = 0b0110;

/// The message cell TVM hands a hook, as far as the recorder models it:
/// the header's flags (`INTERNAL_MESSAGE_FLAGS`), source address (the
/// sender), destination address (the contract) and value, in that
/// order, so the usual parse — `loadUint(4)` for the flags, then
/// `loadAddress()` for the sender — reads them back.  The fees and
/// timestamps that follow in a real header are not modelled (a load
/// past the value reads 0), nor is an external message's own header:
/// it gets the same one, with no value.
fn message_cell(message: &HookMessage) -> CellData {
    CellData {
        items: vec![
            CellItem::Int(INTERNAL_MESSAGE_FLAGS),
            CellItem::Address {
                workchain: message.sender.0,
                hash: message.sender.1,
            },
            CellItem::Address {
                workchain: message.address.0,
                hash: message.address.1,
            },
            CellItem::Coins(message.value),
        ],
        refs: Vec::new(),
    }
}

/// The actuals of a message hook.  TVM calls `onInternalMessage` /
/// `onExternalMessage` with four values on the stack, the body on top:
/// the contract's balance, the message's value, the full message cell
/// and the body slice.  A hook declares the top N of them
/// (`onInternalMessage(msgBody: slice)` takes the body alone), so its
/// formal `i` of `N` takes slot `4 - N + i`:
///
///   * the balance and the value as `coin` (an `int` formal takes them
///     as an `int`);
///   * the full message as a cell holding its header (see
///     `message_cell`);
///   * the body as a slice whose first item is `msg_op_code` when the
///     multi-message dispatcher threads one (see `evaluate_program`),
///     so `msgBody.loadInt(32)` routes each message to its own branch,
///     and empty otherwise.
///
/// A formal whose declared type cannot hold its slot's value (an `int`
/// in the body's slot), or that lies below the four slots, takes its
/// type's zero.
fn synthesize_entry_args(
    params: &[(String, String)],
    message: &HookMessage,
    msg_op_code: Option<i64>,
) -> Vec<Value> {
    let count = params.len();
    params
        .iter()
        .enumerate()
        .map(|(idx, (_, ty))| {
            let slot_value = match (idx + 4).checked_sub(count) {
                Some(0) => Some(Value::Coin(message.balance)),
                Some(1) => Some(Value::Coin(message.value)),
                Some(2) => Some(Value::Cell(message_cell(message))),
                Some(3) => Some(Value::Slice {
                    data: CellData {
                        items: msg_op_code.map(CellItem::Int).into_iter().collect(),
                        refs: Vec::new(),
                    },
                    pos: 0,
                    ref_pos: 0,
                }),
                _ => None,
            };
            match slot_value {
                Some(value) if declared_type_holds(ty, &value) => lift_to_declared_type(ty, value),
                _ => zero_of_type(ty),
            }
        })
        .collect()
}

/// Whether a formal declared `type_name` can take `value`: `int` and
/// `coin` take a coin amount, `cell` a cell, `slice` a slice.  A name
/// the recorder does not model (an alias) takes any value.
fn declared_type_holds(type_name: &str, value: &Value) -> bool {
    match (type_name, value) {
        ("int" | "coin", Value::Coin(_)) => true,
        ("cell", Value::Cell(_)) => true,
        ("slice", Value::Slice { .. }) => true,
        ("int" | "coin" | "cell" | "slice" | "builder" | "address" | "bool", _) => false,
        _ => true,
    }
}

/// A declared type's zero value: `0` for `int` (and any name the
/// recorder does not model), `0` nanotons for `coin`, the address
/// `0:0`, and an empty cell, slice or builder.
fn zero_of_type(type_name: &str) -> Value {
    match type_name {
        "coin" => Value::Coin(0),
        "address" => Value::Address {
            workchain: 0,
            hash: 0,
        },
        "cell" => Value::Cell(CellData::default()),
        "slice" => Value::Slice {
            data: CellData::default(),
            pos: 0,
            ref_pos: 0,
        },
        "builder" => Value::Builder(CellData::default()),
        _ => Value::Int(0),
    }
}

/// Parse the optional `// @recorder:messages <int> <int> ...`
/// directive that opts a fixture into the multi-message dispatcher.
/// Returns `Some(vec![op0, op1, ...])` when the directive is
/// present and parses cleanly, `None` otherwise (the single-shot
/// path).  Each integer literal can be decimal (`1`), hex
/// (`0x01`), or negative (`-1`).
///
/// The directive lives inside the entry-file source text (passed in
/// verbatim).  Whitespace separates the op codes; commas and
/// trailing punctuation are tolerated.
fn parse_multi_message_directive(source: Option<&str>) -> Option<Vec<i64>> {
    let source = source?;
    // The `@recorder:messages` directive lives on the first source
    // line by convention -- earlier code used a `for line in
    // source.lines()` loop but the inner `?` short-circuits the
    // whole function on the first non-matching line, so only line 1
    // was ever inspected.  Encode that semantic directly.
    let line = source.lines().next()?;
    let trimmed = line.trim_start();
    let body = trimmed
        .strip_prefix("//")
        .or_else(|| trimmed.strip_prefix(";;"))?
        .trim_start();
    let body = body.strip_prefix("@recorder:messages")?.trim();
    let mut codes = Vec::new();
    for tok in body.split(|c: char| c.is_whitespace() || c == ',') {
        let tok = tok.trim();
        if tok.is_empty() {
            continue;
        }
        let parsed = if let Some(hex) = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X")) {
            i64::from_str_radix(hex, 16).ok()
        } else {
            tok.parse::<i64>().ok()
        };
        codes.push(parsed?);
    }
    Some(codes)
}

/// Parse a parameter list string like "a: int, b: int" into (name, type) pairs.
fn parse_param_list(params_str: &str) -> Vec<(String, String)> {
    let params_str = params_str.trim();
    if params_str.is_empty() {
        return vec![];
    }

    params_str
        .split(',')
        .filter_map(|param| {
            let param = param.trim();
            if let Some(colon_pos) = param.find(':') {
                let name = param[..colon_pos].trim().to_string();
                let type_name = param[colon_pos + 1..].trim().to_string();
                if !name.is_empty() && !type_name.is_empty() {
                    Some((name, type_name))
                } else {
                    None
                }
            } else {
                None
            }
        })
        .collect()
}

/// Parse a single statement from a line of Tolk code.
fn parse_statement(line: &str, line_num: u32) -> Option<Statement> {
    let trimmed = line.trim();

    // var/val binding.  Two accepted shapes:
    //   * `var <name>: <type> = <expr>;` / `val <name>: <type> = <expr>;`
    //   * `var <name> = <expr>;` (typeless — Tolk allows this for
    //     Cell / Slice / Builder bindings; the recorder defaults the
    //     declared type to `int` for trace emission so the value still
    //     round-trips through `register_variable_with_full_value`).
    //
    // To distinguish the two we look at whether a `:` precedes the
    // first top-level `=` sign.  If yes, the type annotation lives
    // between them; if no, the binding is typeless.
    if let Some(after_keyword) = trimmed
        .strip_prefix("var ")
        .or_else(|| trimmed.strip_prefix("val "))
    {
        if let Some(eq_pos) = find_top_level_assign(after_keyword) {
            let lhs = after_keyword[..eq_pos].trim();
            let expr = after_keyword[eq_pos + 1..]
                .trim()
                .trim_end_matches(';')
                .trim()
                .to_string();
            if !expr.is_empty() {
                if let Some(colon_pos) = lhs.find(':') {
                    let name = lhs[..colon_pos].trim().to_string();
                    let type_name = lhs[colon_pos + 1..].trim().to_string();
                    if !name.is_empty() && !type_name.is_empty() {
                        return Some(Statement::VarBinding {
                            name,
                            type_name: Some(type_name),
                            expr,
                            line: line_num,
                        });
                    }
                } else {
                    let name = lhs.to_string();
                    if !name.is_empty() && is_simple_identifier(&name) {
                        return Some(Statement::VarBinding {
                            name,
                            type_name: None,
                            expr,
                            line: line_num,
                        });
                    }
                }
            }
        }
    }

    // return statement: `return <expr>;`
    if let Some(rest) = trimmed.strip_prefix("return ") {
        let expr = rest.trim().trim_end_matches(';').trim().to_string();
        if !expr.is_empty() {
            return Some(Statement::Return {
                expr,
                line: line_num,
            });
        }
    }

    // throw statement: `throw <code>;` (Tolk's program-level
    // exception marker).  We preserve the raw code expression so the
    // emitted Error io_event can carry it verbatim.
    if let Some(rest) = trimmed.strip_prefix("throw ") {
        let code = rest.trim().trim_end_matches(';').trim().to_string();
        if !code.is_empty() {
            return Some(Statement::Throw {
                code,
                line: line_num,
            });
        }
    }

    // throwIf / throwUnless: `throwIf(<code>, <cond>);` and
    // `throwUnless(<code>, <cond>);` — Tolk's gated-throw guard idiom
    // (the pervasive shape behind `throwIf(40, recipient == sender);`
    // and `throwUnless(36, msg::value() >= price);` in real-world
    // contracts), plus the FunC-era spellings `throw_if(...)` /
    // `throw_unless(...)`.  All must evaluate the condition at
    // runtime and only fire the matching Error io_event when the gate
    // trips; implementation lives in the `Statement::GatedThrow` arm
    // of `execute_statement`.  Be lenient about whitespace between the
    // function name and the opening paren so both `throwIf(...)` and
    // `throwIf (...)` parse.
    for (spelling, mode) in [
        ("throwIf", GateMode::If),
        ("throwUnless", GateMode::Unless),
        ("throw_if", GateMode::If),
        ("throw_unless", GateMode::Unless),
    ] {
        let Some(rest) = trimmed
            .strip_prefix(spelling)
            .and_then(|r| r.trim_start().strip_prefix('('))
        else {
            continue;
        };
        // Strip the trailing `);` (and any extra semicolons) so
        // we're left with the bare arg pair.  Only the guard's own
        // closing paren goes: a condition ending in a call
        // (`has_at_least(balance, price))`) keeps its own.
        let body = rest.trim().trim_end_matches(';').trim();
        let inner = body.strip_suffix(')').unwrap_or(body).trim();
        // Split on the FIRST top-level comma — the first arg is
        // the error code, the second is the condition expression
        // (which may itself contain commas inside calls, e.g.
        // `throwUnless(36, has_at_least(balance, price))`).
        let parts = split_top_level_commas(inner);
        if parts.len() >= 2 {
            let code = parts[0].trim().to_string();
            let condition = parts[1..].join(", ").trim().to_string();
            if !code.is_empty() && !condition.is_empty() {
                return Some(Statement::GatedThrow {
                    code,
                    condition,
                    mode,
                    spelling,
                    line: line_num,
                });
            }
        }
    }

    // bare assignment: `<name> = <expr>;`.  The LHS must be a simple
    // identifier (loop counters, accumulators, branch-arm sinks); we
    // do not support qualified or indexed targets here because the
    // env is a flat `HashMap<String, Value>`.  Compound operators
    // (`+=`, `-=`, …) are normalised to plain `=` by their respective
    // parse arms; a bare `=` line with an identifier LHS is the only
    // shape recognised here.
    if let Some(eq_pos) = find_top_level_assign(trimmed) {
        let lhs = trimmed[..eq_pos].trim();
        let rhs = trimmed[eq_pos + 1..]
            .trim()
            .trim_end_matches(';')
            .trim()
            .to_string();
        if is_simple_identifier(lhs) && !rhs.is_empty() {
            return Some(Statement::Assign {
                name: lhs.to_string(),
                expr: rhs,
                line: line_num,
            });
        }
    }

    // assert statement: `assert (<cond>, <code>);` — Tolk's runtime
    // assertion.  Be lenient about leading whitespace between
    // `assert` and the opening paren so both `assert(...)` and
    // `assert (...)` parse.
    if let Some(rest) = trimmed
        .strip_prefix("assert(")
        .or_else(|| trimmed.strip_prefix("assert ("))
    {
        // Strip a trailing `);` (and surrounding semicolons) so we're
        // left with the bare arg list.
        let inner = rest
            .trim()
            .trim_end_matches(';')
            .trim()
            .trim_end_matches(')')
            .trim();
        // Split into `<cond>, <code>` on the *last* comma so a
        // condition containing nested commas (e.g. `f(a, b) > 0`)
        // still produces a sensible code.
        if let Some(comma_pos) = inner.rfind(',') {
            let condition = inner[..comma_pos].trim().to_string();
            let code = inner[comma_pos + 1..].trim().to_string();
            if !condition.is_empty() && !code.is_empty() {
                return Some(Statement::Assert {
                    condition,
                    code,
                    line: line_num,
                });
            }
        }
    }

    // Expression statement: a bare `<call>(...);` line invoked for
    // its side effect.  Used by `set_data(c);` and similar storage-
    // mutation calls.  We only register lines whose stripped form
    // looks like a function call (ends with `)` after stripping the
    // trailing semicolon) so we don't accidentally swallow noise.
    let body = trimmed.trim_end_matches(';').trim();
    if body.ends_with(')') && body.contains('(') && !body.starts_with('{') {
        return Some(Statement::ExprStatement {
            expr: body.to_string(),
            line: line_num,
        });
    }

    None
}

/// Find the position of the first top-level `=` sign that is NOT part
/// of a comparison / equality / inequality operator (`==`, `!=`,
/// `<=`, `>=`).  Returns `None` if no such sign exists.
fn find_top_level_assign(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0i32;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'=' if depth == 0 => {
                // Skip `==`.
                let next = bytes.get(i + 1).copied();
                if next == Some(b'=') {
                    i += 2;
                    continue;
                }
                // Skip `!=`, `<=`, `>=`.
                let prev = if i == 0 { None } else { Some(bytes[i - 1]) };
                if prev == Some(b'!')
                    || prev == Some(b'<')
                    || prev == Some(b'>')
                    || prev == Some(b'=')
                {
                    i += 1;
                    continue;
                }
                return Some(i);
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Check if an expression is a simple function call like `compute()`.
/// Returns the function name if so.
///
/// Retained for unit-test coverage of the legacy zero-arg recognition
/// path; production call sites use `parse_call_with_args` so they can
/// thread positional arguments through to the callee (see the M10
/// `arg_passing_test.tolk` fixture).
#[cfg(test)]
fn parse_function_call(expr: &str) -> Option<String> {
    let expr = expr.trim();
    if let Some(name) = expr.strip_suffix("()") {
        let name = name.trim();
        if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return Some(name.to_string());
        }
    }
    None
}

/// The position of the `(` that opens the argument list of a call
/// expression ending in `)`: walk from the right counting parens; the
/// `(` that brings the depth back to zero is the splitter.  `None`
/// when `expr` does not end in a balanced `(...)`.
fn call_open_paren(expr: &str) -> Option<usize> {
    if !expr.ends_with(')') {
        return None;
    }
    let bytes = expr.as_bytes();
    let mut depth = 0i32;
    for i in (0..bytes.len()).rev() {
        match bytes[i] {
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Apply a frame's type-parameter substitution to a type: every type
/// parameter it names is replaced, at any depth (`T` → `coin`,
/// `Box<T>` → `Box<coin>`, `T?` → `coin?`).
fn substitute_type(ty: &str, subst: &HashMap<String, String>) -> String {
    let ty = ty.trim();
    if subst.is_empty() {
        return ty.to_string();
    }
    let mut out = String::with_capacity(ty.len());
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        match subst.get(word.as_str()) {
            Some(concrete) => out.push_str(concrete),
            None => out.push_str(word),
        }
        word.clear();
    };
    for c in ty.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// The explicit type arguments of a call (`max<coin>(120, 300)` →
/// `["coin"]`); empty for a call without them.
fn call_type_args(expr: &str) -> Vec<String> {
    let expr = expr.trim();
    match call_open_paren(expr) {
        Some(open) => generic_args(&expr[..open]),
        None => Vec::new(),
    }
}

/// Parse a top-level call shape `<ident>(<args>)` into the function
/// name plus a `Vec<String>` of trimmed argument expressions.  Returns
/// `None` for non-call expressions, or when the identifier portion
/// contains anything other than the usual `[A-Za-z_][A-Za-z0-9_]*`
/// alphabet (so we don't accidentally match `a + b()` as a call to
/// `a + b`).
fn parse_call_with_args(expr: &str) -> Option<(&str, Vec<String>)> {
    let expr = expr.trim();
    let open = call_open_paren(expr)?;
    let raw_name = expr[..open].trim();
    if raw_name.is_empty() {
        return None;
    }
    // Tolk's monomorphised call-site syntax is `max<int>(3, 5)` —
    // strip the trailing `<...>` group so the lookup matches the
    // declared `max(...)`.  See `strip_generic_args` for the
    // semantics; non-generic call sites pass through unchanged.
    let name = strip_generic_args(raw_name);
    if !name.chars().all(|c| c.is_alphanumeric() || c == '_')
        || !name
            .chars()
            .next()
            .map(|c| c.is_alphabetic() || c == '_')
            .unwrap_or(false)
    {
        return None;
    }
    let inner = &expr[open + 1..expr.len() - 1];
    let args = if inner.trim().is_empty() {
        Vec::new()
    } else {
        split_top_level_commas(inner)
    };
    Some((name, args))
}

/// Parse a method-call shape `<lhs>.<method>(<args>)` into
/// `(<lhs-expr>, <method-name>, <arg-strings>)`.  The split point is
/// the rightmost top-level dot that precedes a `<method>(<args>)`
/// call segment, so chained calls like `beginCell().storeInt(42, 32)
/// .endCell()` parse as `(beginCell().storeInt(42, 32), endCell, [])`
/// and the LHS recurses through the same resolver.
fn parse_method_call(expr: &str) -> Option<(&str, &str, Vec<String>)> {
    let expr = expr.trim();
    if !expr.ends_with(')') {
        return None;
    }
    // Find the matching open paren (the one that pairs with the final `)`).
    let bytes = expr.as_bytes();
    let mut depth = 0i32;
    let mut open_pos: Option<usize> = None;
    for i in (0..bytes.len()).rev() {
        match bytes[i] {
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    open_pos = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let open = open_pos?;
    // The character immediately before the `(` must end a method
    // identifier; we then walk left to the dot.
    let pre_call = expr[..open].trim_end();
    let dot_pos = pre_call.rfind('.')?;
    // A generic method's type arguments (`get<int>`) name the type of
    // its result, which the value it reads already carries.
    let method = strip_generic_args(&pre_call[dot_pos + 1..]);
    if method.is_empty()
        || !method.chars().all(|c| c.is_alphanumeric() || c == '_')
        || !method
            .chars()
            .next()
            .map(|c| c.is_alphabetic() || c == '_')
            .unwrap_or(false)
    {
        return None;
    }
    // The dot we found must be at top level (depth 0) in the original
    // expression — otherwise we'd be slicing in the middle of a
    // parenthesised arg.
    let dot_abs = dot_pos;
    let prefix_bytes = &expr.as_bytes()[..dot_abs];
    let mut d = 0i32;
    for &b in prefix_bytes {
        match b {
            b'(' | b'[' | b'{' => d += 1,
            b')' | b']' | b'}' => d -= 1,
            _ => {}
        }
    }
    if d != 0 {
        return None;
    }
    let lhs = expr[..dot_abs].trim();
    // `cs.loadInt(8) * 10 + cs.loadInt(8)` ends in a method call but is
    // a sum, not a call on `cs.loadInt(8) * 10 + cs`.
    if lhs.is_empty() || !is_postfix_chain(lhs) {
        return None;
    }
    let inner = &expr[open + 1..expr.len() - 1];
    let args = if inner.trim().is_empty() {
        Vec::new()
    } else {
        split_top_level_commas(inner)
    };
    Some((lhs, method, args))
}

/// The type arguments written on a method call's name: `["coin"]` for
/// `t.get<coin>(0)`, empty when it has none.
fn method_type_args(expr: &str) -> Vec<String> {
    let expr = expr.trim();
    let Some(open) = call_open_paren(expr) else {
        return Vec::new();
    };
    let pre_call = expr[..open].trim_end();
    pre_call
        .rfind('.')
        .map(|dot| generic_args(&pre_call[dot + 1..]))
        .unwrap_or_default()
}

/// Split a string on top-level commas (commas at depth 0 across all
/// bracket flavours).  Each element is trimmed; an all-whitespace input
/// yields an empty `Vec`.
///
/// Tracks `()`, `[]`, and `{}` together so structured literals nested
/// inside an outer expression are passed through atomically.
fn split_top_level_commas(s: &str) -> Vec<String> {
    let s = s.trim();
    if s.is_empty() {
        return vec![];
    }
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                out.push(s[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim().to_string());
    out
}

/// Recognise an identifier (alphanumeric + underscore, starting with a
/// letter or underscore).  Used by `eval_expr_to_value` to short-circuit
/// the TVM round-trip when the expression is a bare variable reference
/// whose env value is already a `Value` (so structured shapes survive
/// the lookup instead of being projected to `i64` and re-lifted to
/// `Value::Int`).
fn is_simple_identifier(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() {
        return false;
    }
    let mut chars = s.chars();
    let first = chars.next().unwrap();
    if !(first.is_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_alphanumeric() || c == '_')
}

/// Strip a Tolk generic-argument suffix (`<...>`) from a function- or
/// type-name token.  Tolk's parametric polymorphism surface is
/// Rust-flavoured: `fun max<T>(...)` declares the generic helper, and
/// `max<int>(3, 5)` instantiates it with `T = int` at the call site.
/// At the recorder level we don't carry per-instantiation type info
/// (the trace's `ValueRecord` shape is a function of the runtime
/// `Value`, not the source-level type variable), so we collapse every
/// monomorphised name back to the bare ident.  This makes the lookup
/// in the function map symmetric: both `parse_functions` (declaration
/// side) and `parse_call_with_args` / `parse_struct_literal`
/// (call/literal side) call this helper before consulting the map.
///
/// We strip a single trailing `<...>` group, properly bracket-balanced
/// so we don't mis-parse a comparison like `a < b`.  Multi-arg
/// generics (`Map<K, V>`) and nested ones (`Vec<Box<int>>`) collapse
/// to the bare ident in one pass.  Returns the original token
/// unchanged if no `<` is present or the brackets don't balance.
fn strip_generic_args(s: &str) -> &str {
    let trimmed = s.trim();
    let bytes = trimmed.as_bytes();
    if !trimmed.ends_with('>') {
        return trimmed;
    }
    // Walk from the right counting `>` / `<` pairs.  The matching `<`
    // for the trailing `>` is the splitter; everything before it is
    // the bare ident.
    let mut depth = 0i32;
    let mut open_pos: Option<usize> = None;
    for i in (0..bytes.len()).rev() {
        match bytes[i] {
            b'>' => depth += 1,
            b'<' => {
                depth -= 1;
                if depth == 0 {
                    open_pos = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    match open_pos {
        Some(p) => trimmed[..p].trim_end(),
        None => trimmed,
    }
}

/// The arguments of the trailing `<...>` group that `strip_generic_args`
/// removes, split on top-level commas: `max<T>` → `["T"]`, `Map<K, V>`
/// → `["K", "V"]`, `Vec<Box<int>>` → `["Box<int>"]`.  Empty when the
/// token has no such group.
fn generic_args(s: &str) -> Vec<String> {
    let trimmed = s.trim();
    let bare = strip_generic_args(trimmed);
    let Some(inner) = trimmed[bare.len()..]
        .trim_start()
        .strip_prefix('<')
        .and_then(|r| r.strip_suffix('>'))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, c) in inner.char_indices() {
        match c {
            '<' | '(' => depth += 1,
            '>' | ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(inner[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    let last = inner[start..].trim();
    if !last.is_empty() {
        out.push(last.to_string());
    }
    out
}

/// Split `expr` at its first top-level `==` or `!=` (outside every
/// bracket): `(lhs, negated, rhs)`, both sides trimmed, with `negated`
/// set for `!=`.  `<=` / `>=` are not equalities.
fn split_top_level_equality(expr: &str) -> Option<(&str, bool, &str)> {
    let bytes = expr.as_bytes();
    let mut depth = 0i32;
    for i in 0..bytes.len().saturating_sub(1) {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'=' | b'!' if depth == 0 && bytes[i + 1] == b'=' => {
                let preceded_by_operator =
                    i > 0 && matches!(bytes[i - 1], b'<' | b'>' | b'=' | b'!');
                let followed_by_equals = bytes.get(i + 2) == Some(&b'=');
                if preceded_by_operator || followed_by_equals {
                    continue;
                }
                let (lhs, rhs) = (expr[..i].trim(), expr[i + 2..].trim());
                if lhs.is_empty() || rhs.is_empty() {
                    return None;
                }
                return Some((lhs, bytes[i] == b'!', rhs));
            }
            _ => {}
        }
    }
    None
}

/// The sub-expressions of a larger expression that the resolver must
/// evaluate before TVM's arithmetic can, as byte ranges in source order:
/// each postfix chain — an identifier followed by any `<T>` type
/// arguments, `(args)` calls and `.name` segments — that makes at least
/// one call (`t.size()`, `twice(3)`, `bag.items.size()`,
/// `t.get<int>(0)`, `make().x`); each chain whose head is bracketed
/// (`(make()).n`, `(bag.items).size()`); and each bracketed group whose
/// top level holds a lazily evaluated operator (`(a != 0 && f(1) > 0)`),
/// which runs as a whole, as does a `match (…) { … }` expression.  A
/// call's arguments belong to its range, so a call inside them is not
/// listed apart.
fn nested_call_spans(expr: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = expr.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            // A string literal: resume after its closing quote.
            i = expr[i + 1..]
                .find('"')
                .map_or(bytes.len(), |quote| i + quote + 2);
            continue;
        }
        if b == b'(' {
            if let Some(close) = matching_paren(bytes, i) {
                let mut calls = false;
                let end = postfix_tail(bytes, close + 1, &mut calls);
                if end > close + 1 || split_lazy_operator(expr[i + 1..close].trim()).is_some() {
                    spans.push(i..end);
                    i = end;
                    continue;
                }
            }
            i += 1;
            continue;
        }
        let starts_word = (b.is_ascii_alphabetic() || b == b'_')
            && (i == 0 || !(is_ident_byte(bytes[i - 1]) || bytes[i - 1] == b'.'));
        if !starts_word {
            i += 1;
            continue;
        }
        if let Some(end) = match_expression_end(bytes, i) {
            spans.push(i..end);
            i = end;
            continue;
        }
        let mut calls = false;
        let end = postfix_tail(bytes, i, &mut calls);
        if calls {
            spans.push(i..end);
        }
        i = end;
    }
    spans
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Where the postfix chain continuing at `start` ends: past the
/// identifier there, any `<T>` type arguments, `(args)` calls and
/// `.name` segments.  `calls` is set when the chain makes a call.
fn postfix_tail(bytes: &[u8], start: usize, calls: &mut bool) -> usize {
    let mut end = start;
    loop {
        while end < bytes.len() && is_ident_byte(bytes[end]) {
            end += 1;
        }
        if let Some(close) = generic_args_end(bytes, end) {
            end = close + 1;
        }
        while let Some(close) = (bytes.get(end) == Some(&b'('))
            .then(|| matching_paren(bytes, end))
            .flatten()
        {
            end = close + 1;
            *calls = true;
        }
        if bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(|&b| is_ident_byte(b)) {
            end += 1;
            continue;
        }
        return end;
    }
}

/// Where a `match (<scrutinee>) { <arms> }` expression starting at
/// `start` ends: one past its closing `}`.
fn match_expression_end(bytes: &[u8], start: usize) -> Option<usize> {
    let after = start + "match".len();
    if bytes.get(start..after) != Some(b"match".as_slice())
        || bytes.get(after).is_some_and(|&b| is_ident_byte(b))
    {
        return None;
    }
    let skip_space = |from: usize| {
        bytes[from..]
            .iter()
            .position(|b| !b.is_ascii_whitespace())
            .map(|offset| from + offset)
    };
    let open = skip_space(after).filter(|&k| bytes[k] == b'(')?;
    let close = matching_paren(bytes, open)?;
    let brace = skip_space(close + 1).filter(|&k| bytes[k] == b'{')?;
    let mut depth = 0i32;
    for (k, &b) in bytes.iter().enumerate().skip(brace) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(k + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// A `match` expression's scrutinee and its `<pattern> => <value>` arms
/// (`match (a) { 1 => 0, else => cs.loadInt(8) }`), when the whole of
/// `expr` is one.  A trailing comma after the last arm is allowed.
fn parse_match_expression(expr: &str) -> Option<(&str, Vec<(&str, &str)>)> {
    let expr = expr.trim();
    let bytes = expr.as_bytes();
    if match_expression_end(bytes, 0)? != bytes.len() {
        return None;
    }
    let open = expr.find('(')?;
    let close = matching_paren(bytes, open)?;
    let body = expr[close + 1..].trim();
    let inner = &body[1..body.len() - 1];
    let mut arms = Vec::new();
    let (mut depth, mut start) = (0i32, 0);
    // A comma after the last byte ends the last arm.
    for (k, b) in inner.bytes().chain(std::iter::once(b',')).enumerate() {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                let arm = inner[start..k].trim();
                start = k + 1;
                // An empty arm is the comma after the last one.
                if !arm.is_empty() {
                    let (pattern, value) = arm.split_once("=>")?;
                    arms.push((pattern.trim(), value.trim()));
                }
            }
            _ => {}
        }
    }
    let scrutinee = expr[open + 1..close].trim();
    (!scrutinee.is_empty() && !arms.is_empty()).then_some((scrutinee, arms))
}

/// A struct pattern of a `match` arm and the name it binds the struct's
/// first field to, for a pattern written `Ctor(name)`; any other pattern
/// binds nothing.
fn split_payload_pattern(pattern: &str) -> (&str, Option<&str>) {
    let Some((ctor, rest)) = pattern.split_once('(') else {
        return (pattern, None);
    };
    let ctor = ctor.trim();
    match rest.strip_suffix(')').map(str::trim) {
        Some(binder)
            if is_simple_identifier(strip_generic_args(ctor)) && is_simple_identifier(binder) =>
        {
            (ctor, Some(binder))
        }
        _ => (pattern, None),
    }
}

/// An operator Tolk evaluates lazily, found at the top level of an
/// expression: only the operands its result depends on run.
#[derive(Debug, PartialEq)]
enum LazyOp<'a> {
    /// `cond ? then : otherwise`
    Conditional {
        cond: &'a str,
        then: &'a str,
        otherwise: &'a str,
    },
    /// `lhs || rhs`
    Or(&'a str, &'a str),
    /// `lhs && rhs`
    And(&'a str, &'a str),
    /// `!operand`
    Not(&'a str),
}

/// The lazily evaluated operator at the top level of `expr`, the
/// loosest-binding first: a conditional `c ? a : b` (whose `b` may hold
/// another), else the first `||`, else the first `&&` (both associative,
/// so splitting at the first keeps the left-to-right order), else a `!`
/// applied to a whole operand (`!(x == null)`, `!ready`).  Brackets,
/// string literals and type arguments (`t.get<int?>(0)`) are skipped.
fn split_lazy_operator(expr: &str) -> Option<LazyOp<'_>> {
    let bytes = expr.as_bytes();
    let mut depth = 0i32;
    let (mut question, mut colon, mut or, mut and) = (None, None, None, None);
    // `?`s opened after the first one and not yet closed by a `:`.
    let mut open_questions = 0u32;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => i += bytes[i + 1..].iter().position(|&b| b == b'"')? + 1,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ if depth != 0 => {}
            b'<' => {
                if let Some(close) = generic_args_end(bytes, i) {
                    i = close;
                }
            }
            b'?' if question.is_none() => question = Some(i),
            b'?' if colon.is_none() => open_questions += 1,
            b':' if question.is_some() && colon.is_none() => {
                if open_questions == 0 {
                    colon = Some(i);
                } else {
                    open_questions -= 1;
                }
            }
            b'|' if bytes.get(i + 1) == Some(&b'|') => {
                or = or.or(Some(i));
                i += 1;
            }
            b'&' if bytes.get(i + 1) == Some(&b'&') => {
                and = and.or(Some(i));
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    if let (Some(q), Some(c)) = (question, colon) {
        let (cond, then, otherwise) = (
            expr[..q].trim(),
            expr[q + 1..c].trim(),
            expr[c + 1..].trim(),
        );
        return (!cond.is_empty() && !then.is_empty() && !otherwise.is_empty()).then_some(
            LazyOp::Conditional {
                cond,
                then,
                otherwise,
            },
        );
    }
    let operands = |pos: usize| {
        let (lhs, rhs) = (expr[..pos].trim(), expr[pos + 2..].trim());
        (!lhs.is_empty() && !rhs.is_empty()).then_some((lhs, rhs))
    };
    if let Some(pos) = or {
        return operands(pos).map(|(lhs, rhs)| LazyOp::Or(lhs, rhs));
    }
    if let Some(pos) = and {
        return operands(pos).map(|(lhs, rhs)| LazyOp::And(lhs, rhs));
    }
    let operand = expr.strip_prefix('!')?.trim();
    (!operand.is_empty() && !operand.starts_with('=') && is_postfix_chain(operand))
        .then_some(LazyOp::Not(operand))
}

/// `e` for an expression written `(e)`: one bracketed operand, not a
/// tensor `(a, b)` or the empty `()`.
fn strip_enclosing_parens(expr: &str) -> Option<&str> {
    let expr = expr.trim();
    let bytes = expr.as_bytes();
    if bytes.first() != Some(&b'(') || matching_paren(bytes, 0) != Some(bytes.len() - 1) {
        return None;
    }
    let inner = expr[1..expr.len() - 1].trim();
    (!inner.is_empty() && split_top_level_commas(inner).len() == 1).then_some(inner)
}

/// The index of the `)` that closes the `(` at `open`.
fn matching_paren(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (k, &b) in bytes.iter().enumerate().skip(open) {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(k);
                }
            }
            _ => {}
        }
    }
    None
}

/// Where the type arguments opening at `open` (`<int>` in
/// `t.get<int>(0)`, `<int?>` in `Box<int?> { value: null }`) end: the
/// index of their closing `>`, when `open` holds a `<` whose matching `>`
/// is followed straight by a call's `(`, or by a struct literal's `{`.
/// A `<` that compares (`a < b`) has no such `>`.
fn generic_args_end(bytes: &[u8], open: usize) -> Option<usize> {
    if bytes.get(open) != Some(&b'<') {
        return None;
    }
    let mut depth = 0i32;
    for (k, &b) in bytes.iter().enumerate().skip(open) {
        match b {
            b'<' => depth += 1,
            b'>' => {
                depth -= 1;
                if depth == 0 {
                    let literal =
                        bytes[k + 1..].iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{');
                    return (bytes.get(k + 1) == Some(&b'(') || literal).then_some(k);
                }
            }
            b if b.is_ascii_alphanumeric()
                || matches!(b, b'_' | b'?' | b',' | b' ' | b'(' | b')') => {}
            _ => return None,
        }
    }
    None
}

/// Whether `s` is a single postfix expression — an identifier, literal
/// or bracketed group followed by `.name`, `<T>` and `(args)` segments
/// (`beginCell().storeInt(1, 8)`, `bag.items`, `t.get<int>(0)`) —
/// rather than operands joined by an operator (`cs.loadInt(8) * 10 +
/// cs`).
fn is_postfix_chain(s: &str) -> bool {
    let bytes = s.trim().as_bytes();
    let mut depth = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'"' => match bytes[i + 1..].iter().position(|&b| b == b'"') {
                Some(quote) => i += quote + 1,
                None => return false,
            },
            _ if depth > 0 => {}
            b'<' => match generic_args_end(bytes, i) {
                Some(close) => i = close,
                None => return false,
            },
            b if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b' ') => {}
            _ => return false,
        }
        i += 1;
    }
    true
}

/// Find a top-level `.` separator between a left-hand expression and a
/// single trailing field name / numeric index.  Used by
/// `eval_expr_to_value` to recognise field-access expressions like `p.x`
/// (struct field) or `pair.0` (tuple positional access).
///
/// Returns `(<lhs>, <field>)` when the input has the shape
/// `<expr>.<simple-name-or-digits>` at top level (i.e. the dot is at
/// depth 0 across all bracket flavours).  Returns `None` for non-
/// matching shapes — including chained accesses (`a.b.c`), arithmetic
/// with `.` (we don't support floats), or anything where the field side
/// isn't a simple ident / digit run.
fn split_top_level_dot(expr: &str) -> Option<(&str, &str)> {
    let expr = expr.trim();
    let bytes = expr.as_bytes();
    let mut depth = 0i32;
    let mut last_dot: Option<usize> = None;
    for (i, b) in bytes.iter().enumerate() {
        match *b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'.' if depth == 0 => last_dot = Some(i),
            _ => {}
        }
    }
    let pos = last_dot?;
    let lhs = expr[..pos].trim();
    let field = expr[pos + 1..].trim();
    if lhs.is_empty() || field.is_empty() {
        return None;
    }
    let valid_field = field.chars().all(|c| c.is_alphanumeric() || c == '_')
        && field
            .chars()
            .next()
            .map(|c| c.is_alphanumeric() || c == '_')
            .unwrap_or(false);
    if !valid_field {
        return None;
    }
    Some((lhs, field))
}

/// Recognise a Tolk tuple literal `(a, b[, c...])` and return the
/// element-expression strings.  Returns `None` for non-tuple shapes
/// — including unit `()` and parenthesised single expressions `(x)`
/// (only `(a, b)` and longer count as tuple literals).
fn parse_tuple_literal(expr: &str) -> Option<Vec<String>> {
    let expr = expr.trim();
    let inner = expr.strip_prefix('(')?.strip_suffix(')')?;
    // Top-level paren match: the trailing `)` must close the leading
    // `(` at depth 0, with nothing past it.
    let bytes = expr.as_bytes();
    let mut depth = 0i32;
    for (i, ch) in bytes.iter().enumerate() {
        match ch {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 && i != expr.len() - 1 {
                    return None;
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    let parts = split_top_level_commas(inner);
    if parts.len() < 2 {
        return None;
    }
    Some(parts)
}

/// Recognise a Tolk source-level string slice literal.  Returns the
/// resulting `Value::SliceLit` for either the UTF-8 text shape
/// (`"abc"`) or the hex shape (`0x"abcd"`); returns `None` for
/// non-literal expressions.
///
/// We accept only the bare literal text — no concatenation, no
/// escape sequences past the most basic ones (`\\`, `\"`).  Real-
/// world Tolk supports a richer escape grammar (`\n`, `\t`,
/// `\xNN`, …); the small set above is enough for the corpus we
/// need to record today and the helper degrades gracefully for
/// unrecognised escapes (it leaves them in the byte stream so the
/// trace still surfaces something tractable).
fn parse_slice_literal(expr: &str) -> Option<Value> {
    let s = expr.trim();
    if s.len() < 2 {
        return None;
    }
    // Hex shape: `0x"..."`.
    if let Some(rest) = s.strip_prefix("0x\"").or_else(|| s.strip_prefix("0X\"")) {
        let body = rest.strip_suffix('"')?;
        // Strip whitespace from the body so `0x"ab cd"` (rare but
        // legal) round-trips like `0x"abcd"`.  Reject any character
        // outside `[0-9a-fA-F]` so we don't accidentally accept a
        // typo'd literal.
        let mut clean = String::with_capacity(body.len());
        for ch in body.chars() {
            if ch.is_ascii_whitespace() {
                continue;
            }
            if !ch.is_ascii_hexdigit() {
                return None;
            }
            clean.push(ch);
        }
        // An odd nibble count means the literal is half a byte; we
        // pad with a trailing `0` so the byte stream stays
        // well-defined (matches what TON's slice constructor does
        // for `0x"abc"` style literals).
        if clean.len() % 2 == 1 {
            clean.push('0');
        }
        let mut bytes = Vec::with_capacity(clean.len() / 2);
        let mut chars = clean.chars();
        while let (Some(hi), Some(lo)) = (chars.next(), chars.next()) {
            let hi = hi.to_digit(16)? as u8;
            let lo = lo.to_digit(16)? as u8;
            bytes.push((hi << 4) | lo);
        }
        return Some(Value::SliceLit {
            encoding: SliceEncoding::Hex,
            bytes,
        });
    }
    // Text shape: `"..."`.
    if let Some(rest) = s.strip_prefix('"') {
        let body = rest.strip_suffix('"')?;
        // Cheap escape pass: handle only `\\`, `\"`, `\n`, `\t`.
        let mut bytes = Vec::with_capacity(body.len());
        let mut chars = body.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('\\') => bytes.push(b'\\'),
                    Some('"') => bytes.push(b'"'),
                    Some('n') => bytes.push(b'\n'),
                    Some('t') => bytes.push(b'\t'),
                    Some(other) => {
                        bytes.push(b'\\');
                        let mut buf = [0u8; 4];
                        bytes.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
                    }
                    None => bytes.push(b'\\'),
                }
            } else {
                let mut buf = [0u8; 4];
                bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            }
        }
        return Some(Value::SliceLit {
            encoding: SliceEncoding::Text,
            bytes,
        });
    }
    None
}

/// Recognise a Tolk struct literal `Type { field: value, ... }` and
/// return the type name plus a `Vec<(field_name, value_expr)>`.
///
/// The type name must be a simple identifier starting with an upper-
/// case letter (Tolk convention — `Point`, `Coord`, etc.), optionally
/// instantiated with type arguments (`Box<int>`), which the returned
/// name keeps: each instantiation of a generic struct is a type of its
/// own.  Each field entry must have the shape `<simple-ident>: <expr>`
/// separated by top-level commas.  Returns `None` for non-struct-shaped
/// input.
fn parse_struct_literal(expr: &str) -> Option<(String, Vec<(String, String)>)> {
    let expr = expr.trim();
    let brace_open = expr.find('{')?;
    if !expr.ends_with('}') {
        return None;
    }
    let type_name = expr[..brace_open].trim().to_string();
    let bare = strip_generic_args(&type_name);
    if bare.is_empty() || !is_simple_identifier(bare) {
        return None;
    }
    let first = bare.chars().next().unwrap();
    if !first.is_uppercase() {
        return None;
    }
    let inner = &expr[brace_open + 1..expr.len() - 1];
    let parts = split_top_level_commas(inner);
    let mut out = Vec::with_capacity(parts.len());
    for p in parts {
        let colon = p.find(':')?;
        let fname = p[..colon].trim().to_string();
        let fexpr = p[colon + 1..].trim().to_string();
        if fname.is_empty() || fexpr.is_empty() || !is_simple_identifier(&fname) {
            return None;
        }
        out.push((fname, fexpr));
    }
    Some((type_name, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tvm::tvm_eval_expr;

    #[test]
    fn test_parse_functions() {
        let source = r#"fun compute(): int {
    var a: int = 10;
    return a;
}

fun main(): int {
    return compute();
}"#;
        let functions = parse_functions(source, Path::new("test.tolk"));
        assert_eq!(functions.len(), 2);
        assert_eq!(functions[0].name, "compute");
        assert_eq!(functions[0].return_type, Some("int".to_string()));
        assert_eq!(functions[1].name, "main");
    }

    #[test]
    fn test_parse_statement_var() {
        let stmt = parse_statement("var a: int = 10;", 3);
        assert!(stmt.is_some());
        match stmt.unwrap() {
            Statement::VarBinding {
                name,
                type_name,
                expr,
                line,
            } => {
                assert_eq!(name, "a");
                assert_eq!(type_name, Some("int".to_string()));
                assert_eq!(expr, "10");
                assert_eq!(line, 3);
            }
            _ => panic!("expected VarBinding"),
        }
    }

    #[test]
    fn test_parse_statement_val() {
        let stmt = parse_statement("val x: bool = true;", 5);
        assert!(stmt.is_some());
        match stmt.unwrap() {
            Statement::VarBinding {
                name,
                type_name,
                expr,
                line,
            } => {
                assert_eq!(name, "x");
                assert_eq!(type_name, Some("bool".to_string()));
                assert_eq!(expr, "true");
                assert_eq!(line, 5);
            }
            _ => panic!("expected VarBinding"),
        }
    }

    #[test]
    fn test_parse_statement_return() {
        let stmt = parse_statement("return final_result;", 8);
        assert!(stmt.is_some());
        match stmt.unwrap() {
            Statement::Return { expr, line } => {
                assert_eq!(expr, "final_result");
                assert_eq!(line, 8);
            }
            _ => panic!("expected Return"),
        }
    }

    #[test]
    fn test_generic_args_and_call_type_args() {
        assert_eq!(generic_args("max<T>"), vec!["T"]);
        assert_eq!(generic_args("Map<K, V>"), vec!["K", "V"]);
        assert_eq!(generic_args("Vec<Box<int>>"), vec!["Box<int>"]);
        assert_eq!(
            generic_args("Pair<(int, int), coin>"),
            vec!["(int, int)", "coin"]
        );
        assert!(generic_args("compute").is_empty());
        assert_eq!(call_type_args("max<coin>(120, f(1))"), vec!["coin"]);
        assert_eq!(call_type_args(" max<int>(3, 5) "), vec!["int"]);
        assert!(call_type_args("compute()").is_empty());
        assert!(call_type_args("a < b").is_empty());
        let subst: HashMap<String, String> = [("T".to_string(), "coin".to_string())].into();
        assert_eq!(substitute_type("T", &subst), "coin");
        assert_eq!(substitute_type(" Box<T> ", &subst), "Box<coin>");
        assert_eq!(substitute_type("T?", &subst), "coin?");
        assert_eq!(
            substitute_type("Tuple<T, Text>", &subst),
            "Tuple<coin, Text>"
        );
        assert_eq!(substitute_type("int", &HashMap::new()), "int");
        assert_eq!(
            parse_struct_literal("Box<int> { value: 7 }").map(|(name, _)| name),
            Some("Box<int>".to_string())
        );
    }

    /// A cell renders its items in store order (an int as itself, coins
    /// and an address by kind) and then its refs, an absent maybe-ref
    /// as `null`; a cell without refs renders without a `refs=` part.
    #[test]
    fn test_format_cell_renders_items_and_refs() {
        let sub = CellData {
            items: vec![CellItem::Int(101)],
            refs: Vec::new(),
        };
        assert_eq!(format_cell("Cell", &CellData::default()), "Cell([])");
        assert_eq!(format_cell("Cell", &sub), "Cell([101])");
        let outer = CellData {
            items: vec![
                CellItem::Int(-7),
                CellItem::Coins(500),
                CellItem::Address {
                    workchain: -1,
                    hash: 48879,
                },
            ],
            refs: vec![Some(sub.clone()), None],
        };
        assert_eq!(
            format_cell("Builder", &outer),
            "Builder([-7, coins(500), addr(-1, 48879)]) refs=[Cell([101]), null]"
        );
        assert_eq!(
            format_cell("Slice", &outer.remainder(2, 1)),
            "Slice([addr(-1, 48879)]) refs=[null]"
        );
        assert_eq!(format_cell("Slice", &sub.remainder(5, 5)), "Slice([])");
    }

    /// A value takes the type a binding declares, in either direction:
    /// an int becomes a `coin` or an `address`, a `coin` becomes an
    /// `int`, a held `T?` gives up its value to a plain built-in type,
    /// and any value becomes the matching case of a `T?`.  A name the
    /// recorder does not model (an alias) leaves the value as it is.
    #[test]
    fn test_lift_to_declared_type_converts_both_ways() {
        let lift = |ty: &str, v: Value| format!("{:?}", lift_to_declared_type(ty, v));
        let held = |inner: &str, v: Value| Value::Nullable {
            inner: inner.to_string(),
            value: Some(Box::new(v)),
        };
        assert_eq!(lift("coin", Value::Int(5)), "Coin(5)");
        assert_eq!(lift("int", Value::Coin(5)), "Int(5)");
        assert_eq!(
            lift("address", Value::Int(7)),
            "Address { workchain: 0, hash: 7 }"
        );
        assert_eq!(lift("int", held("int", Value::Int(3))), "Int(3)");
        assert_eq!(lift("coin", held("int", Value::Int(3))), "Coin(3)");
        assert_eq!(
            lift("int?", Value::Coin(9)),
            format!("{:?}", held("int", Value::Int(9)))
        );
        assert_eq!(
            lift("int?", Value::Null),
            "Nullable { inner: \"int\", value: None }"
        );
        assert_eq!(lift("Coins", Value::Coin(4)), "Coin(4)");
        assert_eq!(
            inferred_type_of(&held("cell", Value::Int(1))),
            Some("cell?".to_string())
        );
        assert_eq!(inferred_type_of(&Value::Coin(1)), Some("coin".to_string()));
        assert_eq!(inferred_type_of(&Value::Int(1)), Some("int".to_string()));
        assert_eq!(inferred_type_of(&Value::Tuple(Vec::new())), None);
    }

    /// A message hook's formals take TVM's stack slots from the top:
    /// four formals take the balance, the value, the message cell
    /// (its header: flags, sender, destination, value) and the body;
    /// fewer take the top ones; an
    /// `int` declared in a slot that holds no amount, and a formal below
    /// the four slots, take their type's zero.
    #[test]
    fn test_synthesize_entry_args_follows_the_tvm_stack() {
        let message = HookMessage {
            balance: 2_000,
            value: 500,
            sender: (0, 0xCAFE),
            address: (-1, 0xBEEF),
        };
        let formals = |types: &[&str]| -> Vec<(String, String)> {
            types
                .iter()
                .enumerate()
                .map(|(i, t)| (format!("p{i}"), t.to_string()))
                .collect()
        };
        let render = |args: Vec<Value>| -> Vec<String> {
            args.into_iter().map(|v| format!("{v:?}")).collect()
        };
        let sender_cell = format!(
            "{:?}",
            Value::Cell(CellData {
                items: vec![
                    CellItem::Int(0b0110),
                    CellItem::Address {
                        workchain: 0,
                        hash: 0xCAFE,
                    },
                    CellItem::Address {
                        workchain: -1,
                        hash: 0xBEEF,
                    },
                    CellItem::Coins(500),
                ],
                refs: Vec::new(),
            })
        );
        let body = |op: Option<i64>| {
            format!(
                "{:?}",
                Value::Slice {
                    data: CellData {
                        items: op.map(CellItem::Int).into_iter().collect(),
                        refs: Vec::new(),
                    },
                    pos: 0,
                    ref_pos: 0,
                }
            )
        };
        assert_eq!(
            render(synthesize_entry_args(
                &formals(&["coin", "int", "cell", "slice"]),
                &message,
                Some(7)
            )),
            vec![
                "Coin(2000)".to_string(),
                "Int(500)".to_string(),
                sender_cell.clone(),
                body(Some(7)),
            ]
        );
        assert_eq!(
            render(synthesize_entry_args(&formals(&["slice"]), &message, None)),
            vec![body(None)]
        );
        assert_eq!(
            render(synthesize_entry_args(
                &formals(&["cell", "slice"]),
                &message,
                None
            )),
            vec![sender_cell, body(None)]
        );
        assert_eq!(
            render(synthesize_entry_args(&formals(&["int"]), &message, None)),
            vec!["Int(0)".to_string()]
        );
        assert_eq!(
            render(synthesize_entry_args(
                &formals(&["address", "coin", "coin", "cell", "slice"]),
                &message,
                None
            ))[..3],
            [
                "Address { workchain: 0, hash: 0 }".to_string(),
                "Coin(2000)".to_string(),
                "Coin(500)".to_string(),
            ]
        );
    }

    /// Every guard spelling parses to a `GatedThrow` that keeps the
    /// spelling and mode, and a condition ending in a call keeps its own
    /// closing parenthesis.
    #[test]
    fn test_parse_statement_gated_throw_spellings() {
        for (line, want_spelling, want_mode) in [
            (
                "throwUnless(36, has_at_least(balance, price));",
                "throwUnless",
                GateMode::Unless,
            ),
            (
                "throw_unless(101, ok(x));",
                "throw_unless",
                GateMode::Unless,
            ),
            ("throwIf (40, value == 0);", "throwIf", GateMode::If),
            ("throw_if(102, is_zero(v));", "throw_if", GateMode::If),
        ] {
            match parse_statement(line, 7) {
                Some(Statement::GatedThrow {
                    code,
                    condition,
                    mode,
                    spelling,
                    line: at,
                }) => {
                    let inner = &line[line.find('(').unwrap() + 1..line.rfind(')').unwrap()];
                    let (want_code, want_cond) = inner.split_once(',').unwrap();
                    assert_eq!(code, want_code.trim(), "{line}");
                    assert_eq!(condition, want_cond.trim(), "{line}");
                    assert_eq!(spelling, want_spelling, "{line}");
                    assert!(
                        matches!(
                            (mode, want_mode),
                            (GateMode::If, GateMode::If) | (GateMode::Unless, GateMode::Unless)
                        ),
                        "{line}"
                    );
                    assert_eq!(at, 7);
                }
                _ => panic!("expected GatedThrow for {line}"),
            }
        }
        // A longer name that merely starts with a guard's spelling is not
        // a guard.
        assert!(!matches!(
            parse_statement("throw_if_none(1, x);", 7),
            Some(Statement::GatedThrow { .. })
        ));
    }

    #[test]
    fn test_tvm_eval_simple_expr() {
        let mut known = HashMap::new();
        known.insert("a".to_string(), 10);
        known.insert("b".to_string(), 32);

        assert_eq!(tvm_eval_expr("10", &known), Some(10));
        assert_eq!(tvm_eval_expr("a", &known), Some(10));
        assert_eq!(tvm_eval_expr("a + b", &known), Some(42));
        assert_eq!(tvm_eval_expr("a * 2", &known), Some(20));
        assert_eq!(tvm_eval_expr("a % 3", &known), Some(1));
        assert_eq!(tvm_eval_expr("unknown", &known), None);
    }

    #[test]
    fn test_eval_chain() {
        let mut known = HashMap::new();
        known.insert("a".to_string(), 10);
        known.insert("b".to_string(), 32);
        known.insert("sum_val".to_string(), 42);
        known.insert("doubled".to_string(), 84);

        assert_eq!(tvm_eval_expr("a + b", &known), Some(42));
        assert_eq!(tvm_eval_expr("sum_val * 2", &known), Some(84));
        assert_eq!(tvm_eval_expr("doubled + a", &known), Some(94));
    }

    #[test]
    fn test_parse_function_call() {
        assert_eq!(
            parse_function_call("compute()"),
            Some("compute".to_string())
        );
        assert_eq!(parse_function_call("not_a_call"), None);
        assert_eq!(parse_function_call(""), None);
    }

    #[test]
    fn test_full_flow_test_evaluation() {
        let source = r#"fun compute(): int {
    var a: int = 10;
    var b: int = 32;
    var sum_val: int = a + b;
    var doubled: int = sum_val * 2;
    var final_result: int = doubled + a;
    return final_result;
}

fun main(): int {
    return compute();
}"#;
        let functions = parse_functions(source, Path::new("test.tolk"));
        assert_eq!(functions.len(), 2);

        // Simulate evaluation of compute() using the real TVM.
        let compute = &functions[0];
        assert_eq!(compute.name, "compute");
        assert_eq!(compute.body.len(), 6); // 5 var bindings + 1 return

        let mut env = HashMap::new();
        for stmt in &compute.body {
            if let Statement::VarBinding { name, expr, .. } = stmt {
                if let Some(val) = tvm_eval_expr(expr, &env) {
                    env.insert(name.clone(), val);
                }
            }
        }

        assert_eq!(env["a"], 10);
        assert_eq!(env["b"], 32);
        assert_eq!(env["sum_val"], 42);
        assert_eq!(env["doubled"], 84);
        assert_eq!(env["final_result"], 94);
    }

    #[test]
    fn test_parse_param_list() {
        let params = parse_param_list("a: int, b: int");
        assert_eq!(params.len(), 2);
        assert_eq!(params[0], ("a".to_string(), "int".to_string()));
        assert_eq!(params[1], ("b".to_string(), "int".to_string()));

        let empty = parse_param_list("");
        assert!(empty.is_empty());
    }

    #[test]
    fn test_eval_comparisons() {
        let mut known = HashMap::new();
        known.insert("a".to_string(), 10);
        known.insert("b".to_string(), 32);

        assert_eq!(tvm_eval_expr("a == 10", &known), Some(1));
        assert_eq!(tvm_eval_expr("a != b", &known), Some(1));
        assert_eq!(tvm_eval_expr("a < b", &known), Some(1));
        assert_eq!(tvm_eval_expr("b > a", &known), Some(1));
        assert_eq!(tvm_eval_expr("a <= 10", &known), Some(1));
        assert_eq!(tvm_eval_expr("a >= 11", &known), Some(0));
    }

    #[test]
    fn test_eval_booleans() {
        let known = HashMap::new();
        assert_eq!(tvm_eval_expr("true", &known), Some(1));
        assert_eq!(tvm_eval_expr("false", &known), Some(0));
    }

    #[test]
    fn test_split_lazy_operator_takes_the_loosest_operator() {
        use LazyOp::{And, Conditional, Not, Or};
        let conditional = |cond, then, otherwise| {
            Some(Conditional {
                cond,
                then,
                otherwise,
            })
        };
        assert_eq!(
            split_lazy_operator("a > 0 ? f(1) : g(2)"),
            conditional("a > 0", "f(1)", "g(2)")
        );
        // Right-associative: the `else` side holds the next conditional,
        // and a nested one in the `then` side closes before its own `:`.
        assert_eq!(
            split_lazy_operator("a ? b : c ? d : e"),
            conditional("a", "b", "c ? d : e")
        );
        assert_eq!(
            split_lazy_operator("a ? b ? c : d : e"),
            conditional("a", "b ? c : d", "e")
        );
        assert_eq!(
            split_lazy_operator("a || b ? c : d"),
            conditional("a || b", "c", "d")
        );
        assert_eq!(
            split_lazy_operator("a && b || c && d"),
            Some(Or("a && b", "c && d"))
        );
        assert_eq!(split_lazy_operator("a && b && c"), Some(And("a", "b && c")));
        assert_eq!(
            split_lazy_operator("!(x == null)"),
            Some(Not("(x == null)"))
        );
        assert_eq!(split_lazy_operator("!ready"), Some(Not("ready")));
        for expr in [
            "a != b",
            "!a == b",
            "a & b | c",
            "t.get<int?>(0)",
            "(a && b) + 1",
            "\"a && b\"",
            "x?",
        ] {
            assert_eq!(split_lazy_operator(expr), None, "{expr}");
        }
    }

    #[test]
    fn test_brackets_around_an_operand_or_a_place() {
        assert_eq!(strip_enclosing_parens("(x == null)"), Some("x == null"));
        assert_eq!(strip_enclosing_parens("((cs))"), Some("(cs)"));
        for expr in ["(a) + (b)", "(a, b)", "()", "f(a)"] {
            assert_eq!(strip_enclosing_parens(expr), None, "{expr}");
        }
        assert_eq!(place_path("bag.items"), Some(("bag", vec!["items"])));
        assert_eq!(place_path("pair.0"), Some(("pair", vec!["0"])));
        assert_eq!(place_path("(cs)"), Some(("cs", vec![])));
        assert_eq!(place_path("(bag).items"), Some(("bag", vec!["items"])));
        assert_eq!(place_path("(bag.items)"), Some(("bag", vec!["items"])));
        assert_eq!(
            place_path("(o.inner).items"),
            Some(("o", vec!["inner", "items"]))
        );
        assert_eq!(place_path("make().items"), None);
        assert_eq!(place_path("(make()).items"), None);
    }

    #[test]
    fn test_nested_call_spans_cover_calls_bracketed_heads_and_lazy_groups() {
        let spans = |expr: &str| -> Vec<String> {
            nested_call_spans(expr)
                .into_iter()
                .map(|span| expr[span].to_string())
                .collect()
        };
        assert_eq!(
            spans("t.get<int>(0) + twice(3)"),
            vec!["t.get<int>(0)", "twice(3)"]
        );
        assert_eq!(spans("(make()).n + 1"), vec!["(make()).n"]);
        assert_eq!(
            spans("(a != 0 && f(1) > 0) + 1"),
            vec!["(a != 0 && f(1) > 0)"]
        );
        assert_eq!(spans("(f(1) + 2) * 3"), vec!["f(1)"]);
        assert!(spans("a + b.c").is_empty());
        assert_eq!(
            spans("1 + match (a) { 2 => f(6), else => g(7) } * 2"),
            vec!["match (a) { 2 => f(6), else => g(7) }"]
        );
        assert_eq!(spans("matches(3) + 1"), vec!["matches(3)"]);
    }

    #[test]
    fn test_parse_match_expression_splits_its_arms() {
        assert_eq!(
            parse_match_expression("match (a) { 1 => 0, else => cs.loadInt(8) }"),
            Some(("a", vec![("1", "0"), ("else", "cs.loadInt(8)")]))
        );
        assert_eq!(
            parse_match_expression("match (o) {\n    Ok => f(g(1), 2),\n    Err => (3, 4),\n}"),
            Some(("o", vec![("Ok", "f(g(1), 2)"), ("Err", "(3, 4)")]))
        );
        for expr in [
            "match (a) { 1 => 0 } + 1",
            "match (a) { }",
            "match (a) { 1 }",
            "match () { 1 => 0 }",
            "matches (a) { 1 => 0 }",
            "f(a)",
        ] {
            assert_eq!(parse_match_expression(expr), None, "{expr}");
        }
    }

    #[test]
    fn test_payload_patterns_name_their_binding() {
        assert_eq!(split_payload_pattern("Err(e)"), ("Err", Some("e")));
        assert_eq!(
            split_payload_pattern("Ok<int>( v )"),
            ("Ok<int>", Some("v"))
        );
        for pattern in ["Err", "f(1)", "(1)", "else", "Err(a, b)"] {
            assert_eq!(split_payload_pattern(pattern), (pattern, None), "{pattern}");
        }
    }

    #[test]
    fn test_casts_and_type_arguments_keep_their_operators_apart() {
        assert_eq!(
            strip_as_casts("a > 5 ? side(21) as int? : null"),
            "a > 5 ? side(21) : null"
        );
        assert_eq!(strip_as_casts("b as Box<int?>"), "b");
        assert_eq!(strip_as_casts("x as int ? 1 : 2"), "x ? 1 : 2");
        assert_eq!(strip_as_casts("n as int < 5"), "n < 5");
        let ends = |expr: &str, open: usize| generic_args_end(expr.as_bytes(), open);
        assert_eq!(ends("Box<int?> { value: 1 }", 3), Some(8));
        assert_eq!(ends("t.get<int>(0)", 5), Some(9));
        assert_eq!(ends("a < b ? Box<int> { v: 1 } : c", 2), None);
        assert_eq!(ends("a < b", 2), None);
    }
}
