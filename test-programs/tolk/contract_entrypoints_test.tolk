// The contract's own entry points: `onInternalMessage` (an internal message
// from another contract) and `onExternalMessage` (a message from outside the
// chain), each reading its message body. The message value is not read:
// the recorder runs an entry point as the node runs a get-method call, so the
// inbound-message parameters (`in.valueCoins`, `in.senderAddress`) are zero.
// Recorded with: --internal-message --msg-value 5000 --msg-body-hex 0000000100000007
// and with: --external-message --msg-body-hex 0000000300000009

fun handleInternal(op: int, amount: int): int {
    var doubled = amount + amount;
    var ack = doubled + op;
    return ack;
}

fun handleExternal(seq: int, step: int): int {
    var bumped = seq + step;
    return bumped;
}

fun onInternalMessage(in: InMessage) {
    var body = in.body;
    var op = body.loadUint(32);
    var amount = body.loadUint(32);
    var processed = handleInternal(op, amount);
    contract.setData(beginCell().storeUint(processed, 32).endCell());
}

fun onExternalMessage(inMsg: slice) {
    var seq = inMsg.loadUint(32);
    var step = inMsg.loadUint(32);
    var processed = handleExternal(seq, step);
    contract.setData(beginCell().storeUint(processed, 32).endCell());
}
