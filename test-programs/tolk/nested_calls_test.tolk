// Four-deep call chain with arguments threaded through every level:
//   main -> outer -> middle -> inner
// Each level adds its own amount, so every return value is distinct.
// Recorded with: --arg 7 --arg 3

fun inner(a: int, b: int): int {
    var c = a * b;
    return c + 1;
}

fun middle(x: int, y: int): int {
    var r = inner(x, y);
    var z = r + 10;
    return z;
}

fun outer(seed: int, k: int): int {
    var p = middle(seed, k);
    var q = p + 100;
    return q * k;
}

fun main(seed: int, k: int): int {
    var result = outer(seed, k);
    return result - seed;
}
