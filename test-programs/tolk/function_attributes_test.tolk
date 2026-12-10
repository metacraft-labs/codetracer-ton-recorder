// Exercises function attributes: `@method_id(99)` on a helper that keeps
// its own method id, `@inline` (body expanded at the call site),
// `@inline_ref` (body stored in a separate cell and called by reference)
// and `@noinline` (always a real call). All inputs come from the arguments.
// Recorded with: --arg 7 --arg 3

@method_id(99)
fun ownerScore(seed: int): int {
    var score = seed * 6;
    return score;
}

@inline
fun addInline(a: int, b: int): int {
    var sum = a + b;
    return sum;
}

@inline_ref
fun scaleRef(x: int, factor: int): int {
    var scaled = x * factor;
    return scaled;
}

@noinline
fun isPositive(x: int): bool {
    if (x > 0) {
        return true;
    }
    return false;
}

fun main(a: int, b: int): int {
    var owner = ownerScore(a);
    var sum = addInline(a, b);
    var scaled = scaleRef(sum, b);
    var positive = isPositive(a - b * 3);
    return positive ? owner + scaled : owner - scaled;
}
