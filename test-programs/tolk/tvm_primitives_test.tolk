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
// TVM read, with the primitive's domain type.  Recording the program
// under a different context changes every value accordingly; none is
// a placeholder of the recorder's own.
//
// Fixture shape: a single handler `read_context()` reads each
// primitive into a local and returns a deterministic int summary so
// the trace pins both the binding shape AND the call-exit value.
//
// The recorder's default context is:
//   * now()       → 1_700_000_000
//   * myBalance() → 2_000_000_000  (2 TON in nanoton)
//   * msgSender() → workchain=0, hash=0xCAFE (51966)
//   * myAddress() → workchain=0, hash=0xBEEF (48879)
//
// (see `ContractContext::default` in `src/tvm.rs`).

fun read_context(): int {
    var ts: int = now();
    var bal: coin = myBalance();
    var sender: address = msgSender();
    var here: address = myAddress();
    var summary: int = ts + bal;
    return summary;
}

fun main(): int {
    return read_context();
}
