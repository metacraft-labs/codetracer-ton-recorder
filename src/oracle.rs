//! The differential oracle: the TON node's own emulator.
//!
//! The recorder observes execution on tycho-vm, a Rust implementation of the
//! TVM, not on the node's binary. Its claim to show what the chain executes
//! is therefore only as good as a check against the node's own VM, run on
//! the same input and compared step by step. That check is this module.
//!
//! **The oracle** is the TON transaction emulator — the node's C++ VM,
//! compiled to WebAssembly and shipped in `@ton/sandbox` — run by
//! `js/node-oracle.mjs` on the same code, data, method, arguments, time,
//! balance, address and gas limit, with its most verbose VM log
//! (`full_location_stack_verbose`). Its log is parsed into steps and compared
//! with the steps tycho-vm took, in order:
//!
//! 1. **position** — the code cell hash and bit offset of the instruction
//!    (the node prints none for an implicit `RET`, and a step it gives no
//!    position is a disagreement unless ours is one). The node prints the
//!    bit offset only; the reference offset is not compared;
//! 2. **stack** — the whole stack before the instruction. Integers and nulls
//!    are compared exactly; cells, slices and builders by the representation
//!    hash of their contents (the node prints them as BoCs); tuples item by
//!    item; continuations by type only, because the node's rendering of one
//!    is a BoC of its whole state, `c7` included, which the two VMs build
//!    differently and the programs under test do not read. A tuple the node
//!    prints as a Lisp-style list, `(a b …)`, is compared by type only.
//!
//!    The node's logger cuts every log line at 128 KiB, which a stack
//!    holding a continuation's BoC reaches, and a run whose stacks hold
//!    large cells can exhaust the emulator's memory at this log level. Such
//!    a step (or such a whole run) is compared against the node's compact
//!    log level (`full_location_stack`) instead, where a cell prints as its
//!    hash, a builder as its own cell's bits, a slice as its root cell's
//!    bits with its bit and reference ranges, and a continuation as its
//!    type: there, cells referenced from a slice or a builder are not
//!    compared. If the compact line is cut too, only the values before the
//!    cut are compared. The report counts both kinds of step apart from
//!    the steps compared in full;
//! 3. **exception** — the code of an exception the instruction raised
//!    itself, and of a second one raised while handling it (a double
//!    exception); the node does not report one an explicit `THROW*` raises,
//!    whose effect is in the next step's position and stack;
//! 4. **gas** — the gas remaining after the instruction (the node logs none
//!    after an instruction that raised an exception; the gas it cost is in
//!    the next step's figure, or the run's gas used);
//!
//! then the number of steps, the exit code and the gas used. The first
//! difference is reported with the step, the field and both values.

use std::fmt;

use base64::Engine;
use eyre::{eyre, Context, Result};
use tycho_types::boc::Boc;
use tycho_types::cell::{Cell, CellBuilder};
use tycho_vm::RcStackValue;

use crate::compile::run_helper;
use crate::execution::{ExecParams, Execution, StackArg, VmStep};

/// One step of the node's VM log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeStep {
    /// The stack before the instruction, normalized (see the module docs).
    pub stack: Vec<String>,
    /// Code cell hash (upper-case hex) and bit offset; `None` for an
    /// implicit `RET`.
    pub pos: Option<(String, u16)>,
    /// The instruction, as the node spells it.
    pub instruction: String,
    /// Gas remaining after the instruction. The node logs none for an
    /// instruction that raised an exception itself.
    pub gas_after: Option<i64>,
    /// The code of the exception the instruction raised itself (not by an
    /// explicit `THROW*`, which the node does not report).
    pub raised: Option<i32>,
    /// The code of a second exception raised while handling `raised` (a
    /// double exception), which ends the run.
    pub raised_while_handling: Option<i32>,
    /// The node cut its log line short (it truncates lines at 128 KiB, which
    /// a continuation's rendering can fill): `stack` holds only the values
    /// before the cut, bottom first.
    pub stack_truncated: bool,
    /// `stack` is from the node's compact log level (see the module docs),
    /// normalized as [`normalize_ours_compact`] normalizes ours.
    pub compact: bool,
}

/// The node's run of one execution.
#[derive(Debug, Clone)]
pub struct NodeRun {
    pub steps: Vec<NodeStep>,
    pub exit_code: i32,
    pub gas_used: u64,
}

/// The first difference between the two runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disagreement {
    /// The step (0-based); for a run-level field, the number of steps.
    pub step: usize,
    /// `position`, `stack`, `gas`, `steps`, `exit_code` or `gas_used`.
    pub field: &'static str,
    pub ours: String,
    pub node: String,
    /// The node's instruction at that step, when there is one.
    pub instruction: String,
}

/// The outcome of one comparison.
#[derive(Debug, Clone)]
pub struct Report {
    /// Steps compared before the first difference (all of them when none).
    pub steps_compared: usize,
    pub our_steps: usize,
    pub node_steps: usize,
    /// Steps whose stack was compared at the node's compact log level,
    /// because its full line was cut or its full log could not be produced.
    pub compact_stacks: usize,
    /// Steps whose node stack line was truncated at both levels, so only
    /// the values before the cut were compared.
    pub partial_stacks: usize,
    pub first_disagreement: Option<Disagreement>,
}

impl Report {
    pub fn agrees(&self) -> bool {
        self.first_disagreement.is_none()
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.first_disagreement {
            None => {
                write!(
                    f,
                    "agreement on all {} steps (tycho-vm {}, node {})",
                    self.steps_compared, self.our_steps, self.node_steps
                )?;
                if self.compact_stacks > 0 || self.partial_stacks > 0 {
                    let full = self.steps_compared - self.compact_stacks - self.partial_stacks;
                    write!(f, "; stacks: {full} compared in full")?;
                }
                if self.compact_stacks > 0 {
                    write!(
                        f,
                        ", {} at the node's compact log level (continuations by type, \
                         slices and builders by their own cell's bits and references)",
                        self.compact_stacks
                    )?;
                }
                if self.partial_stacks > 0 {
                    write!(
                        f,
                        ", {} only partially, up to the node's truncated log line",
                        self.partial_stacks
                    )?;
                }
                Ok(())
            }
            Some(d) => write!(
                f,
                "disagreement at step {} on {} ({}): tycho-vm `{}`, node `{}`",
                d.step, d.field, d.instruction, d.ours, d.node
            ),
        }
    }
}

fn boc_hash(hex: &str) -> String {
    match hex::decode(hex).ok().and_then(|b| Boc::decode(b).ok()) {
        Some(cell) => cell.repr_hash().to_string().to_uppercase(),
        None => format!("<undecodable {hex}>"),
    }
}

/// Normalize one value of the node's stack rendering.
fn normalize_node_token(tok: &str) -> String {
    for (prefix, tag) in [("CS{", "CS"), ("BC{", "BC"), ("C{", "C")] {
        if let Some(rest) = tok.strip_prefix(prefix) {
            return format!("{tag}:{}", boc_hash(rest.trim_end_matches('}')));
        }
    }
    if tok.starts_with("Cont{") {
        return "Cont".into();
    }
    if tok == "()" {
        return "null".into();
    }
    if let Some(inner) = tok.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        return tuple_of(split_stack(inner).iter().map(|t| normalize_node_token(t)));
    }
    if tok.starts_with('(') {
        // The node prints a tuple that forms a Lisp-style list as `(a b …)`,
        // flattening its nesting. Its items are not compared.
        return LIST.into();
    }
    tok.to_string()
}

/// Split a node stack line's contents into values, keeping `{...}`, `(...)`
/// and `[...]` groups whole.
fn split_stack(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    for ch in s.chars() {
        match ch {
            '{' | '(' | '[' => {
                depth += 1;
                cur.push(ch);
            }
            '}' | ')' | ']' => {
                depth -= 1;
                cur.push(ch);
            }
            c if c.is_whitespace() && depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Parse the node's `full_location_stack_verbose` VM log into steps.
pub fn parse_vm_log(log: &str) -> Vec<NodeStep> {
    parse_log(log, false)
}

/// Parse the node's compact (`full_location_stack`) VM log into steps.
pub fn parse_vm_log_compact(log: &str) -> Vec<NodeStep> {
    parse_log(log, true)
}

fn parse_log(log: &str, compact: bool) -> Vec<NodeStep> {
    let normalize = if compact {
        normalize_node_token_compact
    } else {
        normalize_node_token
    };
    let mut steps: Vec<NodeStep> = Vec::new();
    for line in log.lines() {
        let line = line.trim_end();
        if let Some(rest) = line.strip_prefix("stack: [") {
            let rest = rest.trim();
            let truncated = !rest.ends_with(']');
            let mut items = split_stack(rest.trim_end_matches(']'));
            if truncated {
                // The last value is the one the cut went through.
                items.pop();
            }
            steps.push(NodeStep {
                stack: items.iter().map(|t| normalize(t)).collect(),
                pos: None,
                instruction: String::new(),
                gas_after: None,
                raised: None,
                raised_while_handling: None,
                stack_truncated: truncated,
                compact,
            });
        } else if let Some(rest) = line.strip_prefix("code cell hash: ") {
            let mut parts = rest.split_whitespace();
            let hash = parts.next().unwrap_or("").to_uppercase();
            let offset = parts
                .skip_while(|p| *p != "offset:")
                .nth(1)
                .and_then(|o| o.parse().ok())
                .unwrap_or(u16::MAX);
            if let Some(s) = steps.last_mut() {
                s.pos = Some((hash, offset));
            }
        } else if let Some(rest) = line.strip_prefix("execute ") {
            if let Some(s) = steps.last_mut() {
                s.instruction = rest.to_string();
            }
        } else if let Some(rest) = line.strip_prefix("handling exception code ") {
            if let Some(s) = steps.last_mut() {
                s.raised = rest.split(':').next().and_then(|c| c.trim().parse().ok());
            }
        } else if let Some(rest) = line
            .strip_prefix("exception ")
            .and_then(|r| r.split_once(" while handling exception"))
        {
            if let Some(s) = steps.last_mut() {
                s.raised_while_handling = rest.0.trim().parse().ok();
            }
        } else if let Some(rest) = line.strip_prefix("gas remaining: ") {
            if let Some(s) = steps.last_mut() {
                s.gas_after = rest.trim().parse().ok();
            }
        }
    }
    steps
}

/// Normalize one value of the node's compact (`full_location_stack`)
/// rendering: a cell as its hash, a builder as its own cell's descriptor
/// and data, a slice as its root cell's descriptor and data with its bit
/// and reference ranges, a continuation as its type.
fn normalize_node_token_compact(tok: &str) -> String {
    if let Some(rest) = tok.strip_prefix("C{") {
        return format!("C:{}", rest.trim_end_matches('}').to_uppercase());
    }
    if let Some(rest) = tok.strip_prefix("BC{") {
        return format!("BC~{}", rest.trim_end_matches('}').to_uppercase());
    }
    if let Some(rest) = tok.strip_prefix("CS{Cell{") {
        // CS{Cell{<hex>} bits: a..b; refs: c..d}
        let (hex, ranges) = rest.split_once('}').unwrap_or((rest, ""));
        let ranges = ranges.trim_end_matches('}');
        let bits = ranges
            .split("bits:")
            .nth(1)
            .and_then(|r| r.split(';').next())
            .unwrap_or("")
            .trim();
        let refs = ranges.split("refs:").nth(1).unwrap_or("").trim();
        return format!("CS~{}:{bits}:{refs}", hex.to_uppercase());
    }
    if tok.starts_with("Cont{") {
        return "Cont".into();
    }
    if tok == "()" {
        return "null".into();
    }
    if let Some(inner) = tok.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        return tuple_of(
            split_stack(inner)
                .iter()
                .map(|t| normalize_node_token_compact(t)),
        );
    }
    if tok.starts_with('(') {
        return LIST.into();
    }
    tok.to_string()
}

/// A cell's descriptor bytes and data, in hex, as the node prints them.
fn descriptor_and_data(cell: &Cell) -> String {
    let d = cell.descriptor();
    format!("{:02X}{:02X}{}", d.d1, d.d2, hex::encode_upper(cell.data()))
}

/// Normalize one of tycho-vm's stack values the way the node's compact log
/// level renders it (see [`normalize_node_token_compact`]).
pub fn normalize_ours_compact(v: &RcStackValue) -> String {
    if let Some(c) = v.as_cell() {
        return format!("C:{}", c.repr_hash().to_string().to_uppercase());
    }
    if let Some(b) = v.as_cell_builder() {
        return match b.clone().build() {
            Ok(c) => format!("BC~{}", descriptor_and_data(&c)),
            Err(e) => format!("BC~<{e}>"),
        };
    }
    if let Some(s) = v.as_cell_slice() {
        let r = s.range();
        return format!(
            "CS~{}:{}..{}:{}..{}",
            descriptor_and_data(s.cell()),
            r.offset_bits(),
            r.offset_bits() + r.size_bits(),
            r.offset_refs(),
            r.offset_refs() + r.size_refs()
        );
    }
    if let Some(items) = v.as_tuple() {
        return tuple_of(items.iter().map(normalize_ours_compact));
    }
    normalize_ours(v)
}

/// Normalize one of tycho-vm's stack values the way the node's are.
pub fn normalize_ours(v: &RcStackValue) -> String {
    if v.is_null() {
        return "null".into();
    }
    if let Some(i) = v.as_int() {
        return i.to_string();
    }
    let hash = |c: Cell| c.repr_hash().to_string().to_uppercase();
    if let Some(c) = v.as_cell() {
        return format!("C:{}", hash(c.clone()));
    }
    if let Some(s) = v.as_cell_slice() {
        return match CellBuilder::build_from(s.apply()) {
            Ok(c) => format!("CS:{}", hash(c)),
            Err(e) => format!("CS:<{e}>"),
        };
    }
    if let Some(b) = v.as_cell_builder() {
        return match b.clone().build() {
            Ok(c) => format!("BC:{}", hash(c)),
            Err(e) => format!("BC:<{e}>"),
        };
    }
    if v.as_cont().is_some() {
        return "Cont".into();
    }
    if let Some(items) = v.as_tuple() {
        return tuple_of(items.iter().map(normalize_ours));
    }
    format!("{}", v.display_list())
}

/// A tuple's normalized rendering: its items, in order.
fn tuple_of(items: impl Iterator<Item = String>) -> String {
    format!("[{}]", items.collect::<Vec<_>>().join(" "))
}

/// The node's rendering of a tuple printed as a list, whose items are not
/// compared.
const LIST: &str = "List";

/// Whether our normalized stack matches the node's, item by item. A tuple
/// the node printed as a list matches any tuple of ours.
fn stacks_match(ours: &[String], node: &[String]) -> bool {
    ours.len() == node.len()
        && ours
            .iter()
            .zip(node)
            .all(|(o, n)| o == n || (n == LIST && o.starts_with('[')))
}

fn b64(cell: &Cell) -> String {
    base64::engine::general_purpose::STANDARD.encode(Boc::encode(cell))
}

/// The node's full log level, and its compact one.
const VERBOSE: &str = "full_location_stack_verbose";
const COMPACT: &str = "full_location_stack";

/// Run `params` on the node's emulator.
///
/// The full log level prints every cell and continuation as a BoC. The
/// node cuts each log line at 128 KiB, so a step whose stack holds a large
/// continuation loses the top of its stack, and a run whose stacks hold
/// large cells can exhaust the emulator's memory. For such steps, or such
/// a run, the stack is taken from the compact log level instead, and the
/// steps are marked so (see [`Report`]).
pub fn run_on_node(params: &ExecParams) -> Result<NodeRun> {
    match run_at(params, VERBOSE) {
        Ok(mut run) => {
            if run.steps.iter().any(|s| s.stack_truncated) {
                let compact = run_at(params, COMPACT)?;
                if compact.steps.len() == run.steps.len() {
                    for (s, c) in run.steps.iter_mut().zip(compact.steps) {
                        if s.stack_truncated {
                            s.stack = c.stack;
                            s.stack_truncated = c.stack_truncated;
                            s.compact = true;
                        }
                    }
                }
            }
            Ok(run)
        }
        Err(full) => run_at(params, COMPACT)
            .map_err(|compact| eyre!("{full:#}; at the compact log level: {compact:#}")),
    }
}

/// Run `params` on the node's emulator at its compact log level only.
pub fn run_on_node_compact(params: &ExecParams) -> Result<NodeRun> {
    run_at(params, COMPACT)
}

fn run_at(params: &ExecParams, verbosity: &str) -> Result<NodeRun> {
    let mut stack = params.initial_stack()?;
    // The node emulator pushes the method id itself.
    stack.pop();
    let stack: Vec<serde_json::Value> = stack
        .iter()
        .map(|item| match item {
            StackArg::Int(i) => serde_json::json!({"type": "int", "value": i.to_string()}),
            StackArg::Cell(c) => serde_json::json!({"type": "cell", "boc64": b64(c)}),
            StackArg::Slice(c) => serde_json::json!({"type": "slice", "boc64": b64(c)}),
        })
        .collect();
    let request = serde_json::json!({
        "codeBoc64": b64(&params.code),
        "dataBoc64": b64(&params.data),
        "methodId": params.method_id,
        "stack": stack,
        "gasLimit": params.gas_limit,
        "unixTime": params.unix_time,
        "balance": params.balance.to_string(),
        "addressHex": hex::encode(params.address),
        "globalVersion": crate::execution::TVM_VERSION,
        "verbosity": verbosity,
    });
    let out = run_helper("node-oracle.mjs", &[], request.to_string().as_bytes())?;
    let doc: serde_json::Value =
        serde_json::from_slice(&out).context("node-oracle.mjs did not print JSON")?;
    if doc["success"] != true {
        return Err(eyre!("the node emulator failed: {}", doc["error"]));
    }
    Ok(NodeRun {
        steps: parse_log(doc["vmLog"].as_str().unwrap_or(""), verbosity == COMPACT),
        exit_code: doc["exitCode"]
            .as_i64()
            .and_then(|c| i32::try_from(c).ok())
            .ok_or_else(|| eyre!("the node emulator reported no exit code: {doc}"))?,
        gas_used: doc["gasUsed"]
            .as_u64()
            .ok_or_else(|| eyre!("the node emulator reported no gas used: {doc}"))?,
    })
}

/// Compare the steps tycho-vm took (and its run's outcome) with the node's.
pub fn compare(ours: &[VmStep], run: &Execution, node: &NodeRun) -> Report {
    let mut report = Report {
        steps_compared: 0,
        our_steps: ours.len(),
        node_steps: node.steps.len(),
        compact_stacks: 0,
        partial_stacks: 0,
        first_disagreement: None,
    };
    let gas_limit_left = |i: usize| -> Option<i64> {
        // Gas remaining after step i: before step i + 1, or at the end.
        match ours.get(i + 1) {
            Some(next) => Some(next.gas_remaining),
            None => ours
                .first()
                .map(|first| first.gas_remaining - run.gas_used as i64),
        }
    };
    for (i, (o, n)) in ours.iter().zip(&node.steps).enumerate() {
        let differ = |field: &'static str, ours: String, node: String| Disagreement {
            step: i,
            field,
            ours,
            node,
            instruction: n.instruction.clone(),
        };
        if let Some((hash, offset)) = &n.pos {
            // For an implicit JMPREF the node logs where the jump lands (the
            // referenced cell, offset 0); tycho-vm is still at the end of
            // the current cell's bits. The same step, located two ways.
            let jump_target = (o.instruction == "implicit JMPREF")
                .then(|| o.pos.cell.reference_cloned(o.pos.refs))
                .flatten();
            let mine = match jump_target {
                Some(target) => (target.repr_hash().to_string().to_uppercase(), 0),
                None => (o.pos.cell_hash().to_string().to_uppercase(), o.pos.bits),
            };
            if mine != (hash.clone(), *offset) {
                report.first_disagreement = Some(differ(
                    "position",
                    format!("{}:{}", mine.0, mine.1),
                    format!("{hash}:{offset}"),
                ));
                return report;
            }
        } else if o.instruction != "implicit RET" {
            // The node logs no position only for an implicit RET.
            report.first_disagreement = Some(differ(
                "position",
                format!("{}:{} ({})", o.pos.cell_hash(), o.pos.bits, o.instruction),
                "none logged".into(),
            ));
            return report;
        }
        let stack: Vec<String> = if n.compact {
            o.stack.iter().map(normalize_ours_compact).collect()
        } else {
            o.stack.iter().map(normalize_ours).collect()
        };
        let comparable = if n.stack_truncated {
            report.partial_stacks += 1;
            stack.len() > n.stack.len() && stacks_match(&stack[..n.stack.len()], &n.stack)
        } else {
            if n.compact {
                report.compact_stacks += 1;
            }
            stacks_match(&stack, &n.stack)
        };
        if !comparable {
            report.first_disagreement = Some(differ(
                "stack",
                format!("[ {} ]", stack.join(" ")),
                format!("[ {} ]", n.stack.join(" ")),
            ));
            return report;
        }
        // An exception the instruction raised itself, not by a THROW*.
        let mine: Vec<i32> = run
            .exceptions
            .iter()
            .filter(|e| e.step == i && !o.instruction.starts_with("THROW"))
            .map(|e| e.code)
            .collect();
        let theirs: Vec<i32> = n
            .raised
            .into_iter()
            .chain(n.raised_while_handling)
            .collect();
        if mine != theirs {
            report.first_disagreement = Some(differ(
                "exception",
                format!("{mine:?}"),
                format!("{theirs:?}"),
            ));
            return report;
        }
        if let Some(g) = n.gas_after {
            let mine = gas_limit_left(i);
            if mine != Some(g) {
                report.first_disagreement = Some(differ("gas", format!("{mine:?}"), g.to_string()));
                return report;
            }
        }
        report.steps_compared = i + 1;
    }
    let end = |field: &'static str, ours: String, node: String| Disagreement {
        step: report.steps_compared,
        field,
        ours,
        node,
        instruction: String::new(),
    };
    if ours.len() != node.steps.len() {
        report.first_disagreement = Some(end(
            "steps",
            ours.len().to_string(),
            node.steps.len().to_string(),
        ));
    } else if run.exit_code != node.exit_code {
        report.first_disagreement = Some(end(
            "exit_code",
            run.exit_code.to_string(),
            node.exit_code.to_string(),
        ));
    } else if run.gas_used != node.gas_used {
        report.first_disagreement = Some(end(
            "gas_used",
            run.gas_used.to_string(),
            node.gas_used.to_string(),
        ));
    }
    report
}
