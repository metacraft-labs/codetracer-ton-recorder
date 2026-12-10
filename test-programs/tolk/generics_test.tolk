// Exercises Tolk generics: a generic function `larger<T>` instantiated
// for `int` and for `coins`, and a generic struct `Pair<A, B>` built and
// read through a generic helper. The inputs come from `main`'s arguments.
// Recorded with: --arg 7 --arg 3

struct Pair<A, B> {
    first: A;
    second: B;
}

fun larger<T>(a: T, b: T): T {
    var winner = a;
    if (b > a) {
        winner = b;
    }
    return winner;
}

fun makePair<A, B>(a: A, b: B): Pair<A, B> {
    return { first: a, second: b };
}

fun main(x: int, y: int): int {
    var top = larger<int>(x, y);
    var low = larger(-x, -y);
    var fee = larger<coins>(x as coins, (y * 10) as coins);
    var p = makePair<int, coins>(top, fee);
    var total = p.first + low + (p.second as int);
    return total;
}
