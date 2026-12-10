// Exercises Tolk's composite values: a tensor `(int, int)`, a TVM tuple
// `[int, int, int]` and a struct with named fields, each built from the
// run-time arguments, destructured and read back field by field.
// Recorded with: --arg 3 --arg 5

struct Point {
    x: int;
    y: int;
}

fun sumPair(pair: (int, int)): int {
    var (first, second) = pair;
    return first + second;
}

fun sumTuple(t: [int, int, int]): int {
    var head = t.0;
    var rest = t.1 + t.2;
    return head * rest;
}

fun distanceSq(p: Point): int {
    var sq = p.x * p.x + p.y * p.y;
    return sq;
}

fun main(a: int, b: int): int {
    var pair = (a, b);
    var pairTotal = sumPair(pair);
    var tup: [int, int, int] = [a, b, a + b];
    var tupleTotal = sumTuple(tup);
    var pt = Point { x: a, y: b };
    var pointTotal = distanceSq(pt);
    return pairTotal + tupleTotal + pointTotal;
}
