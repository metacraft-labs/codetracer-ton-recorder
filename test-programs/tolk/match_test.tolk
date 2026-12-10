// Exercises Tolk's `match` over a union of structs: `pick` builds one of
// three variants from the selector argument, and `score` dispatches on
// the variant with `match`, reading the payload of the matched struct.
// Each call takes a different arm.
// Recorded with: --arg 7 --arg 3

struct Pending { since: int }
struct Active { level: int }
struct Failed { reason: int }

type Status = Pending | Active | Failed;

fun pick(selector: int, payload: int): Status {
    if (selector % 3 == 0) {
        return Pending { since: payload };
    }
    if (selector % 3 == 1) {
        return Active { level: payload * 2 };
    }
    return Failed { reason: payload + 100 };
}

fun score(s: Status): int {
    var result = match (s) {
        Pending => 0,
        Active => s.level,
        Failed => -s.reason,
    };
    return result;
}

fun main(a: int, b: int): int {
    var total = 0;
    var i = 0;
    while (i < 3) {
        var status = pick(a + i, b);
        total += score(status);
        i += 1;
    }
    return total;
}
