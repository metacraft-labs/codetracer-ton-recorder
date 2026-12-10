// Exercises cell, builder and slice operations: values are written with
// `storeUint` / `storeInt` / `storeBool`, the cell is saved as contract
// storage with `contract.setData`, loaded again with `contract.getData`,
// and read back field by field with `loadUint` / `loadInt` / `loadBool`.
// The stored values come from the arguments. `storeAndLoad` then writes
// one value as the whole storage and reads it back into `loaded`.
// Recorded with: --arg 42 --arg 99

fun encode(counter: int, delta: int): cell {
    var b = beginCell();
    b.storeUint(counter, 32);
    b.storeInt(delta, 16);
    b.storeBool(delta < 0);
    var bitCount = b.bitsCount();
    b.storeUint(bitCount, 8);
    return b.endCell();
}

fun decode(c: cell): int {
    var s = c.beginParse();
    var counter = s.loadUint(32);
    var delta = s.loadInt(16);
    var negative = s.loadBool();
    var bitCount = s.loadUint(8);
    var result = negative ? counter - delta : counter + delta;
    return result * 1000 + bitCount;
}

fun storeAndLoad(value: int): int {
    contract.setData(beginCell().storeUint(value, 32).endCell());
    var loaded = contract.getData().beginParse().loadUint(32);
    return loaded;
}

fun main(counter: int, delta: int): int {
    contract.setData(encode(counter, delta));
    var stored = contract.getData();
    var decoded = decode(stored);
    var first = storeAndLoad(counter);
    var second = storeAndLoad(delta);
    return decoded + first + second;
}
