// Exercises Tolk's generic functions and generic structs.  Tolk
// supports parametric polymorphism via Rust-style angle brackets:
// `fun max<T>(a: T, b: T): T` declares a function generic over `T`,
// and `max<int>(3, 5)` instantiates it with `T = int` at the call
// site.  Real-world Tolk contracts use this pattern for collection
// helpers (`Vec<T>::push`, `Map<K, V>::get`) and for numeric-domain
// helpers that work uniformly over `int` / `coin` / `Coins` aliases.
//
// Pre-this-fixture the recorder's hand-rolled parser would treat
// `max<T>` as the literal name `max<T>` (the `<` survived the
// `find('(')` cut), and the call site `max<int>(3, 5)` similarly
// became a lookup for the function name `max<int>` — neither
// resolved against the registered `max<T>` declaration.
//
// Spec-compliant recording surfaces:
//   * the generic helper registers under the bare name `max` (the
//     `<T>` is stripped at registration so monomorphised call sites
//     find it),
//   * each monomorphised instantiation surfaces with the value kind
//     of its type argument on both formals, the `T`-typed local and
//     the return value: `max<int>` works on `int`s, `max<coin>` on
//     `coin`s — NOT erased to a single T placeholder,
//   * a generic function that passes its own `T` on (`max<T>(a, 0)`
//     inside `max_or_zero<coin>`) instantiates the callee with the
//     caller's type argument, `coin`,
//   * each instantiation of the generic struct is a type of its own,
//     named by its type argument: `Box<int>`, `Box<coin>`.

struct Box<T> {
    value: T;
}

fun max<T>(a: T, b: T): T {
    var winner: T = a;
    if (b > a) {
        winner = b;
    }
    return winner;
}

fun max_or_zero<T>(a: T): T {
    var r: T = max<T>(a, 0);
    return r;
}

fun take_box(box: Box<int>): int {
    return box.value;
}

fun compute(): int {
    var x: int = max<int>(3, 5);
    var y: int = max<int>(50, 50);
    var fee: coin = max<coin>(120, 300);
    var floor: coin = max_or_zero<coin>(120);
    var b: Box<int> = Box<int> { value: 7 };
    var cb: Box<coin> = Box<coin> { value: floor };
    var z: int = take_box(b);
    var total: int = x + y + z;
    return total;
}

fun main(): int {
    return compute();
}
