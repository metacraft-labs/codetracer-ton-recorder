// Exercises cells that carry references: an inner cell is attached with
// `storeRef`, an optional one with `storeMaybeRef`, and a typed `Cell<Point>`
// is created with `toCell()`; on the way back `loadRef`, `loadMaybeRef`
// and `Cell<Point>.load()` recover them. The payloads come from the arguments.
// Recorded with: --arg 7 --arg 3

struct Point {
    x: int32;
    y: int32;
}

@noinline // so the returned cell is shown: inlined, the compiler places no slot for it
fun packOuter(a: int, b: int): cell {
    var inner = beginCell().storeUint(a, 16).endCell();
    var maybe: cell? = b > 0 ? beginCell().storeUint(b, 16).endCell() : null;
    var point: Cell<Point> = Point { x: a, y: b }.toCell();
    return beginCell().storeUint(a + b, 8).storeRef(inner).storeMaybeRef(maybe).storeRef(point).endCell();
}

fun unpack(c: cell): int {
    var s = c.beginParse();
    var marker = s.loadUint(8);
    var sub = s.loadRef().beginParse();
    var innerVal = sub.loadUint(16);
    var maybe = s.loadMaybeRef();
    var maybeVal = maybe == null ? -1 : maybe.beginParse().loadUint(16);
    var pointCell = s.loadRef() as Cell<Point>;
    var p = pointCell.load();
    return marker * 1000 + innerVal * 100 + maybeVal * 10 + p.x * p.y;
}

fun main(a: int, b: int): int {
    var packed = packOuter(a, b);
    return unpack(packed);
}
