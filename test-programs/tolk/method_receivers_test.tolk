// Exercises Tolk methods with receivers: `fun Bag.total(self)` reads a
// struct, `fun Bag.add(mutate self, ...)` modifies it in place, a static
// `fun Bag.create(...)` builds one, and `fun int.clampTo(self, ...)` is a
// method on a primitive type. The struct contents come from the arguments.
// Recorded with: --arg 7 --arg 3

struct Bag {
    a: int;
    b: int;
}

fun Bag.create(a: int, b: int): Bag {
    return { a, b };
}

fun Bag.total(self): int {
    return self.a + self.b;
}

fun Bag.add(mutate self, extra: int) {
    self.a += extra;
    self.b -= 1;
}

fun int.clampTo(self, limit: int): int {
    return self > limit ? limit : self;
}

fun main(x: int, y: int): int {
    var bag = Bag.create(x, y);
    bag.add(x * y);
    var sum = bag.total();
    var clamped = sum.clampTo(25);
    return clamped + bag.b;
}
