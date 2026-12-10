//! Building the CodeTracer trace from an observed TVM execution.
//!
//! Input: the steps [`crate::execution`] observed, and the compiler's debug
//! information. For each step the code position is mapped to the debug marks
//! the VM passed there (see [`ContinuationResolver`]); the marks then drive
//! the trace:
//!
//! * `MARK_LOC` — a trace step at the mark's source line;
//! * `MARK_ENTER_FUN` — also a step at the function's definition, where the
//!   call's arguments are shown;
//! * `MARK_ENTER_FUN` / `MARK_LEAVE_FUN` — a call and its return, for inlined
//!   functions too (the compiler's built-ins are stepped through silently); a
//!   leave mark carries the returning statement's range, which becomes a step
//!   when the function's last step was not already on that line;
//! * `MARK_VAR` — a variable binding: its name, type and IR slots;
//! * `MARK_STACK` — which IR slots are on the top of the stack, so a binding's
//!   value can be read from the VM's actual stack at that step.
//!
//! A variable is shown at a step only when a stack mark at that very step
//! places all of its slots: its value is then read from the stack the VM had
//! there and decoded to its source type ([`crate::values`]). Otherwise it is
//! not shown — an absent value, never a stale one. Values the compiler folded
//! away never reach the stack and so are never shown.
//!
//! Every TVM exception the run raised is an event: `tvm_exception` (kind
//! `Error`) when it ended the run, `tvm_exception_caught` (kind
//! `TraceLogEvent`) when a handler caught it.

use std::collections::HashMap;
use std::path::Path;

use codetracer_trace_types::{EventLogKind, Line, TypeId, TypeKind, ValueRecord, NONE_VALUE};
use codetracer_trace_writer_nim::trace_writer::TraceWriter;
use eyre::Result;
use num_bigint::{BigInt, Sign};
use num_traits::ToPrimitive;
use tycho_types::cell::{CellBuilder, HashBytes};

use crate::debug_info::{DebugInfo, Mark, MarkPositions, SrcRange};
use crate::execution::{CodePos, Execution, RaisedException, VmStep};
use crate::values::{self, raw_stack_value, Shown};

/// Maps a VM code position to the continuation the compiler's marks are
/// keyed by, and the offset inside it.
///
/// A continuation executes a range of one cell: bits `[start, end)` and
/// references `[rstart, rend)`. The VM knows the current offset and the end,
/// not the start; the marks are keyed by the hash of the cell made of exactly
/// that range. For each (cell, end) the resolver hashes every candidate start
/// once and keeps those that are mark keys; a position then belongs to the
/// earliest key starting at or before it. A later key with the same end is
/// a suffix of that continuation whose code happens to equal another
/// continuation's (a function whose whole body is `ADD` matches the `ADD`
/// that ends a different function): same hash, so same key, but the code
/// executing is the enclosing continuation's.
#[derive(Default)]
pub struct ContinuationResolver {
    starts: HashMap<ContinuationEnd, Vec<KeyedStart>>,
}

/// A cell and where a continuation's code ends in it (bits, refs).
type ContinuationEnd = (HashBytes, u16, u8);
/// A continuation start that is a mark key: bits, refs, its key hash.
type KeyedStart = (u16, u8, HashBytes);

impl ContinuationResolver {
    pub fn resolve(
        &mut self,
        positions: &MarkPositions,
        pos: &CodePos,
    ) -> Option<(HashBytes, u16)> {
        let key = (*pos.cell_hash(), pos.end_bits, pos.end_refs);
        let starts = self.starts.entry(key).or_insert_with(|| {
            let mut found = Vec::new();
            let Ok(full) = pos.cell.as_slice() else {
                return found;
            };
            for s in 0..=pos.end_bits {
                for rs in 0..=pos.end_refs {
                    let mut sl = full;
                    if sl.skip_first(s, rs).is_err() {
                        continue;
                    }
                    let sub = sl.get_prefix(pos.end_bits - s, pos.end_refs - rs);
                    let Ok(cell) = CellBuilder::build_from(sub) else {
                        continue;
                    };
                    if positions.knows(cell.repr_hash()) {
                        found.push((s, rs, *cell.repr_hash()));
                    }
                }
            }
            found
        });
        starts
            .iter()
            .filter(|(s, rs, _)| *s <= pos.bits && *rs <= pos.refs)
            .min_by_key(|(s, rs, _)| (*s, *rs))
            .map(|(s, _, h)| (*h, pos.bits - s))
    }
}

/// A parameter's type and the IR slots holding it.
type Placed = (usize, Vec<i64>);

/// Why a call that a TVM exception unwound has no return value.
const UNWOUND: &str = "no return value: a TVM exception unwound this call";
/// Why a returned value cannot be shown: the compiler's stack layout at the
/// return does not place the slots its return mark names (an inlined call
/// whose result went straight into the caller's variables).
const NOT_PLACED: &str =
    "return value not shown: the compiler's marks do not place it on the stack";
/// Why an argument cannot be shown: the compiler gives the parameter no
/// stack slot at the call (an inlined call with a constant argument, which
/// the compiler folded into the body).
const ARG_NOT_PLACED: &str =
    "argument not shown: the compiler's marks give this parameter no stack slot";

struct Binding {
    name: String,
    ty_idx: usize,
    slots: Vec<i64>,
    is_parameter: bool,
}

struct Frame {
    f_idx: usize,
    builtin: bool,
    /// The call has been registered with the writer (false for built-ins and
    /// for a call whose arguments are still being bound).
    registered: bool,
    pending: bool,
    vars: Vec<Binding>,
}

/// What the trace builder produced.
#[derive(Debug, Default, Clone)]
pub struct TraceSummary {
    /// Source-level steps written.
    pub steps: usize,
    /// Program calls written.
    pub calls: usize,
}

/// Writes the trace of one observed execution.
pub struct TraceBuilder<'a> {
    writer: &'a mut dyn TraceWriter,
    debug: &'a DebugInfo,
    resolver: ContinuationResolver,
    frames: Vec<Frame>,
    types: HashMap<(String, u8), TypeId>,
    summary: TraceSummary,
    /// The last step written: file, line and frame depth.
    last_step: Option<(usize, i64, usize)>,
    /// Slots renamed between two stack layouts at the current position
    /// (old, new).
    renames: Vec<(i64, i64)>,
}

impl<'a> TraceBuilder<'a> {
    pub fn new(writer: &'a mut dyn TraceWriter, debug: &'a DebugInfo) -> Self {
        Self {
            writer,
            debug,
            resolver: ContinuationResolver::default(),
            frames: Vec::new(),
            types: HashMap::new(),
            summary: TraceSummary::default(),
            last_step: None,
            renames: Vec::new(),
        }
    }

    /// Write the trace of `steps` (and of the run's outcome).
    pub fn build(
        mut self,
        steps: &[VmStep],
        exceptions: &[RaisedException],
        run: &Execution,
    ) -> TraceSummary {
        for (i, step) in steps.iter().enumerate() {
            self.on_step(step);
            self.storage_event(step, steps.get(i + 1), run);
            let here: Vec<&RaisedException> =
                exceptions.iter().filter(|e| e.step == step.index).collect();
            for (j, ex) in here.iter().enumerate() {
                if here.get(j + 1).is_some_and(|next| next.ended_run) && !ex.ended_run {
                    // Handling it raised another exception, which ended the run.
                    self.writer.register_special_event(
                        EventLogKind::TraceLogEvent,
                        "tvm_exception_unhandled",
                        &format!(
                            "TVM exception {} could not be handled (step {}): handling it raised exception {}",
                            ex.code, ex.step, here[j + 1].code
                        ),
                    );
                } else if !ex.ended_run {
                    self.writer.register_special_event(
                        EventLogKind::TraceLogEvent,
                        "tvm_exception_caught",
                        &format!("TVM exception {} caught (step {})", ex.code, ex.step),
                    );
                }
            }
        }
        if !steps.is_empty() && run.commit_failed {
            self.writer.register_special_event(
                EventLogKind::Error,
                "tvm_commit_failed",
                &format!(
                    "the run's storage could not be committed: it ended with exit code {}",
                    run.exit_code
                ),
            );
        } else if !steps.is_empty() && run.exit_code != 0 && run.exit_code != 1 {
            self.writer.register_special_event(
                EventLogKind::Error,
                "tvm_exception",
                &format!(
                    "TVM exception {}: the run ended with exit code {}",
                    run.exit_code, run.exit_code
                ),
            );
        }
        while let Some(frame) = self.frames.pop() {
            if frame.registered {
                let value = self.no_value(UNWOUND);
                self.writer.register_return(value);
            }
        }
        self.summary
    }

    /// A write or read of the contract's storage (`c4`), as the VM does it:
    /// `POP c4` writes the cell on top of the stack, `PUSH c4` reads it onto
    /// the stack (seen at the next step, or in the final stack).
    fn storage_event(&mut self, step: &VmStep, next: Option<&VmStep>, run: &Execution) {
        let (kind, tag, verb, cell) = match step.instruction.as_str() {
            "POP c4" => (
                EventLogKind::Write,
                "TonSetData",
                "setData",
                step.stack.last(),
            ),
            "PUSH c4" => (
                EventLogKind::Read,
                "TonGetData",
                "getData",
                next.map_or(run.final_stack.last(), |n| n.stack.last()),
            ),
            _ => return,
        };
        let shown = cell.map_or_else(|| "<nothing>".to_string(), raw_stack_value);
        self.writer
            .register_special_event(kind, tag, &format!("{verb} {shown}"));
    }

    /// A value that is not there, and why: shown as such rather than as a
    /// value the function did not return.
    fn no_value(&mut self, why: &str) -> ValueRecord {
        ValueRecord::Error {
            msg: why.to_string(),
            type_id: self.type_id(TypeKind::Error, "<no value>"),
        }
    }

    fn on_step(&mut self, step: &VmStep) {
        let Some((cont, offset)) = self.resolver.resolve(&self.debug.positions, &step.pos) else {
            return;
        };
        self.renames.clear();
        let ids: Vec<u32> = self.debug.positions.at(&cont, offset).to_vec();
        if ids.is_empty() {
            return;
        }
        // All marks at one position see the same physical stack, but a
        // stack mark can rename its slots (a temporary becomes a variable,
        // a variable becomes a return value). So the layout is followed mark
        // by mark; marks before the position's first stack mark use that one.
        let mut layout: Option<Vec<i64>> = ids.iter().find_map(|&id| match self.mark(id) {
            Some(Mark::Stack { slots }) => Some(slots.clone()),
            _ => None,
        });
        for id in ids {
            let Some(mark) = self.mark(id).cloned() else {
                continue;
            };
            if !matches!(
                mark,
                Mark::Var {
                    is_parameter: true,
                    ..
                } | Mark::Stack { .. }
            ) {
                self.flush_pending_call(step, layout.as_deref());
            }
            match mark {
                Mark::Stack { slots } => {
                    // Two layouts at one position describe one physical
                    // stack: a slot renamed between them (a variable that
                    // becomes the return value) still holds the same value
                    // here, so it can be found through the rename.
                    if let Some(prev) = layout.as_ref().filter(|p| p.len() == slots.len()) {
                        for (old, new) in prev.iter().zip(&slots) {
                            if old != new {
                                self.renames.push((*old, *new));
                            }
                        }
                    }
                    layout = Some(slots)
                }
                Mark::EnterFun {
                    f_idx,
                    is_builtin,
                    is_inlined,
                    range,
                    ..
                } => {
                    let inside_builtin = self.in_builtin();
                    // The compiler marks a statement's location after its
                    // expression is evaluated, so the call itself is named
                    // only here: step its line in the caller before entering.
                    // (A call that is not inlined enters the callee's own
                    // code, and its mark names the definition instead; the
                    // caller stepped the call's line before the CALL.)
                    if let Some(range) = range.filter(|_| is_inlined) {
                        let depth = self.frames.len();
                        if !is_builtin
                            && self.frames.last().is_some_and(|f| f.registered)
                            && self.last_step != Some((range.file_id, range.line, depth))
                        {
                            self.loc(range, step, layout.as_deref());
                        }
                    }
                    self.frames.push(Frame {
                        f_idx,
                        builtin: is_builtin || inside_builtin,
                        registered: false,
                        pending: !(is_builtin || inside_builtin),
                        vars: Vec::new(),
                    });
                }
                Mark::Var {
                    name,
                    is_parameter,
                    ty_idx,
                    slots,
                } => {
                    if let Some(frame) = self.frames.last_mut() {
                        frame.vars.retain(|b| b.name != name);
                        frame.vars.push(Binding {
                            name,
                            ty_idx,
                            slots,
                            is_parameter,
                        });
                    }
                }
                Mark::LeaveFun {
                    f_idx,
                    ret_slots,
                    range,
                    ..
                } => {
                    self.leave(f_idx, &ret_slots, range, step, layout.as_deref());
                }
                Mark::Loc { range } => self.loc(range, step, layout.as_deref()),
                Mark::Other { .. } => {}
            }
        }
        self.flush_pending_call(step, layout.as_deref());
    }

    fn mark(&self, id: u32) -> Option<&Mark> {
        self.debug.marks.get(id as usize)
    }

    fn in_builtin(&self) -> bool {
        self.frames.last().is_some_and(|f| f.builtin)
    }

    fn fn_name(&self, f_idx: usize) -> String {
        self.debug
            .functions
            .get(&f_idx)
            .map(|f| f.name.clone())
            .unwrap_or_else(|| format!("<function {f_idx}>"))
    }

    fn flush_pending_call(&mut self, step: &VmStep, layout: Option<&[i64]>) {
        let Some(frame) = self.frames.last() else {
            return;
        };
        if !frame.pending {
            return;
        }
        let f_idx = frame.f_idx;
        let params: Vec<(String, usize, Vec<i64>)> = frame
            .vars
            .iter()
            .filter(|b| b.is_parameter)
            .map(|b| (b.name.clone(), b.ty_idx, b.slots.clone()))
            .collect();
        let name = self.fn_name(f_idx);
        let info = self.debug.functions.get(&f_idx);
        let (path, line) = info
            .and_then(|f| f.ident)
            .and_then(|r| {
                self.debug
                    .path_of(r.file_id)
                    .map(|p| (p.to_path_buf(), r.line))
            })
            .unwrap_or_else(|| (std::path::PathBuf::from("<unknown>"), 0));
        let fn_id = self.writer.ensure_function_id(&name, &path, Line(line));
        // Every declared parameter, in order; one the marks do not place is
        // shown as having no value rather than left out.
        let declared: Vec<String> = info.map(|f| f.params.clone()).unwrap_or_default();
        let mut ordered: Vec<(String, Option<Placed>)> = declared
            .iter()
            .map(|d| {
                let placed = params
                    .iter()
                    .find(|(n, _, _)| n == d)
                    .map(|(_, ty, slots)| (*ty, slots.clone()));
                (d.clone(), placed)
            })
            .collect();
        for (pname, ty, slots) in &params {
            if !declared.contains(pname) {
                ordered.push((pname.clone(), Some((*ty, slots.clone()))));
            }
        }
        let mut args = Vec::new();
        for (pname, placed) in ordered {
            let shown = placed.and_then(|(ty, slots)| self.value(ty, &slots, step, layout));
            let rec = match shown {
                Some(v) => self.record(&v),
                None => self.no_value(ARG_NOT_PLACED),
            };
            args.push(self.writer.arg(&pname, rec));
        }
        self.writer.register_call(fn_id, args);
        self.summary.calls += 1;
        let frame = self.frames.last_mut().unwrap();
        frame.pending = false;
        frame.registered = true;
        // The entry step, at the function's definition: the call's
        // arguments are shown there.
        if let Some(ident) = info.and_then(|f| f.ident) {
            if self.debug.path_of(ident.file_id).is_some() {
                self.writer.register_step(&path, Line(line));
                self.summary.steps += 1;
                self.last_step = Some((ident.file_id, line, self.frames.len()));
            }
        }
    }

    fn leave(
        &mut self,
        f_idx: usize,
        ret_slots: &[i64],
        range: Option<SrcRange>,
        step: &VmStep,
        layout: Option<&[i64]>,
    ) {
        // Frames above the one being left were abandoned (an exception
        // unwound them): close them without a value.
        if !self.frames.iter().any(|f| f.f_idx == f_idx) {
            return;
        }
        while self.frames.last().is_some_and(|f| f.f_idx != f_idx) {
            let f = self.frames.pop().unwrap();
            if f.registered {
                let value = self.no_value(UNWOUND);
                self.writer.register_return(value);
            }
        }
        if !self.frames.last().unwrap().registered {
            self.frames.pop();
            return;
        }
        // The return statement the compiler names, as a step of its own
        // unless the function's last step was already on that line.
        if let Some(range) = range {
            let depth = self.frames.len();
            if self.last_step != Some((range.file_id, range.line, depth)) {
                self.loc(range, step, layout);
            }
        }
        self.frames.pop();
        let ret_ty = self.debug.functions.get(&f_idx).and_then(|f| f.return_ty);
        let returns_void = ret_ty
            .and_then(|ty| self.debug.ty(ty))
            .is_some_and(|t| t["kind"] == "void");
        // A `void` function returns nothing, whatever slots its leave mark
        // names (a `mutate self` method names the mutated `self`).
        let value = if returns_void || ret_ty.is_none() {
            NONE_VALUE
        } else {
            match ret_ty.and_then(|ty| self.value(ty, ret_slots, step, layout)) {
                Some(v) => self.record(&v),
                None => self.no_value(NOT_PLACED),
            }
        };
        self.writer.register_return(value);
    }

    fn loc(&mut self, range: SrcRange, step: &VmStep, layout: Option<&[i64]>) {
        if self.in_builtin() {
            return;
        }
        let Some(path) = self.debug.path_of(range.file_id).map(Path::to_path_buf) else {
            return;
        };
        // An exception may have abandoned frames: the location's own
        // function, if it is on the stack, is the current one.
        if let Some(owner) = self.debug.function_containing(&range) {
            if let Some(depth) = self.frames.iter().rposition(|f| f.f_idx == owner) {
                while self.frames.len() > depth + 1 {
                    let f = self.frames.pop().unwrap();
                    if f.registered {
                        let value = self.no_value(UNWOUND);
                        self.writer.register_return(value);
                    }
                }
            }
        }
        self.writer.register_step(&path, Line(range.line));
        self.summary.steps += 1;
        self.last_step = Some((range.file_id, range.line, self.frames.len()));
        let vars: Vec<(String, usize, Vec<i64>)> = self
            .frames
            .last()
            .map(|f| {
                f.vars
                    .iter()
                    .map(|b| (b.name.clone(), b.ty_idx, b.slots.clone()))
                    .collect()
            })
            .unwrap_or_default();
        for (name, ty, slots) in vars {
            if let Some(v) = self.value(ty, &slots, step, layout) {
                let rec = self.record(&v);
                self.writer.register_variable_with_full_value(&name, rec);
            }
        }
    }

    /// The value of IR `slots` of type `ty`, read from the step's stack
    /// through the stack layout marked at that step.
    fn value(
        &self,
        ty: usize,
        slots: &[i64],
        step: &VmStep,
        layout: Option<&[i64]>,
    ) -> Option<Shown> {
        let layout = layout?;
        if layout.len() > step.stack.len() {
            return None;
        }
        let base = step.stack.len() - layout.len();
        let mut items = Vec::with_capacity(slots.len());
        for slot in slots {
            let mut slot = *slot;
            let mut i = layout.iter().rposition(|s| *s == slot);
            // Follow renames made at this position (never across steps).
            for _ in 0..self.renames.len() {
                if i.is_some() {
                    break;
                }
                let Some(&(_, new)) = self.renames.iter().find(|(old, _)| *old == slot) else {
                    break;
                };
                slot = new;
                i = layout.iter().rposition(|s| *s == slot);
            }
            items.push(step.stack[base + i?].clone());
        }
        Some(values::decode(self.debug, ty, &items))
    }

    fn type_id(&mut self, kind: TypeKind, name: &str) -> TypeId {
        let key = (name.to_string(), kind as u8);
        if let Some(id) = self.types.get(&key) {
            return *id;
        }
        let id = self.writer.ensure_type_id(kind, name);
        self.types.insert(key, id);
        id
    }

    fn record(&mut self, v: &Shown) -> ValueRecord {
        match v {
            Shown::Int { value, ty } => {
                let type_id = self.type_id(TypeKind::Int, ty);
                match value.to_i64() {
                    Some(i) => ValueRecord::Int { i, type_id },
                    None => {
                        let (sign, b) = value.to_bytes_be();
                        ValueRecord::BigInt {
                            b,
                            negative: sign == Sign::Minus,
                            type_id,
                        }
                    }
                }
            }
            Shown::Bool { value, ty } => ValueRecord::Bool {
                b: *value,
                type_id: self.type_id(TypeKind::Bool, ty),
            },
            Shown::Null { ty } => ValueRecord::None {
                type_id: self.type_id(TypeKind::None, ty),
            },
            Shown::Address { text, ty } => ValueRecord::String {
                text: text.clone(),
                type_id: self.type_id(TypeKind::String, ty),
            },
            Shown::Struct { ty, fields } => {
                let field_values = fields.iter().map(|(_, f)| self.record(f)).collect();
                ValueRecord::Struct {
                    field_values,
                    type_id: self.type_id(TypeKind::Struct, ty),
                }
            }
            Shown::Tensor { ty, items } => {
                let elements = items.iter().map(|f| self.record(f)).collect();
                ValueRecord::Tuple {
                    elements,
                    type_id: self.type_id(TypeKind::Tuple, ty),
                }
            }
            Shown::Text { text, ty } => ValueRecord::String {
                text: text.clone(),
                type_id: self.type_id(TypeKind::String, ty),
            },
            Shown::Variant { ty, variant, value } => ValueRecord::Variant {
                discriminator: variant.clone(),
                contents: Box::new(self.record(value)),
                type_id: self.type_id(TypeKind::Variant, ty),
            },
            Shown::Untyped { ty, raw } => ValueRecord::Raw {
                r: raw.clone(),
                type_id: self.type_id(TypeKind::Raw, ty),
            },
        }
    }
}

/// An integer argument, as the CLI spells it.
pub fn parse_int_arg(s: &str) -> Result<BigInt> {
    s.trim()
        .parse::<BigInt>()
        .map_err(|e| eyre::eyre!("`{s}` is not an integer: {e}"))
}
