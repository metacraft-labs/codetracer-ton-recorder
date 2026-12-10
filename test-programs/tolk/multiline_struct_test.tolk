// Exercises struct and tensor literals written across several lines:
// a `Point` literal with one field per line, and a three-element tensor
// with one element per line, both built from run-time values.
// Recorded with: --arg 3 --arg 4

struct Point {
    x: int;
    y: int;
}

fun makePoint(a: int, b: int): Point {
    var p: Point = {
        x: a,
        y: b,
    };
    return p;
}

fun makeTriple(a: int, b: int): (int, int, int) {
    var t: (int, int, int) = (
        a + b,
        a * b,
        a - b
    );
    return t;
}

fun main(a: int, b: int): int {
    var p = makePoint(a, b);
    var sq = p.x * p.x + p.y * p.y;
    var t = makeTriple(a, b);
    var total = t.0 + t.1 + t.2;
    return sq * 100 + total;
}
