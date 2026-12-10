// Exercises Tolk's canonical persistent-storage idiom: a `Storage`
// struct with typed fields, and the contract's own `load_data()` /
// `save_data()` helpers, which decode and encode it through the
// `get_data()` / `set_data()` primitives on the contract's persistent
// data cell.  This is the shape of essentially every real-world TON
// contract (counter, jetton-wallet, NFT-item, ...).
//
// The recorder writes `get_data()` / `set_data()` as Read / Write
// io_events tagged `TonGetData` / `TonSetData`, whose text carries the
// cell's typed payload (`addr(...)`, `coins(...)`, ints), and keeps a
// shadow data cell holding the most recently saved cell.  `compute()`
// seeds it with an initial `Storage`, then `bump_counter()` runs the
// load / mutate / save cycle.

struct Storage {
    owner: address;
    balance: coin;
    counter: int;
}

fun load_data(): Storage {
    val ds = get_data().beginParse();
    var owner: address = ds.loadAddress();
    var balance: coin = ds.loadCoins();
    var counter: int = ds.loadInt(32);
    return Storage { owner: owner, balance: balance, counter: counter };
}

fun save_data(s: Storage) {
    set_data(beginCell().storeAddress(s.owner).storeCoins(s.balance).storeInt(s.counter, 32).endCell());
}

fun bump_counter(): int {
    var st: Storage = load_data();
    var current: int = st.counter;
    var next: int = current + 1;
    var updated: Storage = Storage { owner: st.owner, balance: st.balance, counter: next };
    save_data(updated);
    return next;
}

fun compute(): int {
    var seed: Storage = Storage { owner: myAddress(), balance: myBalance(), counter: 7 };
    save_data(seed);
    var bumped: int = bump_counter();
    return bumped;
}

fun main(): int {
    return compute();
}
