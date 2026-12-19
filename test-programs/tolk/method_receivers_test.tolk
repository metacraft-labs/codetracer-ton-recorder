// Exercises Tolk's method-receiver syntax: `fun (self T) name()` —
// a Tolk-native idiom for attaching methods to a struct type so call
// sites can write `bag.length()` instead of `length(bag)`.  This is
// the canonical OO-flavoured surface that real Tolk contracts use
// for collection types (vectors, maps, queues) and for any helper
// that logically belongs to a particular struct.
//
// Pre-this-fixture the parser only recognised `fun NAME(params)`;
// the receiver-bearing `fun (self Bag) length()` declaration was
// either dropped or mis-parsed (the empty function name caused the
// declaration to be skipped).  Spec-compliant recording: each
// receiver-bearing helper registers under a qualified name
// `Bag.length` / `Bag.head`; method calls `bag.length()` resolve via
// the receiver's type to the qualified name and produce normal
// Call/Return events with `self` bound to the caller's struct.
//
// `Bag` keeps its items in a TVM `tuple`: `compute()` builds one with
// `createEmptyTuple()` and three `push` calls, `length()` returns
// `self.items.size()` and `head()` returns `self.items.get<int>(0)`,
// so each method reads the receiver it is handed.

struct Bag {
    items: tuple;
}

fun (self Bag) length(): int {
    return self.items.size();
}

fun (self Bag) head(): int {
    return self.items.get<int>(0);
}

fun compute(): int {
    var items: tuple = createEmptyTuple();
    items.push(10);
    items.push(20);
    items.push(30);
    var bag: Bag = Bag { items: items };
    var n: int = bag.length();
    var h: int = bag.head();
    var total: int = n + h;
    return total;
}

fun main(): int {
    return compute();
}
