// Exercises a double exception: an exception raised while the VM jumps to
// the exception handler. The handler installed here needs three stack
// values and the VM passes two, so dividing by zero (integer overflow,
// code 4) raises a stack underflow (code 2) on the way to the handler, and
// the run ends with that second code, as the node's VM ends it. With a
// non-zero divisor nothing is raised and the handler is never used.
// Recorded with: --arg 0
// and with: --arg 5

fun installHandlerNeedingThreeArgs(): void
    asm "<{ }>CONT 3 SETNUMARGS c2 POP";

fun divide(a: int, b: int): int {
    return a / b;
}

fun main(divisor: int): int {
    installHandlerNeedingThreeArgs();
    return divide(100, divisor);
}
