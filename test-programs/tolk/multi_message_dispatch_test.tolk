// A contract that dispatches its internal messages on an op code read from
// the message body, the way most TON contracts do. Each message takes a
// different branch; each recording runs the entry point once, for one
// message.
// Recorded with: --internal-message --msg-body-hex 0000000100000032
// and with: --internal-message --msg-body-hex 0000000200000032
// and with: --internal-message --msg-body-hex 0000000300000032

fun handleDeposit(amount: int): int {
    var bumped = amount + 100;
    return bumped;
}

fun handleWithdraw(amount: int): int {
    var penalty = amount + 200;
    return penalty;
}

fun handleQuery(amount: int): int {
    var marker = amount + 300;
    return marker;
}

fun onInternalMessage(in: InMessage) {
    var body = in.body;
    var op = body.loadUint(32);
    var amount = body.loadUint(32);
    var processed = 0;
    if (op == 1) {
        processed = handleDeposit(amount);
    } else if (op == 2) {
        processed = handleWithdraw(amount);
    } else {
        processed = handleQuery(amount);
    }
    contract.setData(beginCell().storeUint(op, 8).storeUint(processed, 32).endCell());
}
