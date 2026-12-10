// Canonical cross-recorder flow fixture: straight-line arithmetic in a
// helper called from `main`, with the inputs supplied at run time.
// Recorded with: --arg 10 --arg 32
fun compute(a: int, b: int): int {
    var sum_val = a + b;
    var doubled = sum_val * 2;
    var final_result = doubled + a;
    return final_result;
}

fun main(a: int, b: int): int {
    return compute(a, b);
}
