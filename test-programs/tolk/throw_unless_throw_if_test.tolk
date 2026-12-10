// Exercises guards: `assert(cond, code)`, `assert(cond) throw code` and an
// unconditional `throw code`. The first argument passes its guard; the
// second argument fails `assert(probe >= 7) throw 36`, so the run ends in
// an uncaught exception with exit code 36.
// Recorded with: --arg 5 --arg 1

fun guardAmount(value: int): int {
    assert(value != 0, 40);
    return value * 2;
}

fun guardThreshold(probe: int): int {
    assert(probe >= 7) throw 36;
    return probe;
}

fun check(amount: int, probe: int): int {
    var okA = guardAmount(amount);
    var okB = guardThreshold(probe);
    if (okA + okB > 1000) {
        throw 99;
    }
    return okA + okB;
}

fun main(amount: int, probe: int): int {
    return check(amount, probe);
}
