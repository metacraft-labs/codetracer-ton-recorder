// Exercises `import "file.tolk"`: a struct and functions declared in
// another source file are used here, so the trace moves between files.
// Recorded with: --arg 5 --arg 4

import "imports_helpers.tolk";

fun main(x: int, y: int): int {
    var d = double(x);
    var p: Pair = { a: d, b: y };
    var s = p.sum();
    var total = d * s;
    return total;
}
