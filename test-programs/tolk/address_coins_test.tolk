// Exercises TON's domain types `address` and `coins`: an internal address
// is parsed from workchain-0 bits holding a hash, then the address and a
// fee-adjusted `coins` amount are serialized with `storeAddress` /
// `storeCoins`, read back with `loadAddress` / `loadCoins`, and the address
// is taken apart again. The hash and the amount come from the arguments.
// Recorded with: --arg 51966 --arg 1500

@noinline // so the returned cell is shown: inlined, the compiler places no slot for it
fun ownerBits(hash: int): cell {
    return beginCell().storeUint(0b100, 3).storeInt(0, 8).storeUint(hash, 256).endCell();
}

fun withFee(amount: coins, feePercent: int): coins {
    var fee = amount * feePercent / 100;
    var total: coins = amount + fee;
    return total;
}

@noinline // so the returned cell is shown: inlined, the compiler places no slot for it
fun pack(owner: address, amount: coins): cell {
    return beginCell().storeAddress(owner).storeCoins(amount).endCell();
}

fun main(hash: int, nanotons: int): int {
    var bits = ownerBits(hash).beginParse();
    var owner = bits.loadAddress();
    var amount = withFee(nanotons as coins, 3);
    var s = pack(owner, amount).beginParse();
    var readOwner = s.loadAddress();
    var readAmount = s.loadCoins();
    var (wc, readHash) = readOwner.getWorkchainAndHash();
    assert (readOwner == owner) throw 101;
    return wc + readHash + (readAmount as int);
}
