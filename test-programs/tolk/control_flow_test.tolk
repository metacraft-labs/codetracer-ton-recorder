// Exercises Tolk's control-flow constructs: if / else if / else,
// while, repeat and do-while. Every condition and loop count depends on
// `main`'s arguments, so each loop body is executed once per iteration.
// Recorded with: --arg 7 --arg 3

fun classify(raw: int): int {
    var sign = 0;
    if (raw < 0) {
        sign = -1;
    } else if (raw == 0) {
        sign = 0;
    } else {
        sign = 1;
    }
    return sign;
}

fun loopSum(limit: int): int {
    var total = 0;
    var i = 0;
    while (i < limit) {
        total += i;
        i += 1;
    }
    return total;
}

fun repeatCount(times: int): int {
    var counter = 0;
    repeat (times) {
        counter += 2;
    }
    return counter;
}

fun doubleUntil(start: int, bound: int): int {
    var x = start;
    do {
        x = x + x;
    } while (x < bound);
    return x;
}

fun main(a: int, b: int): int {
    var sign = classify(a - b);
    var looped = loopSum(b);
    var repeated = repeatCount(b);
    var grown = doubleUntil(b, a * 4);
    return sign + looped + repeated + grown;
}
