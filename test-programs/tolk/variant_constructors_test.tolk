// Exercises variant-constructor coverage by modelling a small
// Status sum type as three sibling structs (`Pending`, `Active`,
// `Failed`).  The recorder treats the three constructors as
// `ValueRecord::Variant` rather than `ValueRecord::Struct` so the
// downstream consumer sees an Option-equivalent shape with the
// constructor name as the discriminator.
//
// Tolk's actual `type Status = ... | ... | ...` union syntax is
// still in flux at the language level (the TON team's roadmap lists
// proper algebraic types as a future feature), so this fixture
// approximates it via the most-portable shape: a one-field struct
// per variant, distinguished at the recorder level.  Each struct's
// type name (`Pending`, `Active`, `Failed`) becomes the variant
// discriminator and the struct's field tuple becomes the variant
// contents.  `Active` carries an `int`, `Failed` a `slice`.
//
// The nullable shorthand `int?` (`int | null`) is the other union
// Tolk code meets everywhere: `bonus_for` returns either an `int` or
// `null`.  Both cases surface as `ValueRecord::Variant` of type
// `int?`, the discriminator naming the case (`int` / `null`), and a
// local keeps its declared `int?` when it is assigned again.
//
// `Box<T>` is a generic struct, not a union: it surfaces as a
// `ValueRecord::Struct`.
//
// Spec-compliant recording surfaces:
//   * three `ValueRecord::Variant` bindings (one per constructor),
//   * each carrying a `Struct` contents with the per-constructor
//     fields,
//   * `int?` values as `Variant`s of type `int?`, before and after
//     a reassignment,
//   * the `Box<int>` value as a `Struct`.

type Status = Pending | Active | Failed;

struct Pending {
    placeholder: int;
}

struct Active {
    n: int;
}

struct Failed {
    reason: slice;
}

struct Box<T> {
    value: T;
}

fun dispatch_pending(): int {
    var s: Pending = Pending { placeholder: 0 };
    var result: int = s.placeholder;
    return result;
}

fun dispatch_active(): int {
    var s: Active = Active { n: 7 };
    var result: int = s.n;
    return result;
}

fun dispatch_failed(): int {
    var s: Failed = Failed { reason: "no funds" };
    var result: int = 0 - 1;
    return result;
}

fun bonus_for(level: int): int? {
    if (level > 2) {
        return level * 10;
    }
    return null;
}

fun dispatch_optional(): int {
    var hit: int? = bonus_for(3);
    var miss: int? = bonus_for(1);
    var later: int? = miss;
    later = 12;
    var boxed: Box<int> = Box<int> { value: 30 };
    return boxed.value;
}

fun compute(): int {
    var p: int = dispatch_pending();
    var a: int = dispatch_active();
    var f: int = dispatch_failed();
    var o: int = dispatch_optional();
    var total: int = p + a + f + o;
    return total;
}

fun main(): int {
    return compute();
}
