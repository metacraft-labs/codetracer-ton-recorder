// Helper module imported by `imports_test.tolk`: a struct type and two
// functions defined here are used from the importing file, so steps in
// these functions belong to this file. Not compiled on its own (it has
// no entry point).

struct Pair {
    a: int;
    b: int;
}

fun double(x: int): int {
    var d = x + x;
    return d;
}

fun Pair.sum(self): int {
    var s = self.a + self.b;
    return s;
}
