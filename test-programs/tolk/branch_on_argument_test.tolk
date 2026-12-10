// The branch taken depends on `main`'s argument, which exists only at run
// time: a trace of this program can only come from executing it.
// Recorded with: --arg 20
// and with: --arg 1

fun bump(x: int): int {
    var s = x + 3;
    return s * 2;
}

fun main(x: int): int {
    var y = bump(x);
    if (y > 10) {
        y -= 1;
    }
    return y;
}
