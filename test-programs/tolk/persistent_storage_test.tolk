// Exercises the persistent-storage idiom: a `Storage` struct is
// serialized with `toCell()` and written with `contract.setData()`, read
// back with `Storage.fromCell(contract.getData())`, modified and written
// again. Storage starts empty; the initial values come from the arguments.
// Recorded with: --arg 7 --arg 42

struct Storage {
    counter: uint32;
    owner: uint64;
}

fun Storage.load(): Storage {
    return Storage.fromCell(contract.getData());
}

fun Storage.save(self): void {
    contract.setData(self.toCell());
}

fun bumpCounter(by: int): int {
    var st = Storage.load();
    st.counter += by;
    st.save();
    return st.counter;
}

fun main(counter: int, owner: int): int {
    var init: Storage = { counter: counter, owner: owner };
    init.save();
    var bumped = bumpCounter(counter);
    var after = Storage.load();
    return after.counter * 1000 + after.owner + bumped;
}
