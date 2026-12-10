// Exercises Tolk's actual on-chain entry-point hooks:
// `onInternalMessage(...)` (invoked when the contract receives an
// internal message from another contract) and `onExternalMessage(...)`
// (invoked when the contract receives an external message from outside
// the chain).  Real-world TON contracts do NOT declare a `main()` —
// the TVM dispatches incoming messages directly to whichever of these
// hooks matches the message kind.
//
// The recorder recognises both hooks as entry points and runs them in
// canonical order (internal before external).  Each dispatched hook is
// the transaction's real entry function, so it opens its own frame
// directly under the trace's `<toplevel>` root — no synthetic `main()`
// wrapper, and no hook body absorbed into the root.
//
// `owner()` is a get-method: TON clients run it off-chain by its
// method ID (110).  The internal handler also calls it as an ordinary
// function, so it runs here as a nested frame under the handler.
//
// The recorder synthesises an actual for every formal from its
// declared type (`int` formals get 0).

fun handle_internal(amount: int): int {
    var doubled: int = amount + amount;
    var ack: int = doubled + 1;
    return ack;
}

fun handle_external(seq: int): int {
    var bumped: int = seq + 10;
    return bumped;
}

@method_id(110)
fun owner(): address {
    return myAddress();
}

fun onInternalMessage(amount: int): int {
    val boss: address = owner();
    var processed: int = handle_internal(amount);
    return processed;
}

fun onExternalMessage(seq: int): int {
    var processed: int = handle_external(seq);
    return processed;
}
