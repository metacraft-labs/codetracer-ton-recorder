// Two cells on the stack: one whose contents the compiler knows (`Cell<Point>`)
// and one it does not (a plain `cell`).
// Recorded with: --arg 5

struct Point {
    x: int32;
    y: uint8;
}

fun main(a: int) {
    var p: Point = { x: a, y: 7 };
    var typed: Cell<Point> = p.toCell();
    var untyped: cell = beginCell().storeUint(a, 16).endCell();
    return (typed, untyped);
}
