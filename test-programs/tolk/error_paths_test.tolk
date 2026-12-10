// Exercises Tolk's error paths: an `assert ... throw` whose failure is
// caught by `try { } catch (code) { }` and turned into a recovery value,
// then an explicit `throw` that nothing catches. With equal arguments the
// divisor is zero and the run ends with exit code 13; with different
// arguments it ends normally.
// Recorded with: --arg 7 --arg 7

fun risky(n: int): int {
    assert (n <= 5) throw 7;
    return n * 2;
}

fun checkedDiv(a: int, b: int): int {
    if (b == 0) {
        throw 13;
    }
    return a / b;
}

fun main(n: int, limit: int): int {
    var base = n + limit;
    var recovered = 0;
    try {
        recovered = risky(n);
    } catch (code) {
        recovered = code + 100;
    }
    var ratio = checkedDiv(recovered, n - limit);
    return base + ratio;
}
