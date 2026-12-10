// Exercises positional argument passing across a chain of calls with one,
// two and three arguments, including a call whose arguments are themselves
// call results. Every argument derives from `main`'s run-time inputs.
// Recorded with: --arg 7 --arg 3

@noinline
fun add(a: int, b: int): int {
    var sum = a + b;
    return sum;
}

@noinline
fun square(n: int): int {
    var sq = n * n;
    return sq;
}

@noinline
fun weighted(x: int, y: int, w: int): int {
    var mixed = x * w + y;
    return mixed;
}

fun chain(seed: int, step: int): int {
    var doubled = add(seed, seed);
    var squared = square(doubled);
    return weighted(squared, add(doubled, step), step);
}

fun main(a: int, b: int): int {
    var s = add(a, b);
    var q = square(b);
    var c = chain(a, b);
    return s + q + c;
}
