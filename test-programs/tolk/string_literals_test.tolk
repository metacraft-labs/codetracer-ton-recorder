// Exercises string literals: a "text" literal is a `string` (a cell of
// snake-formatted bytes), `.hexToSlice()` and `.literalSlice()` give
// slice constants, and `.crc32()` hashes a literal at compile time.
// The argument selects which text literal is used.
// Recorded with: --arg 1

const OP_TRANSFER = "transfer".crc32();

fun pick(which: int): string {
    if (which == 0) {
        return "abc";
    }
    return "hello, ton";
}

fun main(which: int): int {
    var text = pick(which);
    var len = text.beginParse().remainingBitsCount() / 8;
    var hex: slice = "abcd".hexToSlice();
    var hexByte = hex.loadUint(8);
    var raw: slice = "xyz".literalSlice();
    var first = raw.loadUint(8);
    var op = OP_TRANSFER & 0xFFFF;
    return len * 1000000 + hexByte * 1000 + first + op;
}
