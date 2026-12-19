// Exercises Tolk's Builder/Slice ref-bearing operations, extending the
// int-only cell-op coverage of `cell_ops_test.tolk` to the shapes that
// carry sub-cell refs, absent maybe-refs and typed addresses:
//
//   * `storeRef(<cell>)`        — append a sub-cell to a builder's refs.
//   * `storeMaybeRef(<cell?>)`  — append a sub-cell, or an absent ref
//                                 when the argument is `null`.
//   * `storeAddress(<address>)` — append an address.
//   * `loadRef().beginParse()`  — read the next sub-cell as a slice.
//   * `loadMaybeRef()`          — read the next maybe-ref as a `cell?`:
//                                 the cell, or `null` for an absent one,
//                                 with or without a declared type.
//   * `loadAddress()`           — read the address back.
//
// The recorder writes each Builder/Cell/Slice as a ValueRecord::Raw
// whose `r` string lists the items in store order (an address as
// `addr(<workchain>, <hash>)`) followed by the refs
// (`refs=[Cell([...]), null]`), so a cell shows what it carries rather
// than an int summary.

fun pack_inner(): cell {
    var ib: builder = beginCell();
    var ib1: builder = ib.storeInt(101, 32);
    var inner: cell = ib1.endCell();
    return inner;
}

fun pack_outer(): cell {
    var inner: cell = pack_inner();
    var maybe_inner: cell? = inner;
    var nothing: cell? = null;
    var me: address = myAddress();
    var ob: builder = beginCell();
    var ob1: builder = ob.storeInt(200, 32);
    var ob2: builder = ob1.storeRef(inner);
    var ob3: builder = ob2.storeMaybeRef(maybe_inner);
    var ob4: builder = ob3.storeMaybeRef(nothing);
    var ob5: builder = ob4.storeAddress(me);
    var outer: cell = ob5.endCell();
    return outer;
}

fun unpack(c: cell): int {
    var s: slice = c.beginParse();
    var marker: int = s.loadInt(32);
    var sub_s: slice = s.loadRef().beginParse();
    val present = s.loadMaybeRef();
    var absent: cell? = s.loadMaybeRef();
    var owner: address = s.loadAddress();
    var inner_val: int = sub_s.loadInt(32);
    var combined: int = marker + inner_val;
    return combined;
}

fun compute(): int {
    var packed: cell = pack_outer();
    var decoded: int = unpack(packed);
    return decoded;
}

fun main(): int {
    return compute();
}
