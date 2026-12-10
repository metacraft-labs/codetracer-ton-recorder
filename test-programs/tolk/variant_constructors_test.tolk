// Exercises union types: `Status` is `Pending | Active | Failed`, one
// variant is constructed depending on the run-time argument, and `match`
// dispatches on which variant the value holds.
// Recorded with: --arg 7

struct Pending {}

struct Active {
    n: int;
}

struct Failed {
    reason: int;
}

type Status = Pending | Active | Failed;

fun classify(x: int): Status {
    if (x == 0) {
        return Pending {};
    }
    if (x > 0) {
        return Active { n: x * 2 };
    }
    return Failed { reason: -x };
}

fun score(s: Status): int {
    var result = match (s) {
        Pending => 0,
        Active => s.n + 1,
        Failed => -s.reason,
    };
    return result;
}

fun main(x: int): int {
    var st = classify(x);
    var r = score(st);
    return r;
}
