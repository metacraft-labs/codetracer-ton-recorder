// Exercises Tolk's bitwise operators `&`, `|`, `^`, `~`, `<<`, `>>` and
// their compound forms, plus a bit-counting loop driven by `>>`. The
// operands are built from `main`'s arguments, so every result is computed
// at run time.
// Recorded with: --arg 240 --arg 15

fun popCount(v: int): int {
    var bits = 0;
    while (v != 0) {
        bits += v & 1;
        v >>= 1;
    }
    return bits;
}

fun mix(a: int, b: int): int {
    var andAB = a & b;
    var orAB = a | b;
    var xorAB = a ^ b;
    var notA = ~a;
    var shl = a << 4;
    var shr = a >> 2;
    var combined = (andAB | orAB) ^ (xorAB & notA);
    combined |= shl & 0xF00;
    combined ^= shr;
    return combined;
}

fun main(a: int, b: int): int {
    var mixed = mix(a, b);
    var ones = popCount(mixed);
    return mixed * 100 + ones;
}
