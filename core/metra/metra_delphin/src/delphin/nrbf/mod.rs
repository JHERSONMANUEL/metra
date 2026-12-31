//! Pure-Rust reader and writer for MS-NRBF (.NET Remoting Binary Format, used by Delphin `.dprj`
//! files). Only parses data into an in-memory object graph: never instantiates or executes .NET
//! types, validates all lengths/bounds/depths, and never panics on corrupt input.
//!
//! Reference: `[MS-NRBF] .NET Remoting: Binary Format Data Structure`.

use std::fmt;
use rustc_hash::FxHashMap;

/// Maximum nesting depth for inline records (guards against stack overflow on hostile input).
const MAX_DEPTH: usize = 128;
/// Maximum byte length of any single length-prefixed string.
const MAX_STRING_BYTES: usize = 64 << 20;
/// Maximum total elements in any single array.
const MAX_ARRAY_LEN: usize = 10_000_000;

/// Errors returned while parsing or validating an MS-NRBF stream.
mod reader;
mod writer;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NrbfError {
    UnexpectedEof { at: usize },
    InvalidRecordType { tag: u8, at: usize },
    InvalidPrimitiveType { tag: u8, at: usize },
    InvalidBinaryType { tag: u8, at: usize },
    InvalidArrayType { tag: u8, at: usize },
    InvalidVarInt { at: usize },
    InvalidUtf8 { at: usize },
    LimitExceeded { what: &'static str, at: usize },
    UnknownMetadata { metadata_id: i32, at: usize },
    InvalidReference { id_ref: i32 },
    UnsupportedRecord { tag: u8, at: usize },
    MissingHeader,
    DepthExceeded { at: usize },
    InvalidLength { len: i32, at: usize },
}

impl fmt::Display for NrbfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof { at } => write!(f, "fin inesperado del flujo NRBF en byte {at}"),
            Self::InvalidRecordType { tag, at } => write!(f, "tipo de registro NRBF desconocido ({tag}) en byte {at}"),
            Self::InvalidPrimitiveType { tag, at } => write!(f, "tipo primitivo NRBF desconocido ({tag}) en byte {at}"),
            Self::InvalidBinaryType { tag, at } => write!(f, "tipo binario NRBF desconocido ({tag}) en byte {at}"),
            Self::InvalidArrayType { tag, at } => write!(f, "tipo de arreglo NRBF desconocido ({tag}) en byte {at}"),
            Self::InvalidVarInt { at } => write!(f, "entero variable inválido en byte {at}"),
            Self::InvalidUtf8 { at } => write!(f, "cadena UTF-8 inválida en byte {at}"),
            Self::LimitExceeded { what, at } => write!(f, "límite excedido ({what}) en byte {at}"),
            Self::UnknownMetadata { metadata_id, at } => write!(f, "metadatos de clase {metadata_id} no encontrados en byte {at}"),
            Self::InvalidReference { id_ref } => write!(f, "referencia NRBF inválida a objeto {id_ref}"),
            Self::UnsupportedRecord { tag, at } => write!(f, "registro NRBF no soportado ({tag}) en byte {at}"),
            Self::MissingHeader => write!(f, "falta el encabezado SerializedStreamHeader (0)"),
            Self::DepthExceeded { at } => write!(f, "profundidad máxima de anidamiento excedida en byte {at}"),
            Self::InvalidLength { len, at } => write!(f, "longitud negativa o inválida ({len}) en byte {at}"),
        }
    }
}

impl std::error::Error for NrbfError {}

/// MS-NRBF §2.1.2.3 `PrimitiveTypeEnumeration`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PrimitiveType {
    Boolean = 1,
    Byte = 2,
    Char = 3,
    Decimal = 5,
    Double = 6,
    Int16 = 7,
    Int32 = 8,
    Int64 = 9,
    SByte = 10,
    Single = 11,
    TimeSpan = 12,
    DateTime = 13,
    UInt16 = 14,
    UInt32 = 15,
    UInt64 = 16,
    Null = 17,
    String = 18,
}

impl PrimitiveType {
    fn from_u8(tag: u8, at: usize) -> Result<Self, NrbfError> {
        match tag {
            1 => Ok(Self::Boolean),
            2 => Ok(Self::Byte),
            3 => Ok(Self::Char),
            5 => Ok(Self::Decimal),
            6 => Ok(Self::Double),
            7 => Ok(Self::Int16),
            8 => Ok(Self::Int32),
            9 => Ok(Self::Int64),
            10 => Ok(Self::SByte),
            11 => Ok(Self::Single),
            12 => Ok(Self::TimeSpan),
            13 => Ok(Self::DateTime),
            14 => Ok(Self::UInt16),
            15 => Ok(Self::UInt32),
            16 => Ok(Self::UInt64),
            17 => Ok(Self::Null),
            18 => Ok(Self::String),
            _ => Err(NrbfError::InvalidPrimitiveType { tag, at }),
        }
    }
}

/// A typed primitive value; floats keep exact IEEE-754 bits for lossless round-trip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Primitive {
    Boolean(u8),
    Byte(u8),
    Char(char),
    Decimal(String),
    Double(u64),
    Int16(i16),
    Int32(i32),
    Int64(i64),
    SByte(i8),
    Single(u32),
    TimeSpan(i64),
    DateTime(u64),
    UInt16(u16),
    UInt32(u32),
    UInt64(u64),
    Null,
    String(String),
}

impl Primitive {
    pub fn kind(&self) -> PrimitiveType {
        match self {
            Self::Boolean(_) => PrimitiveType::Boolean,
            Self::Byte(_) => PrimitiveType::Byte,
            Self::Char(_) => PrimitiveType::Char,
            Self::Decimal(_) => PrimitiveType::Decimal,
            Self::Double(_) => PrimitiveType::Double,
            Self::Int16(_) => PrimitiveType::Int16,
            Self::Int32(_) => PrimitiveType::Int32,
            Self::Int64(_) => PrimitiveType::Int64,
            Self::SByte(_) => PrimitiveType::SByte,
            Self::Single(_) => PrimitiveType::Single,
            Self::TimeSpan(_) => PrimitiveType::TimeSpan,
            Self::DateTime(_) => PrimitiveType::DateTime,
            Self::UInt16(_) => PrimitiveType::UInt16,
            Self::UInt32(_) => PrimitiveType::UInt32,
            Self::UInt64(_) => PrimitiveType::UInt64,
            Self::Null => PrimitiveType::Null,
            Self::String(_) => PrimitiveType::String,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Double(bits) => Some(f64::from_bits(*bits)),
            Self::Single(bits) => Some(f64::from(f32::from_bits(*bits))),
            Self::Decimal(s) => s.parse().ok(),
            Self::Int32(v) => Some(f64::from(*v)),
            Self::Int64(v) => Some(*v as f64),
            Self::Int16(v) => Some(f64::from(*v)),
            _ => None,
        }
    }

    pub fn double(value: f64) -> Self {
        Self::Double(value.to_bits())
    }

    pub fn single(value: f32) -> Self {
        Self::Single(value.to_bits())
    }
}

/// MS-NRBF §2.1.2.2 `BinaryTypeEnumeration` paired with its optional `AdditionalTypeInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BinaryType {
    Primitive(PrimitiveType),
    String,
    Object,
    SystemClass(String),
    Class { type_name: String, library_id: i32 },
    ObjectArray,
    StringArray,
    PrimitiveArray(PrimitiveType),
}

impl BinaryType {
    fn tag(&self) -> u8 {
        match self {
            Self::Primitive(_) => 0,
            Self::String => 1,
            Self::Object => 2,
            Self::SystemClass(_) => 3,
            Self::Class { .. } => 4,
            Self::ObjectArray => 5,
            Self::StringArray => 6,
            Self::PrimitiveArray(_) => 7,
        }
    }
}

/// MS-NRBF §2.3.1.1 `ClassInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassInfo {
    pub object_id: i32,
    pub name: String,
    pub member_names: Vec<String>,
}

/// MS-NRBF §2.4.1.1 `BinaryArrayTypeEnumeration`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BinaryArrayType {
    Single = 0,
    Jagged = 1,
    Rectangular = 2,
    SingleOffset = 3,
    JaggedOffset = 4,
    RectangularOffset = 5,
}

impl BinaryArrayType {
    fn from_u8(tag: u8, at: usize) -> Result<Self, NrbfError> {
        match tag {
            0 => Ok(Self::Single),
            1 => Ok(Self::Jagged),
            2 => Ok(Self::Rectangular),
            3 => Ok(Self::SingleOffset),
            4 => Ok(Self::JaggedOffset),
            5 => Ok(Self::RectangularOffset),
            _ => Err(NrbfError::InvalidArrayType { tag, at }),
        }
    }

    fn has_lower_bounds(self) -> bool {
        matches!(self, Self::SingleOffset | Self::JaggedOffset | Self::RectangularOffset)
    }
}

/// A member value inside a class or an element inside an object/string array.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// Inline untyped primitive (for `BinaryType::Primitive`).
    Primitive(Primitive),
    /// A boxed/tagged primitive (`MemberPrimitiveTyped`, record 8).
    TypedPrimitive(Primitive),
    /// `MemberReference` (record 9).
    Reference(i32),
    /// `ObjectNull` (record 10).
    Null,
    /// Inline record (e.g., `BinaryObjectString`, nested `ClassWithMembersAndTypes`, `ClassWithId`,
    /// array), with any `BinaryLibrary` records that appeared immediately before it in the stream.
    Record {
        libraries: Vec<(i32, String)>,
        record: Box<Record>,
    },
}

/// One encoded item inside an object or string array (preserves run-length null compression).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArrayItem {
    Value(Value),
    NullMultiple256(u8),
    NullMultiple(i32),
}

/// Payload of a `BinaryArray` (record 7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArrayData {
    Primitives(Vec<Primitive>),
    Items(Vec<ArrayItem>),
}

/// One MS-NRBF record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    SerializedStreamHeader {
        root_id: i32,
        header_id: i32,
        major_version: i32,
        minor_version: i32,
    },
    ClassWithId {
        object_id: i32,
        metadata_id: i32,
        values: Vec<Value>,
    },
    SystemClassWithMembersAndTypes {
        class_info: ClassInfo,
        member_types: Vec<BinaryType>,
        values: Vec<Value>,
    },
    ClassWithMembersAndTypes {
        class_info: ClassInfo,
        member_types: Vec<BinaryType>,
        library_id: i32,
        values: Vec<Value>,
    },
    BinaryObjectString {
        object_id: i32,
        value: String,
    },
    BinaryArray {
        object_id: i32,
        array_type: BinaryArrayType,
        rank: i32,
        lengths: Vec<i32>,
        lower_bounds: Vec<i32>,
        elem_type: BinaryType,
        data: ArrayData,
    },
    BinaryLibrary {
        library_id: i32,
        library_name: String,
    },
    ArraySinglePrimitive {
        object_id: i32,
        primitive_type: PrimitiveType,
        values: Vec<Primitive>,
    },
    ArraySingleObject {
        object_id: i32,
        length: i32,
        items: Vec<ArrayItem>,
    },
    ArraySingleString {
        object_id: i32,
        length: i32,
        items: Vec<ArrayItem>,
    },
    MessageEnd,
}

/// Parsed MS-NRBF stream: exact sequence of top-level records plus lookup indices over the full
/// object graph (including inline nested objects).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NrbfStream {
    pub root_id: i32,
    pub header_id: i32,
    pub major_version: i32,
    pub minor_version: i32,
    pub records: Vec<Record>,
}

impl NrbfStream {
    /// Builds an index of every record with an `object_id` (top-level and inline nested) and its
    /// resolved class metadata.
    pub fn index(&self) -> GraphIndex<'_> {
        let mut idx = GraphIndex {
            objects: FxHashMap::with_capacity_and_hasher(self.records.len(), Default::default()),
            metas: FxHashMap::default(),
            libraries: FxHashMap::default(),
        };
        for rec in &self.records {
            idx.visit_record(rec);
        }
        idx
    }

    /// Counts all class instances by class name (including inline nested objects and `ClassWithId`).
    #[cfg(test)]
    pub fn class_counts(&self) -> FxHashMap<String, usize> {
        let idx = self.index();
        let mut counts: FxHashMap<String, usize> = FxHashMap::default();
        for rec in idx.objects.values() {
            if let Some(name) = idx.class_name(rec) {
                *counts.entry(name.to_owned()).or_default() += 1;
            }
        }
        counts
    }
}

struct ClassMeta<'a> {
    name: &'a str,
    names: &'a [String],
    by_name: FxHashMap<&'a str, usize>,
}

/// Read-only index over a parsed [`NrbfStream`].
pub struct GraphIndex<'a> {
    pub objects: FxHashMap<i32, &'a Record>,
    metas: FxHashMap<i32, ClassMeta<'a>>,
    pub libraries: FxHashMap<i32, &'a str>,
}

impl<'a> GraphIndex<'a> {
    fn visit_record(&mut self, rec: &'a Record) {
        match rec {
            Record::BinaryLibrary { library_id, library_name } => {
                self.libraries.insert(*library_id, library_name.as_str());
            }
            Record::ClassWithMembersAndTypes { class_info, values, .. } | Record::SystemClassWithMembersAndTypes { class_info, values, .. } => {
                self.objects.insert(class_info.object_id, rec);
                let mut by_name = FxHashMap::with_capacity_and_hasher(class_info.member_names.len(), Default::default());
                for (i, name) in class_info.member_names.iter().enumerate() {
                    by_name.entry(name.as_str()).or_insert(i);
                }
                self.metas.insert(class_info.object_id, ClassMeta { name: class_info.name.as_str(), names: &class_info.member_names, by_name });
                for v in values {
                    self.visit_value(v);
                }
            }
            Record::ClassWithId { object_id, values, .. } => {
                self.objects.insert(*object_id, rec);
                for v in values {
                    self.visit_value(v);
                }
            }
            Record::BinaryObjectString { object_id, .. } | Record::ArraySinglePrimitive { object_id, .. } => {
                self.objects.insert(*object_id, rec);
            }
            Record::ArraySingleObject { object_id, items, .. } | Record::ArraySingleString { object_id, items, .. } => {
                self.objects.insert(*object_id, rec);
                for item in items {
                    if let ArrayItem::Value(v) = item {
                        self.visit_value(v);
                    }
                }
            }
            Record::BinaryArray { object_id, data, .. } => {
                self.objects.insert(*object_id, rec);
                if let ArrayData::Items(items) = data {
                    for item in items {
                        if let ArrayItem::Value(v) = item {
                            self.visit_value(v);
                        }
                    }
                }
            }
            Record::SerializedStreamHeader { .. } | Record::MessageEnd => {}
        }
    }

    fn visit_value(&mut self, value: &'a Value) {
        if let Value::Record { libraries, record } = value {
            for (id, name) in libraries {
                self.libraries.insert(*id, name.as_str());
            }
            self.visit_record(record);
        }
    }

    pub fn class_name(&self, rec: &'a Record) -> Option<&'a str> {
        match rec {
            Record::ClassWithMembersAndTypes { class_info, .. } | Record::SystemClassWithMembersAndTypes { class_info, .. } => Some(class_info.name.as_str()),
            Record::ClassWithId { metadata_id, .. } => self.metas.get(metadata_id).map(|meta| meta.name),
            _ => None,
        }
    }

    pub fn member_names(&self, rec: &'a Record) -> Option<&'a [String]> {
        match rec {
            Record::ClassWithMembersAndTypes { class_info, .. } | Record::SystemClassWithMembersAndTypes { class_info, .. } => Some(&class_info.member_names),
            Record::ClassWithId { metadata_id, .. } => self.metas.get(metadata_id).map(|meta| meta.names),
            _ => None,
        }
    }

    pub fn member_values(&self, rec: &'a Record) -> Option<&'a [Value]> {
        match rec {
            Record::ClassWithMembersAndTypes { values, .. } | Record::SystemClassWithMembersAndTypes { values, .. } | Record::ClassWithId { values, .. } => Some(values),
            _ => None,
        }
    }

    /// Resolves a `Value` to a `String` if it is a string primitive, inline `BinaryObjectString`,
    /// or `MemberReference` pointing to a `BinaryObjectString`.
    pub fn resolve_string(&self, value: &'a Value) -> Option<&'a str> {
        match value {
            Value::Primitive(Primitive::String(s)) | Value::TypedPrimitive(Primitive::String(s)) => Some(s.as_str()),
            Value::Record { record, .. } => match record.as_ref() {
                Record::BinaryObjectString { value, .. } => Some(value.as_str()),
                _ => None,
            },
            Value::Reference(id) => match self.objects.get(id).copied() {
                Some(Record::BinaryObjectString { value, .. }) => Some(value.as_str()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Resolves a `Value` to the target `Record` (either inline or via `MemberReference`).
    pub fn resolve_record(&self, value: &'a Value) -> Option<&'a Record> {
        match value {
            Value::Record { record, .. } => Some(record.as_ref()),
            Value::Reference(id) => self.objects.get(id).copied(),
            _ => None,
        }
    }

    /// Returns the named field's `Value` on a class record in O(1).
    pub fn field(&self, rec: &'a Record, field_name: &str) -> Option<&'a Value> {
        let (meta_id, values) = match rec {
            Record::ClassWithMembersAndTypes { class_info, values, .. } | Record::SystemClassWithMembersAndTypes { class_info, values, .. } => (class_info.object_id, values.as_slice()),
            Record::ClassWithId { metadata_id, values, .. } => (*metadata_id, values.as_slice()),
            _ => return None,
        };
        let i = *self.metas.get(&meta_id)?.by_name.get(field_name)?;
        values.get(i)
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn corrupt_inputs_return_errors_without_panicking() {
        assert!(NrbfStream::parse(&[]).is_err());
        assert!(NrbfStream::parse(&[1, 2, 3]).is_err());
        // Valid header followed by truncated record and unknown tag.
        let mut bad = vec![0, 1, 0, 0, 0, 255, 255, 255, 255, 1, 0, 0, 0, 0, 0, 0, 0];
        bad.push(99);
        assert!(matches!(NrbfStream::parse(&bad), Err(NrbfError::InvalidRecordType { tag: 99, .. })));
        // Negative array length.
        let mut neg = vec![0, 1, 0, 0, 0, 255, 255, 255, 255, 1, 0, 0, 0, 0, 0, 0, 0];
        neg.push(16);
        neg.extend_from_slice(&1i32.to_le_bytes());
        neg.extend_from_slice(&(-5i32).to_le_bytes());
        assert!(matches!(NrbfStream::parse(&neg), Err(NrbfError::InvalidLength { len: -5, .. })));
    }

    #[test]
    fn sample_dprj_round_trips_byte_for_byte_and_dumps_schema() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../MEJORAMIENTO DEL PARQUE VIRGEN .dprj");
        if !path.exists() {
            return;
        }
        let raw = std::fs::read(&path).expect("read sample .dprj");
        let stream = NrbfStream::parse(&raw).expect("parse sample .dprj");
        let reencoded = stream.encode();
        assert_eq!(reencoded.len(), raw.len(), "encoded length matches original byte-for-byte");
        assert_eq!(reencoded, raw, "encoded bytes match original byte-for-byte");

        let counts = stream.class_counts();
        // Fixed regression counts for the reference .dprj ("MEJORAMIENTO DEL PARQUE VIRGEN .dprj").
        assert_eq!(counts.len(), 50);
        assert_eq!(counts.get("Delphin.Entidades.ProyectoExport"), Some(&1));
        assert_eq!(counts.get("Delphin.Entidades.Proyecto"), Some(&1));
        assert_eq!(counts.get("Delphin.Entidades.Presupuesto"), Some(&1));
        assert_eq!(counts.get("Delphin.Entidades.CostoUnitario"), Some(&244));
        assert_eq!(counts.get("Delphin.Entidades.SubtotalCosto"), Some(&840));
        assert_eq!(counts.get("Delphin.Entidades.ComposicionCosto"), Some(&966));
        assert_eq!(counts.get("Delphin.Entidades.Unidad"), Some(&105));
        assert_eq!(counts.get("Delphin.Entidades.UnidadTipoCosto"), Some(&162));
        assert_eq!(counts.get("Delphin.Entidades.ListaPrecio"), Some(&158));
        assert_eq!(counts.get("Delphin.Entidades.TituloPie"), Some(&8));
        assert_eq!(counts.get("Delphin.Entidades.ProgramacionCosto"), Some(&168));
        assert_eq!(counts.get("Delphin.Entidades.Metrado"), Some(&13));
        assert_eq!(counts.get("Delphin.Entidades.TituloGasto"), Some(&8));
        assert_eq!(counts.get("Delphin.Entidades.GastoUnitario"), Some(&7));
    }

    #[test]
    #[ignore = "schema inspection helper for Fase 1"]
    fn dump_dprj_class_schemas() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../MEJORAMIENTO DEL PARQUE VIRGEN .dprj");
        let raw = std::fs::read(&path).unwrap();
        let stream = NrbfStream::parse(&raw).unwrap();
        let idx = stream.index();

        // Collect first ClassWithMembersAndTypes / SystemClassWithMembersAndTypes for each class name.
        let mut seen: std::collections::BTreeMap<&str, &Record> = std::collections::BTreeMap::new();
        for rec in idx.objects.values() {
            match rec {
                Record::ClassWithMembersAndTypes { class_info, .. } | Record::SystemClassWithMembersAndTypes { class_info, .. } => {
                    seen.entry(class_info.name.as_str()).or_insert(*rec);
                }
                _ => {}
            }
        }
        for (name, rec) in seen {
            if (name.starts_with("System.Collections.Generic.List") || name.starts_with("Delphin.Persistence.PersistentList"))
                && !name.contains("CostoUnitario")
                && !name.contains("Presupuesto")
            {
                continue;
            }
            let (lib, types, names, vals) = match rec {
                Record::ClassWithMembersAndTypes { class_info, member_types, library_id, values } => (Some(*library_id), member_types, &class_info.member_names, values),
                Record::SystemClassWithMembersAndTypes { class_info, member_types, values } => (None, member_types, &class_info.member_names, values),
                _ => continue,
            };
            println!("\n=== CLASS {name} (lib={lib:?}, fields={}) ===", names.len());
            for ((f, t), v) in names.iter().zip(types.iter()).zip(vals.iter()) {
                let sample = match v {
                    Value::Primitive(p) => format!("{p:?}"),
                    Value::TypedPrimitive(p) => format!("Typed({p:?})"),
                    Value::Null => "null".into(),
                    Value::Reference(id) => match idx.objects.get(id) {
                        Some(Record::BinaryObjectString { value, .. }) => format!("Ref({id} => {:?})", value.chars().take(40).collect::<String>()),
                        Some(other) => format!("Ref({id} => {})", idx.class_name(other).unwrap_or("Array/Other")),
                        None => format!("Ref({id})"),
                    },
                    Value::Record { record, .. } => match record.as_ref() {
                        Record::BinaryObjectString { value, .. } => format!("Str({:?})", value.chars().take(40).collect::<String>()),
                        other => format!("Inline({})", idx.class_name(other).unwrap_or("Array/Other")),
                    },
                };
                println!("  {f} : {t:?} = {sample}");
            }
        }

        // Inspect 1 title CostoUnitario, 1 %mo Unidad, and all TituloPie rows.
        println!("\n=== TITLES vs LEAF CostoUnitario ===");
        for rec in idx.objects.values() {
            if idx.class_name(rec) == Some("Delphin.Entidades.CostoUnitario") {
                let num = idx.field(rec, "numeracion_costo").and_then(|v| idx.resolve_string(v)).unwrap_or("");
                if num == "1" || num == "1.1" {
                    let desc = idx.field(rec, "descripcion_costo").and_then(|v| idx.resolve_string(v)).unwrap_or("");
                    let uid = idx.field(rec, "id_unidad").and_then(|v| idx.resolve_string(v));
                    let sub_cnt = idx.field(rec, "Subcostos").and_then(|v| idx.resolve_record(v)).and_then(|r| idx.field(r, "_size"));
                    let st_cnt = idx.field(rec, "Subtotales").and_then(|v| idx.resolve_record(v)).and_then(|r| idx.field(r, "_size"));
                    let prog_cnt = idx.field(rec, "Programaciones").and_then(|v| idx.resolve_record(v)).and_then(|r| idx.field(r, "List`1+_size"));
                    let parcial = idx.field(rec, "parcial_costo");
                    println!("  title {num} ({desc}): id_unidad={uid:?}, Subcostos={sub_cnt:?}, Subtotales={st_cnt:?}, Programaciones={prog_cnt:?}, parcial={parcial:?}");
                }
            }
            if idx.class_name(rec) == Some("Delphin.Entidades.Unidad") {
                let dep = idx.field(rec, "es_dependiente").and_then(|v| idx.resolve_string(v));
                if dep == Some("S") {
                    let id = idx.field(rec, "id_unidad").and_then(|v| idx.resolve_string(v)).unwrap_or("");
                    let desc = idx.field(rec, "descripcion_unidad").and_then(|v| idx.resolve_string(v)).unwrap_or("");
                    let tipo = idx.field(rec, "tipo_unidad").and_then(|v| idx.resolve_string(v)).unwrap_or("");
                    let tc = idx.field(rec, "id_tipocostodependencia").and_then(|v| idx.resolve_string(v));
                    let mag = idx.field(rec, "magnitud_unidad");
                    println!("  dep Unidad {id} ({desc}): tipo={tipo}, tc={tc:?}, mag={mag:?}");
                }
            }
            if idx.class_name(rec) == Some("Delphin.Entidades.TituloPie") {
                let pos = idx.field(rec, "posicion_titulo");
                let desc = idx.field(rec, "descripcion_titulo").and_then(|v| idx.resolve_string(v)).unwrap_or("");
                let tipo = idx.field(rec, "tipo_titulo").and_then(|v| idx.resolve_string(v)).unwrap_or("");
                let sec = idx.field(rec, "seccion_titulo").and_then(|v| idx.resolve_string(v)).unwrap_or("");
                let clave = idx.field(rec, "clave").and_then(|v| idx.resolve_string(v)).unwrap_or("");
                let formula = idx.field(rec, "formula").and_then(|v| idx.resolve_string(v)).unwrap_or("");
                let pct = idx.field(rec, "porcentaje_titulo");
                let costo = idx.field(rec, "costo_titulo");
                println!("  TituloPie pos={pos:?} desc={desc:?} tipo={tipo} sec={sec} clave={clave:?} formula={formula:?} pct={pct:?} costo={costo:?}");
            }
        }
    }
}
