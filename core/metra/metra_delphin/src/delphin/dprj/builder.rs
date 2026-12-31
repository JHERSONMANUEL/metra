//! Low-level NRBF object-graph builder (`Builder`, `Counters`, value/type constructors).

use rustc_hash::FxHashMap;

use super::{ASM_ENTITIES, ASM_GANTT, ASM_PERSISTENCE, LIB_GANTT, LIB_PERSISTENCE};
use crate::costos::rounded;
use crate::delphin::nrbf::{ArrayData, ArrayItem, BinaryArrayType, BinaryType, ClassInfo, NrbfStream, Primitive, PrimitiveType, Record, Value};

// ---------------------------------------------------------------------------
// NRBF builder & entity emitters
// ---------------------------------------------------------------------------

#[derive(Default)]
pub(super) struct Counters {
    pub(super) cu: usize,
    pub(super) su: usize,
    pub(super) co: usize,
    pub(super) pg: usize,
}

pub(super) struct Builder {
    next_id: i32,
    records: Vec<Record>,
    metas: FxHashMap<String, i32>,
    strings: FxHashMap<String, i32>,
}

impl Builder {
    pub(super) fn new() -> Self {
        Self { next_id: 1, records: Vec::new(), metas: FxHashMap::default(), strings: FxHashMap::default() }
    }

    pub(super) fn alloc_id(&mut self) -> i32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub(super) fn add_library(&mut self, id: i32, name: &str) {
        if self.next_id <= id {
            self.next_id = id + 1;
        }
        self.records.push(Record::BinaryLibrary { library_id: id, library_name: name.to_owned() });
    }

    /// Emits an interned NRBF string: the first occurrence writes `BinaryObjectString`, and
    /// subsequent occurrences emit a 4-byte `MemberReference` (standard `.NET BinaryFormatter`
    /// behavior), cutting `.dprj` size and heap allocations dramatically.
    pub(super) fn s(&mut self, text: &str) -> Value {
        if let Some(&oid) = self.strings.get(text) {
            return Value::Reference(oid);
        }
        let oid = self.alloc_id();
        self.strings.insert(text.to_owned(), oid);
        Value::Record { libraries: Vec::new(), record: Box::new(Record::BinaryObjectString { object_id: oid, value: text.to_owned() }) }
    }

    pub(super) fn opt_s(&mut self, text: Option<&str>) -> Value {
        match text {
            Some(t) => self.s(t),
            None => Value::Null,
        }
    }

    pub(super) fn emit_class(&mut self, oid: i32, lib: Option<i32>, name: &str, members: &[&str], types: Vec<BinaryType>, values: Vec<Value>) {
        self.emit_class_lazy(oid, lib, name, members, || types, values);
    }

    /// Like `emit_class`, but only constructs `member_types` on the first instance of `name`
    /// (subsequent instances emit `ClassWithId` without allocating a `Vec<BinaryType>` or its
    /// heap class-name `String`s).
    pub(super) fn emit_class_lazy(&mut self, oid: i32, lib: Option<i32>, name: &str, members: &[&str], types: impl FnOnce() -> Vec<BinaryType>, values: Vec<Value>) {
        if let Some(&meta_id) = self.metas.get(name) {
            self.records.push(Record::ClassWithId { object_id: oid, metadata_id: meta_id, values });
        } else {
            self.metas.insert(name.to_owned(), oid);
            let class_info = ClassInfo { object_id: oid, name: name.to_owned(), member_names: members.iter().map(|s| (*s).to_owned()).collect() };
            let member_types = types();
            let rec = match lib {
                Some(library_id) => Record::ClassWithMembersAndTypes { class_info, member_types, library_id, values },
                None => Record::SystemClassWithMembersAndTypes { class_info, member_types, values },
            };
            self.records.push(rec);
        }
    }

    pub(super) fn add_generic_list(&mut self, elem_class: &str, elem_lib: i32, refs: &[i32]) -> i32 {
        let arr_oid = self.alloc_id();
        let items: Vec<ArrayItem> = refs.iter().map(|&r| ArrayItem::Value(Value::Reference(r))).collect();
        self.records.push(Record::BinaryArray {
            object_id: arr_oid,
            array_type: BinaryArrayType::Single,
            rank: 1,
            lengths: vec![refs.len() as i32],
            lower_bounds: Vec::new(),
            elem_type: BinaryType::Class { type_name: elem_class.to_owned(), library_id: elem_lib },
            data: ArrayData::Items(items),
        });
        let list_oid = self.alloc_id();
        let asm = match elem_lib {
            LIB_PERSISTENCE => ASM_PERSISTENCE,
            LIB_GANTT => ASM_GANTT,
            _ => ASM_ENTITIES,
        };
        let list_name = format!("System.Collections.Generic.List`1[[{elem_class}, {asm}]]");
        let len = refs.len() as i32;
        self.emit_class_lazy(
            list_oid,
            None,
            &list_name,
            &["_items", "_size", "_version"],
            || {
                vec![
                    BinaryType::Class { type_name: format!("{elem_class}[]"), library_id: elem_lib },
                    BinaryType::Primitive(PrimitiveType::Int32),
                    BinaryType::Primitive(PrimitiveType::Int32),
                ]
            },
            vec![Value::Reference(arr_oid), Value::Primitive(Primitive::Int32(len)), Value::Primitive(Primitive::Int32(len))],
        );
        list_oid
    }

    pub(super) fn add_empty_arraylist(&mut self) -> i32 {
        let arr_oid = self.alloc_id();
        self.records.push(Record::ArraySingleObject { object_id: arr_oid, length: 0, items: Vec::new() });
        let oid = self.alloc_id();
        self.emit_class_lazy(
            oid,
            None,
            "System.Collections.ArrayList",
            &["_items", "_size", "_version"],
            || vec![BinaryType::ObjectArray, BinaryType::Primitive(PrimitiveType::Int32), BinaryType::Primitive(PrimitiveType::Int32)],
            vec![Value::Reference(arr_oid), Value::Primitive(Primitive::Int32(0)), Value::Primitive(Primitive::Int32(0))],
        );
        oid
    }

    pub(super) fn add_persistent_list(&mut self, elem_class: &str, elem_lib: i32, refs: &[i32]) -> i32 {
        let drop_oid = self.add_empty_arraylist();
        let arr_oid = self.alloc_id();
        let items: Vec<ArrayItem> = refs.iter().map(|&r| ArrayItem::Value(Value::Reference(r))).collect();
        self.records.push(Record::BinaryArray {
            object_id: arr_oid,
            array_type: BinaryArrayType::Single,
            rank: 1,
            lengths: vec![refs.len() as i32],
            lower_bounds: Vec::new(),
            elem_type: BinaryType::Class { type_name: elem_class.to_owned(), library_id: elem_lib },
            data: ArrayData::Items(items),
        });
        let list_oid = self.alloc_id();
        let asm = match elem_lib {
            LIB_PERSISTENCE => ASM_PERSISTENCE,
            LIB_GANTT => ASM_GANTT,
            _ => ASM_ENTITIES,
        };
        let list_name = format!("Delphin.Persistence.PersistentList`1[[{elem_class}, {asm}]]");
        let len = refs.len() as i32;
        self.emit_class_lazy(
            list_oid,
            Some(LIB_PERSISTENCE),
            &list_name,
            &["fDropItems", "List`1+_items", "List`1+_size", "List`1+_version"],
            || {
                vec![
                    BinaryType::SystemClass("System.Collections.ArrayList".into()),
                    BinaryType::Class { type_name: format!("{elem_class}[]"), library_id: elem_lib },
                    BinaryType::Primitive(PrimitiveType::Int32),
                    BinaryType::Primitive(PrimitiveType::Int32),
                ]
            },
            vec![Value::Reference(drop_oid), Value::Reference(arr_oid), Value::Primitive(Primitive::Int32(len)), Value::Primitive(Primitive::Int32(len))],
        );
        list_oid
    }

    pub(super) fn finish(mut self, root_id: i32) -> NrbfStream {
        self.records.push(Record::MessageEnd);
        NrbfStream { root_id, header_id: -1, major_version: 1, minor_version: 0, records: self.records }
    }
}

pub(super) fn dec(v: f64) -> Value {
    if v == 0.0 {
        return Value::Primitive(Primitive::Decimal("0".to_owned()));
    }
    let r = rounded(v, 4);
    let s = if (r - r.trunc()).abs() < 1e-9 { format!("{}", r as i64) } else { format!("{r}") };
    Value::Primitive(Primitive::Decimal(s))
}

pub(super) fn dbl(v: f64) -> Value {
    Value::Primitive(Primitive::double(v))
}

pub(super) fn cls(name: &str, lib: i32) -> BinaryType {
    BinaryType::Class { type_name: name.to_owned(), library_id: lib }
}

pub(super) fn gen_list_bt(elem: &str, asm: &str) -> BinaryType {
    BinaryType::SystemClass(format!("System.Collections.Generic.List`1[[{elem}, {asm}]]"))
}

pub(super) fn plist_bt(elem: &str, asm: &str) -> BinaryType {
    BinaryType::Class { type_name: format!("Delphin.Persistence.PersistentList`1[[{elem}, {asm}]]"), library_id: LIB_PERSISTENCE }
}

