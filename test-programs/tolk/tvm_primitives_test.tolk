// Exercises Tolk's TVM context primitives backed by continuation
// register c7 (the contract context): `now()` (transaction time,
// `int`), `myBalance()` (contract balance, `coin`), `msgSender()`
// (incoming message's source address, `address`), `myAddress()`
// (this contract's address, `address`).
//
// The recorder installs its contract context in c7 and runs each
// primitive's TVM instruction against it — `NOW`, `BALANCE`,
// `INMSG_SRC` and `MYADDR`, the addresses split into workchain and
// account id by `REWRITESTDADDR` — so every local holds the value
// TVM read.  The locals declare no type: the type each one records
// is the primitive's own.  Recording the program under a different
// context changes every value accordingly; none is a placeholder of
// the recorder's own.
//
// Fixture shape: the message handler reads each primitive into a
// local.  The arguments TVM hands the handler come from the same
// context: `balance` is what `myBalance()` reads, `msgValue` is the
// message's value, and `msgFull` is the message itself, whose header
// the handler parses the usual way — its 4 flag bits, then the source
// address, the sender `msgSender()` reads.  The handler returns a
// deterministic int summary so the trace pins both the binding shape
// AND the call-exit value.
//
// The recorder's default context is:
//   * now()       → 1_700_000_000
//   * myBalance() → 2_000_000_000  (2 TON in nanoton)
//   * msgSender() → workchain=0, hash=0xCAFE (51966)
//   * myAddress() → workchain=0, hash=0xBEEF (48879)
//   * the message's value → 1_000_000_000 (1 TON)
//
// (see `ContractContext::default` in `src/tvm.rs`).

fun onInternalMessage(balance: coin, msgValue: coin, msgFull: cell, msgBody: slice): int {
    val ts = now();
    val bal = myBalance();
    val sender = msgSender();
    val here = myAddress();
    var cs: slice = msgFull.beginParse();
    val flags = cs.loadUint(4);
    var from: address = cs.loadAddress();
    var summary: int = ts + bal;
    return summary;
}
