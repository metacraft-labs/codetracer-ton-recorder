//! Decoding TVM stack values to Tolk source types.
//!
//! On TVM almost everything is an integer, a cell, a slice or a builder; the
//! source type is not in the value. The compiler's debug marks say which
//! stack slots hold a variable and what its declared type is, and this module
//! turns the slots' values into that type — or, when it cannot, shows them as
//! they are on the stack. A value decoded to the wrong type is a wrong value
//! shown with confidence, so every decoder here checks what it reads and
//! falls back to the raw form instead of guessing.
//!
//! What is decoded:
//!
//! | Tolk type | From the stack | Shown as |
//! | --- | --- | --- |
//! | `int`, `intN`, `uintN`, `coins`, `varintN`, `varuintN` | an integer | the integer |
//! | `bool` | `-1` or `0` | the boolean (any other integer: raw) |
//! | `address` | a slice holding a standard internal address | `wc:hex` |
//! | struct | one slot per field | the struct, field by field |
//! | tensor `(A, B)` | one slot per item | a tuple |
//! | TVM tuple `[A, B]` (one-slot items) | a tuple | a tuple |
//! | `T?` (one-slot `T`) | null or a `T` | null or the `T` |
//! | `T?` (wider `T`) | `T`'s slots and a tag (0: null) | null or the `T` |
//! | union `A \| B` | nulls, the variant's slots, its tag | the variant, by name |
//! | `string` | a cell or slice of whole bytes (a snake chain) | the UTF-8 text |
//! | `Cell<T>` | a cell | the `T` loaded from it, if it holds exactly a `T` |
//!
//! An alias is decoded as its target and shown under the alias's name.
//!
//! Limits, each shown raw rather than guessed:
//!
//! * a plain `cell`, `slice` or `builder` — nothing says what it holds;
//! * a `Cell<T>` whose bits do not load as exactly one `T` (too short, bits
//!   left over, a prefix that does not match, or a field type inside `T`
//!   that is not in the table);
//! * a union or wide nullable whose tag names no variant, or whose padding
//!   slots are not null;
//! * a `string` that is not whole bytes of valid UTF-8;
//! * TVM tuples with wider items, continuations and any type kind not in
//!   the table;
//! * a value whose stack item does not have the type's stack shape (an
//!   integer where a cell is expected, ...).

use num_bigint::BigInt;
use serde_json::Value as Json;
use tycho_types::boc::Boc;
use tycho_types::cell::{CellSlice, Load};
use tycho_types::models::StdAddr;
use tycho_vm::RcStackValue;

use crate::debug_info::DebugInfo;

/// A value as the trace shows it.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    Int {
        value: BigInt,
        ty: String,
    },
    Bool {
        value: bool,
        ty: String,
    },
    Null {
        ty: String,
    },
    Address {
        text: String,
        ty: String,
    },
    Struct {
        ty: String,
        fields: Vec<(String, Shown)>,
    },
    Tensor {
        ty: String,
        items: Vec<Shown>,
    },
    Text {
        text: String,
        ty: String,
    },
    /// One variant of a union.
    Variant {
        ty: String,
        variant: String,
        value: Box<Shown>,
    },
    /// The value as it is on the stack, because its source type cannot be
    /// determined or it does not decode as that type.
    Untyped {
        ty: String,
        raw: String,
    },
}

/// The raw rendering of a cell's or slice's contents: `x{<hex>} refs=<n>`,
/// with Fift's `_` completion tag when the bit count is not a multiple of 4.
pub fn raw_bits(slice: &CellSlice<'_>) -> String {
    let bits = slice.size_bits();
    let mut nibbles = String::new();
    let mut i = 0u16;
    while i + 4 <= bits {
        let n = slice.get_small_uint(i, 4).unwrap_or(0);
        nibbles.push(char::from_digit(n as u32, 16).unwrap().to_ascii_uppercase());
        i += 4;
    }
    let rest = bits - i;
    if rest > 0 {
        let v = slice.get_small_uint(i, rest).unwrap_or(0);
        // Completion tag: append a 1 bit, pad with zeros to the nibble.
        let tagged = ((v << 1) | 1) << (3 - rest);
        nibbles.push(
            char::from_digit(tagged as u32, 16)
                .unwrap()
                .to_ascii_uppercase(),
        );
        nibbles.push('_');
    }
    format!("x{{{nibbles}}} refs={}", slice.size_refs())
}

/// The raw rendering of any stack value.
pub fn raw_stack_value(v: &RcStackValue) -> String {
    if v.is_null() {
        return "null".into();
    }
    if let Some(i) = v.as_int() {
        return i.to_string();
    }
    if let Some(c) = v.as_cell() {
        return match c.as_slice() {
            Ok(s) => raw_bits(&s),
            Err(_) => format!("exotic cell {}", Boc::encode_hex(c)),
        };
    }
    if let Some(s) = v.as_cell_slice() {
        return raw_bits(&s.apply());
    }
    if let Some(b) = v.as_cell_builder() {
        return raw_bits(&b.as_data_slice());
    }
    format!("{}", v.display_list())
}

fn untyped(ty: String, items: &[RcStackValue]) -> Shown {
    let raw = items
        .iter()
        .map(raw_stack_value)
        .collect::<Vec<_>>()
        .join(", ");
    Shown::Untyped { ty, raw }
}

/// How many stack slots a value of type `idx` takes, if known.
pub fn width(debug: &DebugInfo, idx: usize) -> Option<usize> {
    let t = debug.ty(idx)?;
    if let Some(w) = t["stack_width"].as_u64() {
        return Some(w as usize);
    }
    Some(match t["kind"].as_str()? {
        "void" => 0,
        "StructRef" => {
            let (_, fields) = debug.struct_fields(idx)?;
            let mut n = 0;
            for (_, f) in &fields {
                n += width(debug, *f)?;
            }
            n
        }
        // An unresolved type parameter: its width is not known.
        "genericT" => return None,
        "AliasRef" => width(debug, *debug.aliases.get(t["alias_name"].as_str()?)?)?,
        "tensor" => {
            let mut n = 0;
            for i in t["items_ty_idx"].as_array()? {
                n += width(debug, i.as_u64()? as usize)?;
            }
            n
        }
        "nullable" => {
            let inner = width(debug, t["inner_ty_idx"].as_u64()? as usize)?;
            if inner == 1 {
                1
            } else {
                return None;
            }
        }
        _ => 1,
    })
}

/// Decode the stack items of one variable of type `idx`.
pub fn decode(debug: &DebugInfo, idx: usize, items: &[RcStackValue]) -> Shown {
    let ty = debug.type_name(idx);
    let Some(t) = debug.ty(idx) else {
        return untyped(ty, items);
    };
    if width(debug, idx) != Some(items.len()) {
        return untyped(ty, items);
    }
    let kind = t["kind"].as_str().unwrap_or("");
    match kind {
        "int" | "intN" | "uintN" | "coins" | "varintN" | "varuintN" => match items[0].as_int() {
            Some(i) => Shown::Int {
                value: i.clone(),
                ty,
            },
            None => untyped(ty, items),
        },
        "bool" => match items[0].as_int().map(|i| i.to_string()) {
            Some(s) if s == "-1" => Shown::Bool { value: true, ty },
            Some(s) if s == "0" => Shown::Bool { value: false, ty },
            _ => untyped(ty, items),
        },
        "address" => match items[0].as_cell_slice() {
            Some(s) => {
                let mut sl = s.apply();
                match StdAddr::load_from(&mut sl) {
                    Ok(a) if sl.is_data_empty() && sl.is_refs_empty() => Shown::Address {
                        text: a.to_string(),
                        ty,
                    },
                    _ => untyped(ty, items),
                }
            }
            None => untyped(ty, items),
        },
        "StructRef" => {
            let Some((_, struct_fields)) = debug.struct_fields(idx) else {
                return untyped(ty, items);
            };
            let mut fields = Vec::new();
            let mut at = 0;
            for (name, f) in &struct_fields {
                let w = width(debug, *f).unwrap_or(0);
                fields.push((name.clone(), decode(debug, *f, &items[at..at + w])));
                at += w;
            }
            Shown::Struct { ty, fields }
        }
        "AliasRef" => match t["alias_name"].as_str().and_then(|n| debug.aliases.get(n)) {
            Some(&target) => renamed(decode(debug, target, items), ty),
            None => untyped(ty, items),
        },
        "shapedTuple" => {
            let Some(tuple) = items[0].as_tuple() else {
                return untyped(ty, items);
            };
            let kinds: Vec<usize> = t["items_ty_idx"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|i| i.as_u64().map(|i| i as usize))
                .collect();
            if kinds.len() != tuple.len() || kinds.iter().any(|&k| width(debug, k) != Some(1)) {
                return untyped(ty, items);
            }
            let out = kinds
                .iter()
                .zip(tuple.iter())
                .map(|(&k, v)| decode(debug, k, std::slice::from_ref(v)))
                .collect();
            Shown::Tensor { ty, items: out }
        }
        "string" => match string_bytes(&items[0]).and_then(|b| String::from_utf8(b).ok()) {
            Some(text) => Shown::Text { text, ty },
            None => untyped(ty, items),
        },
        "union" => {
            let variants: Vec<(usize, u64)> = t["variants"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| {
                    Some((
                        v["variant_ty_idx"].as_u64()? as usize,
                        v["stack_type_id"].as_u64()?,
                    ))
                })
                .collect();
            tagged(debug, ty, items, &variants)
        }
        "nullable" if items.len() > 1 => {
            let (Some(inner), Some(tag)) =
                (t["inner_ty_idx"].as_u64(), t["stack_type_id"].as_u64())
            else {
                return untyped(ty, items);
            };
            match tagged(debug, ty.clone(), items, &[(inner as usize, tag)]) {
                Shown::Variant { value, .. } => *value,
                other => other,
            }
        }
        "tensor" => {
            let mut out = Vec::new();
            let mut at = 0;
            for i in t["items_ty_idx"].as_array().into_iter().flatten() {
                let i = i.as_u64().unwrap_or(0) as usize;
                let w = width(debug, i).unwrap_or(0);
                out.push(decode(debug, i, &items[at..at + w]));
                at += w;
            }
            Shown::Tensor { ty, items: out }
        }
        "nullable" => {
            if items[0].is_null() {
                Shown::Null { ty }
            } else {
                decode(
                    debug,
                    t["inner_ty_idx"].as_u64().unwrap_or(0) as usize,
                    items,
                )
            }
        }
        "cellOf" => {
            let inner = t["inner_ty_idx"].as_u64().unwrap_or(0) as usize;
            let Some(cell) = items[0].as_cell() else {
                return untyped(ty, items);
            };
            let Ok(mut slice) = cell.as_slice() else {
                return untyped(ty, items);
            };
            // Shown as the `T` it holds, labelled with the variable's own
            // type (`Cell<T>`).
            match load(debug, inner, &mut slice) {
                Some(v) if slice.is_data_empty() && slice.is_refs_empty() => renamed(v, ty),
                _ => untyped(ty, items),
            }
        }
        _ => untyped(ty, items),
    }
}

/// `shown` under the name `ty` (an alias's name for its target's value).
fn renamed(shown: Shown, ty: String) -> Shown {
    match shown {
        Shown::Int { value, .. } => Shown::Int { value, ty },
        Shown::Bool { value, .. } => Shown::Bool { value, ty },
        Shown::Null { .. } => Shown::Null { ty },
        Shown::Address { text, .. } => Shown::Address { text, ty },
        Shown::Struct { fields, .. } => Shown::Struct { ty, fields },
        Shown::Tensor { items, .. } => Shown::Tensor { ty, items },
        Shown::Text { text, .. } => Shown::Text { text, ty },
        Shown::Variant { variant, value, .. } => Shown::Variant { ty, variant, value },
        Shown::Untyped { raw, .. } => Shown::Untyped { ty, raw },
    }
}

/// A tagged value — `[null, ..., the variant's slots, tag]`, the variant's
/// slots right-aligned — among `variants` (type, tag). Tag 0 is null.
fn tagged(
    debug: &DebugInfo,
    ty: String,
    items: &[RcStackValue],
    variants: &[(usize, u64)],
) -> Shown {
    let Some((tag_item, payload)) = items.split_last() else {
        return untyped(ty, items);
    };
    let Some(tag) = tag_item
        .as_int()
        .and_then(|i| u64::try_from(i.clone()).ok())
    else {
        return untyped(ty, items);
    };
    if tag == 0 {
        return if payload.iter().all(|v| v.is_null()) {
            Shown::Null { ty }
        } else {
            untyped(ty, items)
        };
    }
    let Some(&(variant, _)) = variants.iter().find(|(_, t)| *t == tag) else {
        return untyped(ty, items);
    };
    let Some(w) = width(debug, variant).filter(|&w| w <= payload.len()) else {
        return untyped(ty, items);
    };
    let (pad, slots) = payload.split_at(payload.len() - w);
    if !pad.iter().all(|v| v.is_null()) {
        return untyped(ty, items);
    }
    Shown::Variant {
        ty,
        variant: debug.type_name(variant),
        value: Box::new(decode(debug, variant, slots)),
    }
}

/// The bytes of a cell or slice in snake format: whole bytes in each cell,
/// the rest in its only reference.
fn string_bytes(v: &RcStackValue) -> Option<Vec<u8>> {
    let mut slice = match (v.as_cell(), v.as_cell_slice()) {
        (Some(c), _) => c.as_slice().ok()?,
        (None, Some(s)) => s.apply(),
        _ => return None,
    };
    let mut out = Vec::new();
    loop {
        let bits = slice.size_bits();
        if bits % 8 != 0 || slice.size_refs() > 1 {
            return None;
        }
        for _ in 0..bits / 8 {
            out.push(slice.load_u8().ok()?);
        }
        if slice.size_refs() == 0 {
            return Some(out);
        }
        slice = slice.load_reference_as_slice().ok()?;
    }
}

fn n_bits(t: &Json) -> Option<u16> {
    t["n"].as_u64().and_then(|n| u16::try_from(n).ok())
}

/// Load a value of type `idx` from a cell slice, following Tolk's
/// serialization of that type. `None` when the type is not supported here or
/// the slice does not hold one.
fn load(debug: &DebugInfo, idx: usize, s: &mut CellSlice<'_>) -> Option<Shown> {
    let ty = debug.type_name(idx);
    let t = debug.ty(idx)?;
    Some(match t["kind"].as_str()? {
        "intN" => Shown::Int {
            value: s.load_bigint(n_bits(t)?, true).ok()?,
            ty,
        },
        "uintN" => Shown::Int {
            value: s.load_bigint(n_bits(t)?, false).ok()?,
            ty,
        },
        "bool" => Shown::Bool {
            value: s.load_bit().ok()?,
            ty,
        },
        "coins" => {
            let len = s.load_small_uint(4).ok()? as u16;
            Shown::Int {
                value: if len == 0 {
                    BigInt::from(0)
                } else {
                    s.load_bigint(len * 8, false).ok()?
                },
                ty,
            }
        }
        "address" => Shown::Address {
            text: StdAddr::load_from(s).ok()?.to_string(),
            ty,
        },
        "cellOf" => {
            let inner = t["inner_ty_idx"].as_u64()? as usize;
            let cell = s.load_reference_cloned().ok()?;
            let mut sub = cell.as_slice().ok()?;
            let v = load(debug, inner, &mut sub)?;
            if !(sub.is_data_empty() && sub.is_refs_empty()) {
                return None;
            }
            v
        }
        "StructRef" => {
            let (s_info, struct_fields) = debug.struct_fields(idx)?;
            if let Some((num, len)) = s_info.prefix {
                if len > 64 || s.load_uint(len).ok()? != num {
                    return None;
                }
            }
            let mut fields = Vec::new();
            for (fname, f) in &struct_fields {
                fields.push((fname.clone(), load(debug, *f, s)?));
            }
            Shown::Struct { ty, fields }
        }
        "AliasRef" => load(debug, *debug.aliases.get(t["alias_name"].as_str()?)?, s)?,
        _ => return None,
    })
}
