//! Behaviour tests for the symbolic stack tracker (`stack_tracker`).
//!
//! The unit tests in `src/stack_tracker.rs` cover the common path: two
//! named operands, the top two slots, a single entry.  These tests pin the
//! rest of the documented contract: every operator's infix symbol, the
//! "positions count from the top" rule on stacks deeper than two, the
//! out-of-range no-op for `SWAP`/`DUP`, shadowing in `lookup`, which
//! expressions `track_expr` leaves anonymous, and where it splits an
//! expression.  It splits outside parentheses, at the rightmost occurrence
//! of the first operator it finds, trying `+`, `-`, `*`, `/`, `%` in that
//! order.  So `+`/`-` bind looser than `*`/`/`/`%`, and a chain of one
//! operator splits left-associatively, but a chain that mixes operators of
//! one precedence level does not.
//!
//! The recorder calls `track_expr` for every `var` binding with an integer
//! value and discards the result, so none of this reaches a recorded trace:
//! these tests are the only ones that observe it.

use std::collections::HashMap;

use codetracer_ton_recorder::stack_tracker::{track_expr, ArithOp, StackTracker};

fn named(name: &str) -> Option<String> {
    Some(name.to_string())
}

/// Pop every entry, top first, as `(value, name)`.
fn drain(mut tracker: StackTracker) -> Vec<(i64, Option<String>)> {
    std::iter::from_fn(|| tracker.pop()).collect()
}

fn known(vars: &[(&str, i64)]) -> HashMap<String, i64> {
    vars.iter().map(|(n, v)| (n.to_string(), *v)).collect()
}

/// The single derived name `track_expr` produced, or `None` when the
/// result was pushed anonymously.
fn derived_name(expr: &str, vars: &HashMap<String, i64>, result: i64) -> Option<String> {
    let tracker = track_expr(expr, vars, result);
    assert_eq!(
        tracker.depth(),
        1,
        "track_expr leaves exactly the result on the stack"
    );
    let found = tracker.variables_at_step();
    assert!(found.len() <= 1, "at most one named entry, got {found:?}");
    found.into_iter().next().map(|(name, value)| {
        assert_eq!(value, result, "the named entry carries the concrete result");
        name
    })
}

// -- apply_arithmetic ---------------------------------------------------------

#[test]
fn arithmetic_derives_name_with_each_operator_symbol() {
    for (op, expected) in [
        (ArithOp::Add, "a + b"),
        (ArithOp::Sub, "a - b"),
        (ArithOp::Mul, "a * b"),
        (ArithOp::Div, "a / b"),
        (ArithOp::Mod, "a % b"),
    ] {
        let mut tracker = StackTracker::new();
        tracker.push(7, named("a"));
        tracker.push(3, named("b"));
        tracker.apply_arithmetic(op, 1);
        assert_eq!(
            tracker.variables_at_step(),
            vec![(expected.to_string(), 1)],
            "{op:?}"
        );
    }
}

#[test]
fn arithmetic_spells_an_anonymous_left_operand_by_its_value() {
    let mut tracker = StackTracker::new();
    tracker.push(2, None);
    tracker.push(21, named("x"));
    tracker.apply_arithmetic(ArithOp::Mul, 42);
    assert_eq!(tracker.variables_at_step(), vec![("2 * x".to_string(), 42)]);
}

#[test]
fn arithmetic_with_a_single_operand_pushes_an_anonymous_result() {
    let mut tracker = StackTracker::new();
    tracker.push(5, named("a"));
    tracker.apply_arithmetic(ArithOp::Add, 5);
    assert_eq!(tracker.depth(), 1);
    assert!(
        tracker.variables_at_step().is_empty(),
        "no derived name without two operands, got {:?}",
        tracker.variables_at_step()
    );
    assert_eq!(drain(tracker), vec![(5, None)]);
}

// -- apply_swap / apply_dup -----------------------------------------------------

fn abc() -> StackTracker {
    let mut tracker = StackTracker::new();
    tracker.push(1, named("a"));
    tracker.push(2, named("b"));
    tracker.push(3, named("c")); // top
    tracker
}

#[test]
fn swap_positions_count_from_the_top() {
    let mut tracker = abc();
    tracker.apply_swap(0, 1);
    assert_eq!(
        drain(tracker),
        vec![(2, named("b")), (3, named("c")), (1, named("a"))]
    );

    let mut tracker = abc();
    tracker.apply_swap(2, 0);
    assert_eq!(
        drain(tracker),
        vec![(1, named("a")), (2, named("b")), (3, named("c"))]
    );
}

#[test]
fn swap_with_a_position_past_the_bottom_is_a_no_op() {
    for (i, j) in [(0, 3), (3, 0), (3, 3), (1, 10)] {
        let mut tracker = abc();
        tracker.apply_swap(i, j);
        assert_eq!(
            drain(tracker),
            vec![(3, named("c")), (2, named("b")), (1, named("a"))],
            "swap({i}, {j})"
        );
    }
}

#[test]
fn dup_positions_count_from_the_top() {
    let mut tracker = abc();
    tracker.apply_dup(0);
    assert_eq!(tracker.depth(), 4);
    assert_eq!(tracker.pop(), Some((3, named("c"))));

    let mut tracker = abc();
    tracker.apply_dup(2);
    assert_eq!(tracker.pop(), Some((1, named("a"))));
    assert_eq!(tracker.depth(), 3, "the original entries stay in place");
}

#[test]
fn dup_with_a_position_past_the_bottom_is_a_no_op() {
    for i in [3, 4, 100] {
        let mut tracker = abc();
        tracker.apply_dup(i);
        assert_eq!(
            drain(tracker),
            vec![(3, named("c")), (2, named("b")), (1, named("a"))],
            "dup({i})"
        );
    }
}

// -- name_top / lookup ----------------------------------------------------------

#[test]
fn name_top_names_only_the_top_entry() {
    let mut tracker = StackTracker::new();
    tracker.push(1, None);
    tracker.push(2, None);
    tracker.name_top("x".to_string());
    assert_eq!(tracker.variables_at_step(), vec![("x".to_string(), 2)]);
}

#[test]
fn name_top_on_an_empty_stack_does_nothing() {
    let mut tracker = StackTracker::new();
    tracker.name_top("x".to_string());
    assert_eq!(tracker.depth(), 0);
}

#[test]
fn lookup_returns_the_most_recently_pushed_entry_of_a_name() {
    let mut tracker = StackTracker::new();
    tracker.push(1, named("x"));
    tracker.push(5, named("y"));
    tracker.push(2, named("x"));
    assert_eq!(tracker.lookup("x"), Some(2));
    tracker.pop();
    assert_eq!(tracker.lookup("x"), Some(1));
}

// -- track_expr -------------------------------------------------------------------

#[test]
fn track_expr_ignores_surrounding_whitespace() {
    let vars = known(&[("a", 10)]);
    assert_eq!(derived_name("  a  ", &vars, 10).as_deref(), Some("a"));
}

#[test]
fn track_expr_never_names_a_boolean_literal() {
    // `true` and `false` are recognised before the variable lookup, so they
    // stay anonymous even when `known_vars` has an entry of that name.
    let vars = known(&[("true", 1), ("false", 0)]);
    assert_eq!(derived_name("true", &vars, -1), None);
    assert_eq!(derived_name("false", &vars, 0), None);
}

#[test]
fn track_expr_names_each_binary_operator() {
    let vars = known(&[("a", 7), ("b", 3)]);
    assert_eq!(derived_name("a - b", &vars, 4).as_deref(), Some("a - b"));
    assert_eq!(derived_name("a / b", &vars, 2).as_deref(), Some("a / b"));
    assert_eq!(derived_name("a % b", &vars, 1).as_deref(), Some("a % b"));
}

// The split tests below read the split point off the derived name.  The
// operand that is not a known variable has no name, and an operand that is
// neither a known variable nor an integer literal resolves to 0, so the
// derived name spells it `0`.

/// Assert the name `track_expr` derives for each `(expression, result,
/// name)` case.
fn assert_derived_names(vars: &HashMap<String, i64>, cases: &[(&str, i64, &str)]) {
    for &(expr, result, expected) in cases {
        assert_eq!(
            derived_name(expr, vars, result).as_deref(),
            Some(expected),
            "{expr}"
        );
    }
}

#[test]
fn track_expr_splits_a_single_operator_chain_at_its_last_occurrence() {
    // `a - b - c` splits as `(a - b) - c`.
    let vars = known(&[("a", 9), ("b", 3), ("c", 1)]);
    assert_derived_names(
        &vars,
        &[
            ("a - b - c", 5, "0 - c"),
            ("a + b + c", 13, "0 + c"),
            ("a * b * c", 27, "0 * c"),
            ("a / b / c", 3, "0 / c"),
        ],
    );
}

#[test]
fn track_expr_tries_plus_before_minus() {
    // Every `+` is tried before any `-`, whatever their positions.
    // `a - b + c` splits at its last operator only because that one is
    // `+`; `a + b - c` splits as `a + (b - c)`, not `(a + b) - c`.
    let vars = known(&[("a", 9), ("b", 3), ("c", 2)]);
    assert_derived_names(
        &vars,
        &[("a - b + c", 8, "0 + c"), ("a + b - c", 10, "a + 0")],
    );
}

#[test]
fn track_expr_tries_times_then_divide_then_mod() {
    // Likewise `*` before `/` before `%`: `a * b / c` splits as
    // `a * (b / c)` and `a / b % c` as `a / (b % c)`, which under integer
    // division differ from `(a * b) / c` and `(a / b) % c`.
    let vars = known(&[("a", 9), ("b", 3), ("c", 2)]);
    assert_derived_names(
        &vars,
        &[
            ("a * b / c", 13, "a * 0"),
            ("a / b % c", 1, "a / 0"),
            ("a % b * c", 0, "0 * c"),
        ],
    );
}

#[test]
fn track_expr_splits_at_plus_or_minus_before_any_tighter_operator() {
    let vars = known(&[("a", 9), ("b", 3), ("c", 2)]);
    assert_derived_names(
        &vars,
        &[
            ("a + b * c", 15, "a + 0"),
            ("a * b - c", 25, "0 - c"),
            ("a % b + c", 2, "0 + c"),
        ],
    );
}

#[test]
fn track_expr_does_not_split_inside_parentheses() {
    let vars = known(&[("a", 2), ("b", 5), ("c", 3)]);
    let name = derived_name("a + (b - c)", &vars, 4).expect("named result");
    assert!(name.starts_with("a + "), "got {name:?}");

    let name = derived_name("a * (b / c)", &vars, 2).expect("named result");
    assert!(name.starts_with("a * "), "got {name:?}");
}

#[test]
fn track_expr_does_not_split_around_an_operator_missing_an_operand() {
    let vars = known(&[("a", 2)]);
    assert_eq!(derived_name("a +", &vars, 2), None);
    assert_eq!(derived_name("a *", &vars, 2), None);
}
