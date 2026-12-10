// Exercises the contract-context primitives: `blockchain.now()`,
// `contract.getOriginalBalance()` and `contract.getAddress()` (split with
// `getWorkchainAndHash()`). The recorder runs with unix time 1700000000,
// balance 1000000000 nanotons and address 0:000...000.
// Recorded with: --arg 60

fun secondsUntil(deadline: int): int {
    var ts = blockchain.now();
    var left = deadline - ts;
    return left;
}

fun main(offset: int): int {
    var left = secondsUntil(1700000000 + offset);
    var bal: coins = contract.getOriginalBalance();
    var here: address = contract.getAddress();
    var (wc, hash) = here.getWorkchainAndHash();
    var share = bal / (left + 1);
    return share + wc + hash;
}
