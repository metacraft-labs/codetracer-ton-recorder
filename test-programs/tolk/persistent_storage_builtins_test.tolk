// Exercises the built-in spelling of the persistent-data primitives:
// `load_data()` and `save_data(<cell>)` called directly, in a contract
// that defines no function of either name.  The recorder reads them as
// `get_data()` / `set_data(<cell>)` and writes the same Read / Write
// io_events tagged `TonGetData` / `TonSetData`; the event text names
// the spelling the source used and carries the cell's payload.
//
// The contract's own `load_state()` / `save_state(st)` wrap the two
// calls around a `Storage` struct: `compute()` seeds the data cell
// with counter 7 and owner 42, then `bump_counter()` loads it, bumps
// the counter and saves the result (counter 8).
//
// `persistent_storage_test.tolk` covers the other shape: a contract
// that defines its own `load_data()` / `save_data()` over
// `get_data()` / `set_data()`, which run as ordinary functions.

struct Storage {
    counter: int;
    owner: int;
}

fun load_state(): Storage {
    var raw: cell = load_data();
    var s: slice = raw.beginParse();
    var counter: int = s.loadInt(32);
    var owner: int = s.loadInt(32);
    var st: Storage = Storage { counter: counter, owner: owner };
    return st;
}

fun save_state(st: Storage): int {
    var b: builder = beginCell();
    var b1: builder = b.storeInt(st.counter, 32);
    var b2: builder = b1.storeInt(st.owner, 32);
    var c: cell = b2.endCell();
    save_data(c);
    var saved_marker: int = 1;
    return saved_marker;
}

fun bump_counter(): int {
    var st: Storage = load_state();
    var current: int = st.counter;
    var next: int = current + 1;
    var updated: Storage = Storage { counter: next, owner: st.owner };
    var ack: int = save_state(updated);
    return next;
}

fun compute(): int {
    var seed_b: builder = beginCell();
    var seed_b1: builder = seed_b.storeInt(7, 32);
    var seed_b2: builder = seed_b1.storeInt(42, 32);
    var seed_c: cell = seed_b2.endCell();
    save_data(seed_c);
    var bumped: int = bump_counter();
    return bumped;
}

fun main(): int {
    return compute();
}
