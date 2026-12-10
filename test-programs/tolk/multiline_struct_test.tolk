// Exercises the recorder's multi-line struct- and tuple-literal
// parsing.  Pre-this-fixture the hand-rolled parser was strictly
// line-oriented: a struct literal had to fit on one source line, so
// `Point { x: 3, y: 4 }` parsed but the same value split across
// `Point {`, `    x: 3,`, `    y: 4`, `}` did not.  Real-world Tolk
// contracts routinely break long literals across lines for
// readability — this fixture pins the multi-line shape end-to-end so
// the equivalent single-line literal in `tuples_structs_test.tolk`
// keeps producing the same `ValueRecord::Struct` / `ValueRecord::Tuple`
// shape regardless of source-level line breaks.
//
// Two helpers cover the matrix:
//
//   * `make_point()` declares a `Point` literal split across four
//     lines (open brace alone, each field on its own line, close
//     brace alone).  Recorder must surface `p` as
//     `ValueRecord::Struct { fields: [Int(3), Int(4)] }`.
//   * `make_triple()` declares a tuple literal split across four
//     lines (open paren alone, each element on its own line, close
//     paren alone).  Recorder must surface `t` as
//     `ValueRecord::Tuple { elements: [Int(11), Int(22), Int(33)] }`.
//   * `make_pair()` splits a tuple of two long variable names across
//     lines.  `p` and `pair` hold the same values as the single-line
//     `Point { x: 3, y: 4 }` and `(10, 20)` in
//     `tuples_structs_test.tolk`, so the two recordings can be compared
//     value for value.

struct Point {
    x: int;
    y: int;
}

fun make_point(): int {
    var p: Point = Point {
        x: 3,
        y: 4
    };
    var sq: int = p.x * p.x + p.y * p.y;
    return sq;
}

fun make_triple(): int {
    var t: (int, int, int) = (
        11,
        22,
        33
    );
    var first: int = t.0;
    var second: int = t.1;
    var third: int = t.2;
    var total: int = first + second + third;
    return total;
}

fun make_pair(): int {
    var very_long_first_value: int = 10;
    var very_long_second_value: int = 20;
    var pair: (int, int) = (
        very_long_first_value,
        very_long_second_value
    );
    var pair_sum: int = pair.0 + pair.1;
    return pair_sum;
}

fun compute(): int {
    var pt: int = make_point();
    var tr: int = make_triple();
    var pr: int = make_pair();
    var grand: int = pt + tr + pr;
    return grand;
}

fun main(): int {
    return compute();
}
