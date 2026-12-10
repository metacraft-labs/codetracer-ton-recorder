// Exercises exceptions the TVM raises by itself rather than by a `throw`:
// a division by zero (integer overflow, code 4) that a `catch` turns into a
// recovery value, then a `storeUint` of a value too wide for its bits (range
// check, code 5) that nothing catches. With a divisor of zero the first is
// raised; with a width the value does not fit the run ends with exit code 5.
// Recorded with: --arg 0 --arg 3
// and with: --arg 2 --arg 16

fun divide(a: int, b: int): int {
    return a / b;
}

fun main(divisor: int, width: int): int {
    var quotient = 0;
    try {
        quotient = divide(100, divisor);
    } catch (code) {
        quotient = code + 1000;
    }
    var packed = beginCell().storeUint(quotient, width).endCell();
    return quotient + packed.beginParse().remainingBitsCount();
}
