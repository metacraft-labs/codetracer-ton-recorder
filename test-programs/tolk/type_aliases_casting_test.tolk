// Exercises `type` aliases and the `as` cast operator: `Fee` and
// `Workchain` are aliases for fixed-width integers, and values move
// between `int`, the aliases and `coins` with `as`.
// Recorded with: --arg 100 --arg 7

type Fee = int32;
type Workchain = int8;

fun applyFee(amount: coins, fee: Fee): coins {
    var net = amount - (fee as coins);
    return net;
}

fun route(wc: Workchain, value: int): int {
    var wide = wc as int;
    return value + wide;
}

fun main(amount: int, fee: int): int {
    var paid: coins = amount as coins;
    var f: Fee = fee as Fee;
    var net = applyFee(paid, f);
    var wc = (fee - 8) as Workchain;
    var routed = route(wc, net as int);
    return routed;
}
