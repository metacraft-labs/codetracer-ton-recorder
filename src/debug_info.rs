//! The Tolk compiler's debug information.
//!
//! With debug marks enabled, the Tolk compiler places numbered marks in the
//! assembly it generates (`MARK_LOC`, `MARK_VAR`, `MARK_STACK`,
//! `MARK_ENTER_FUN`, `MARK_LEAVE_FUN`, ...) and reports, for each mark, what it
//! means (`debugMarksJson`). The assembler then records where each mark landed
//! in the code (`debugMarksBase64`): a dictionary keyed by the representation
//! hash of a continuation's own code — its bits and references, exactly the
//! range a TVM continuation executes — whose values map each mark id to the
//! bit offsets inside that continuation where it sits. A mark at offset `o`
//! is passed when the VM is about to execute the instruction at `o` (or, at
//! the continuation's end, its implicit return).
//!
//! The symbol table (`symbolTypesJson`) gives the source files, the types and
//! the functions those marks refer to.
//!
//! Nothing here reads the Tolk source text: the trace's locations, names and
//! types come from the compiler, and its values from the VM.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eyre::{eyre, Result};
use serde_json::Value as Json;
use tycho_types::cell::{Cell, HashBytes};
use tycho_types::dict::RawDict;

/// A source range: file, start line and column, end line and column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SrcRange {
    pub file_id: usize,
    pub line: i64,
    pub col: i64,
    pub end_line: i64,
    pub end_col: i64,
}

impl SrcRange {
    fn from_json(v: &Json) -> Option<Self> {
        let a = v.as_array()?;
        let n = |i: usize| a.get(i).and_then(Json::as_i64);
        Some(Self {
            file_id: n(0)? as usize,
            line: n(1)?,
            col: n(2)?,
            end_line: n(3)?,
            end_col: n(4)?,
        })
    }
}

/// One debug mark, as the compiler describes it.
#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    /// A source location: the statement or expression the code after this
    /// mark evaluates.
    Loc { range: SrcRange },
    /// The IR slots on the top of the stack, bottom first.
    Stack { slots: Vec<i64> },
    /// A variable (or parameter) and the IR slots holding it.
    Var {
        name: String,
        is_parameter: bool,
        ty_idx: usize,
        slots: Vec<i64>,
    },
    /// Entry into a function (inlined or called).
    EnterFun {
        f_idx: usize,
        name: String,
        is_inlined: bool,
        is_builtin: bool,
        range: Option<SrcRange>,
    },
    /// A return from a function, with the IR slots of its return value.
    LeaveFun {
        f_idx: usize,
        name: String,
        ret_slots: Vec<i64>,
        range: Option<SrcRange>,
    },
    /// Any other mark kind (scopes, smart casts, ...); positions only.
    Other { kind: String },
}

fn slots(v: &Json) -> Vec<i64> {
    v.as_array()
        .map(|a| a.iter().filter_map(Json::as_i64).collect())
        .unwrap_or_default()
}

impl Mark {
    fn from_json(v: &Json) -> Self {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let u = |k: &str| v[k].as_u64().unwrap_or(0) as usize;
        match v["kind"].as_str().unwrap_or("") {
            "loc" => match SrcRange::from_json(&v["range"]) {
                Some(range) => Mark::Loc { range },
                None => Mark::Other { kind: "loc".into() },
            },
            "stack" => Mark::Stack {
                slots: slots(&v["stack"]),
            },
            "var" => Mark::Var {
                name: s("var_name"),
                is_parameter: v["is_parameter"].as_bool().unwrap_or(false),
                ty_idx: u("ty_idx"),
                slots: slots(&v["ir_slots"]),
            },
            "enter_fun" => Mark::EnterFun {
                f_idx: u("f_idx"),
                name: s("f_name"),
                is_inlined: v["is_inlined"].as_bool().unwrap_or(false),
                is_builtin: v["is_builtin"].as_bool().unwrap_or(false),
                range: SrcRange::from_json(&v["range"]),
            },
            "leave_fun" => Mark::LeaveFun {
                f_idx: u("f_idx"),
                name: s("f_name"),
                ret_slots: slots(&v["ir_return"]),
                range: SrcRange::from_json(&v["range"]),
            },
            other => Mark::Other { kind: other.into() },
        }
    }
}

/// Where the marks sit in the code: continuation code hash → offset → marks.
#[derive(Debug, Clone, Default)]
pub struct MarkPositions {
    by_cont: HashMap<HashBytes, HashMap<u16, Vec<u32>>>,
}

impl MarkPositions {
    /// Decode the assembler's mark-position dictionary.
    ///
    /// Layout (Fift `Asm.fif`, `@handledebugmarks`): a dictionary with
    /// 256-bit keys (the continuation code's representation hash) whose
    /// values are one flag bit followed by `Maybe ^(HashmapE 32 ^(Hashmap 10
    /// ()))` — mark id → the set of 10-bit offsets where it sits.
    pub fn decode(root: &Cell) -> Result<Self> {
        let mut by_cont: HashMap<HashBytes, HashMap<u16, Vec<u32>>> = HashMap::new();
        let outer: RawDict<256> = RawDict::from(Some(root.clone()));
        for entry in outer.iter() {
            let (key, mut value) = entry.map_err(|e| eyre!("debug marks dictionary: {e}"))?;
            let hash = key
                .as_data_slice()
                .load_u256()
                .map_err(|e| eyre!("debug marks key: {e}"))?;
            let _not_top_level = value.load_bit()?;
            let inner_root = if value.load_bit()? {
                Some(value.load_reference_cloned()?)
            } else {
                None
            };
            let offsets = by_cont.entry(hash).or_default();
            let inner: RawDict<32> = RawDict::from(inner_root);
            for mark in inner.iter() {
                let (mkey, mut mval) = mark.map_err(|e| eyre!("debug marks entry: {e}"))?;
                let mark_id = mkey.as_data_slice().load_u32()?;
                let offs_root = mval.load_reference_cloned()?;
                let offs: RawDict<10> = RawDict::from(Some(offs_root));
                for off in offs.iter() {
                    let (okey, _) = off.map_err(|e| eyre!("debug marks offset: {e}"))?;
                    let o = okey.as_data_slice().load_uint(10)? as u16;
                    offsets.entry(o).or_default().push(mark_id);
                }
            }
        }
        // The assembler also re-adds a nested continuation's marks to the
        // continuation that pushes it, at offsets shifted by where the
        // nested code starts. Those copies can land on a real instruction
        // of the outer code (the one after the nested block), so a mark is
        // kept only in the innermost continuation that lists it: the one
        // with the fewest marks, since an outer list includes every nested
        // one.
        let sizes: HashMap<HashBytes, usize> = by_cont
            .iter()
            .map(|(k, offs)| (*k, offs.values().map(Vec::len).sum()))
            .collect();
        let mut home: HashMap<u32, HashBytes> = HashMap::new();
        for (k, offs) in &by_cont {
            for &id in offs.values().flatten() {
                let keep = match home.get(&id) {
                    Some(cur) => (sizes[k], *k) < (sizes[cur], *cur),
                    None => true,
                };
                if keep {
                    home.insert(id, *k);
                }
            }
        }
        for (k, offsets) in by_cont.iter_mut() {
            for ids in offsets.values_mut() {
                ids.retain(|id| home.get(id) == Some(k));
                ids.sort_unstable();
            }
            offsets.retain(|_, ids| !ids.is_empty());
        }
        Ok(Self { by_cont })
    }

    /// Whether `hash` names a continuation that carries marks.
    pub fn knows(&self, hash: &HashBytes) -> bool {
        self.by_cont.contains_key(hash)
    }

    /// The marks at `offset` inside the continuation whose code hashes to `hash`.
    pub fn at(&self, hash: &HashBytes, offset: u16) -> &[u32] {
        self.by_cont
            .get(hash)
            .and_then(|m| m.get(&offset))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Whether mark `id` sits anywhere in the code.
    pub fn places(&self, id: u32) -> bool {
        self.by_cont
            .values()
            .any(|offs| offs.values().any(|ids| ids.contains(&id)))
    }

    /// Number of continuations that carry marks.
    pub fn continuation_count(&self) -> usize {
        self.by_cont.len()
    }
}

/// A function in the compiler's symbol table.
#[derive(Debug, Clone)]
pub struct FunctionInfo {
    pub name: String,
    /// The declared return type.
    pub return_ty: Option<usize>,
    pub ident: Option<SrcRange>,
    pub end: Option<SrcRange>,
    /// The declared parameters' names, in order.
    pub params: Vec<String>,
}

/// A struct declaration: its name and its fields' names and types.
#[derive(Debug, Clone)]
pub struct StructInfo {
    pub name: String,
    pub fields: Vec<(String, usize)>,
    /// The serialization prefix (`struct (0x...) Name`): value and bit length.
    pub prefix: Option<(u64, u16)>,
    /// Type parameters of a generic struct (`Pair<A, B>`), in order.
    pub type_params: Vec<String>,
}

/// Everything the compiler told us about the program it compiled.
#[derive(Debug, Clone)]
pub struct DebugInfo {
    /// Marks by id.
    pub marks: Vec<Mark>,
    /// Where the marks sit in the code.
    pub positions: MarkPositions,
    /// Source files by file id; `None` for files that are not on disk (the
    /// compiler's own standard library).
    pub files: Vec<(String, Option<PathBuf>)>,
    /// The program's types by type index, as the compiler wrote them.
    pub types: Vec<Json>,
    /// Struct declarations by name.
    pub structs: HashMap<String, StructInfo>,
    /// Type aliases by name: the aliased type's index.
    pub aliases: HashMap<String, usize>,
    /// For each instantiated generic struct type (`Pair<int, bool>`), by its
    /// type index: its fields' concrete types, as the compiler reports them.
    pub instantiations: HashMap<usize, Vec<usize>>,
    /// Functions by function index.
    pub functions: HashMap<usize, FunctionInfo>,
}

impl DebugInfo {
    pub fn from_json(
        entry_dir: &Path,
        marks_json: &Json,
        types_json: &Json,
        positions: MarkPositions,
    ) -> Result<Self> {
        let marks_arr = marks_json
            .as_array()
            .ok_or_else(|| eyre!("the compiler emitted no debug marks"))?;
        let mut marks = vec![
            Mark::Other {
                kind: "absent".into()
            };
            marks_arr.len()
        ];
        for m in marks_arr {
            let id = m["mark_id"].as_u64().unwrap_or(0) as usize;
            if id >= marks.len() {
                marks.resize(
                    id + 1,
                    Mark::Other {
                        kind: "absent".into(),
                    },
                );
            }
            marks[id] = Mark::from_json(m);
        }

        // The assembler keys the marks by the code's hash, so two functions
        // that compile to identical code share one entry, and it keeps only
        // one function's marks. The other function's entry then sits
        // nowhere, and its calls would be shown as calls to the one kept,
        // on its lines. Such a program is refused rather than mislabelled.
        let unplaced: Vec<&str> = marks
            .iter()
            .enumerate()
            .filter_map(|(id, m)| match m {
                Mark::EnterFun {
                    name,
                    is_inlined: false,
                    is_builtin: false,
                    ..
                } if !positions.places(id as u32) => Some(name.as_str()),
                _ => None,
            })
            .collect();
        if !unplaced.is_empty() {
            return Err(eyre!(
                "the compiler's debug marks place no code for {}: the assembler keys \
                 marks by the code's hash, so a function whose code is identical to \
                 another's shares its marks, and a trace could not tell which of \
                 them ran",
                unplaced
                    .iter()
                    .map(|n| format!("`{n}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }

        let mut files = Vec::new();
        for f in types_json["files"].as_array().into_iter().flatten() {
            let id = f["file_id"].as_u64().unwrap_or(0) as usize;
            let name = f["file_name"].as_str().unwrap_or("").to_string();
            let on_disk = if name.starts_with('@') {
                None
            } else {
                let p = entry_dir.join(&name);
                p.canonicalize().ok().or(Some(p))
            };
            if id >= files.len() {
                files.resize(id + 1, (String::new(), None));
            }
            files[id] = (name, on_disk);
        }

        let types = types_json["unique_types"]
            .as_array()
            .cloned()
            .unwrap_or_default();

        let mut structs = HashMap::new();
        let mut aliases = HashMap::new();
        let decls = types_json["declarations"].as_array().into_iter().flatten();
        let mut instantiations = HashMap::new();
        for inst in types_json["struct_instantiations"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let (Some(idx), Some(fields)) = (
                inst["ty_idx"].as_u64(),
                inst["monomorphic_fields_ty_idx"].as_array(),
            ) {
                let fields = fields
                    .iter()
                    .filter_map(|f| f.as_u64().map(|f| f as usize))
                    .collect();
                instantiations.insert(idx as usize, fields);
            }
        }
        let alias_insts = types_json["alias_instantiations"]
            .as_array()
            .into_iter()
            .flatten();
        for d in decls.chain(alias_insts) {
            let name = d["name"].as_str().unwrap_or("").to_string();
            match d["kind"].as_str() {
                Some("struct") | None if d["fields"].is_array() => {
                    let fields = d["fields"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|f| {
                            (
                                f["name"].as_str().unwrap_or("").to_string(),
                                f["ty_idx"].as_u64().unwrap_or(0) as usize,
                            )
                        })
                        .collect();
                    let prefix = d["prefix"]["prefix_num"]
                        .as_u64()
                        .zip(d["prefix"]["prefix_len"].as_u64())
                        .map(|(n, l)| (n, l as u16));
                    let type_params = d["type_params"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p.as_str().map(str::to_string))
                        .collect();
                    structs.insert(
                        name.clone(),
                        StructInfo {
                            name,
                            fields,
                            prefix,
                            type_params,
                        },
                    );
                }
                _ => {
                    if let Some(t) = d["target_ty_idx"].as_u64().or(d["ty_idx"].as_u64()) {
                        aliases.insert(name, t as usize);
                    }
                }
            }
        }

        let mut functions = HashMap::new();
        for f in types_json["functions"].as_array().into_iter().flatten() {
            let idx = f["f_idx"].as_u64().unwrap_or(0) as usize;
            functions.insert(
                idx,
                FunctionInfo {
                    name: f["name"].as_str().unwrap_or("").to_string(),
                    return_ty: f["return_ty_idx"].as_u64().map(|i| i as usize),
                    ident: SrcRange::from_json(&f["ident_loc"]),
                    end: SrcRange::from_json(&f["end_loc"]),
                    params: f["params"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p["name"].as_str().map(str::to_string))
                        .collect(),
                },
            );
        }

        Ok(Self {
            marks,
            positions,
            files,
            types,
            structs,
            aliases,
            instantiations,
            functions,
        })
    }

    /// The on-disk path of a file id, if the file is the program's own.
    pub fn path_of(&self, file_id: usize) -> Option<&Path> {
        self.files.get(file_id).and_then(|(_, p)| p.as_deref())
    }

    /// The type at `idx`, as the compiler wrote it.
    /// The struct a `StructRef` type `idx` names, and its fields' types with
    /// the type's arguments put in for the struct's type parameters (a
    /// field of type `A` in `Pair<int, coins>` is an `int`). A field whose
    /// type only contains a parameter (`A?`) keeps the parameter.
    pub fn struct_fields(&self, idx: usize) -> Option<(&StructInfo, Vec<(String, usize)>)> {
        let t = self.ty(idx)?;
        let info = self.structs.get(t["struct_name"].as_str()?)?;
        // The compiler states an instantiation's field types; use them.
        if let Some(concrete) = self.instantiations.get(&idx) {
            if concrete.len() == info.fields.len() {
                let fields = info
                    .fields
                    .iter()
                    .zip(concrete)
                    .map(|((name, _), ty)| (name.clone(), *ty))
                    .collect();
                return Some((info, fields));
            }
        }
        let args: Vec<usize> = t["type_args_ty_idx"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a.as_u64().map(|a| a as usize))
            .collect();
        let fields = info
            .fields
            .iter()
            .map(|(name, f)| {
                let substituted = self
                    .ty(*f)
                    .filter(|ft| ft["kind"] == "genericT")
                    .and_then(|ft| ft["name_t"].as_str())
                    .and_then(|p| info.type_params.iter().position(|q| q == p))
                    .and_then(|i| args.get(i).copied());
                (name.clone(), substituted.unwrap_or(*f))
            })
            .collect();
        Some((info, fields))
    }

    pub fn ty(&self, idx: usize) -> Option<&Json> {
        self.types.get(idx)
    }

    /// The source spelling of the type at `idx` (`int`, `Point`, `Cell<Point>`, ...).
    pub fn type_name(&self, idx: usize) -> String {
        let Some(t) = self.ty(idx) else {
            return format!("<type {idx}>");
        };
        let inner = |k: &str| t[k].as_u64().map(|i| self.type_name(i as usize));
        match t["kind"].as_str().unwrap_or("?") {
            "intN" => format!("int{}", t["n"]),
            "uintN" => format!("uint{}", t["n"]),
            "varintN" => format!("varint{}", t["n"]),
            "varuintN" => format!("varuint{}", t["n"]),
            "bitsN" => format!("bits{}", t["n"]),
            "StructRef" => {
                let name = t["struct_name"].as_str().unwrap_or("?").to_string();
                let args: Vec<String> = t["type_args_ty_idx"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Json::as_u64)
                    .map(|i| self.type_name(i as usize))
                    .collect();
                if args.is_empty() {
                    name
                } else {
                    format!("{name}<{}>", args.join(", "))
                }
            }
            "genericT" => t["name_t"].as_str().unwrap_or("?").to_string(),
            "AliasRef" => t["alias_name"].as_str().unwrap_or("?").to_string(),
            "cellOf" => format!("Cell<{}>", inner("inner_ty_idx").unwrap_or_default()),
            "nullable" => format!("{}?", inner("inner_ty_idx").unwrap_or_default()),
            "tensor" | "shapedTuple" => {
                let items: Vec<String> = t["items_ty_idx"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Json::as_u64)
                    .map(|i| self.type_name(i as usize))
                    .collect();
                if t["kind"] == "tensor" {
                    format!("({})", items.join(", "))
                } else {
                    format!("[{}]", items.join(", "))
                }
            }
            "union" => {
                let items: Vec<String> = t["variants"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v["variant_ty_idx"].as_u64().or(v.as_u64()))
                    .map(|i| self.type_name(i as usize))
                    .collect();
                items.join(" | ")
            }
            other => other.to_string(),
        }
    }

    /// The innermost function of the program whose body contains `range`.
    pub fn function_containing(&self, range: &SrcRange) -> Option<usize> {
        self.functions
            .iter()
            .filter(|(_, f)| {
                let (Some(start), Some(end)) = (f.ident, f.end) else {
                    return false;
                };
                start.file_id == range.file_id
                    && (start.line, start.col) <= (range.line, range.col)
                    && (range.line, range.col) <= (end.end_line, end.end_col)
            })
            .min_by_key(|(_, f)| {
                let (s, e) = (f.ident.unwrap(), f.end.unwrap());
                (e.end_line - s.line, e.end_col - s.col)
            })
            .map(|(idx, _)| *idx)
    }
}
