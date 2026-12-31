//! Binary MS-NRBF stream serializer (`NrbfStream::encode`).

use super::*;

impl NrbfStream {
    /// Serializes the stream back to MS-NRBF bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.records.len().saturating_mul(64).max(4096));
        out.push(0);
        write_i32(&mut out, self.root_id);
        write_i32(&mut out, self.header_id);
        write_i32(&mut out, self.major_version);
        write_i32(&mut out, self.minor_version);
        for rec in &self.records {
            write_record(&mut out, rec);
        }
        out
    }

}

fn write_i32(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn write_var_usize(out: &mut Vec<u8>, mut v: usize) {
    loop {
        let mut byte = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if v == 0 {
            break;
        }
    }
}

fn write_string(out: &mut Vec<u8>, s: &str) {
    write_var_usize(out, s.len());
    out.extend_from_slice(s.as_bytes());
}

fn write_primitive(out: &mut Vec<u8>, p: &Primitive) {
    match p {
        Primitive::Boolean(v) | Primitive::Byte(v) => out.push(*v),
        Primitive::Char(c) => {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
        Primitive::Decimal(s) | Primitive::String(s) => write_string(out, s),
        Primitive::Double(bits) | Primitive::DateTime(bits) | Primitive::UInt64(bits) => out.extend_from_slice(&bits.to_le_bytes()),
        Primitive::Int16(v) => out.extend_from_slice(&v.to_le_bytes()),
        Primitive::Int32(v) => out.extend_from_slice(&v.to_le_bytes()),
        Primitive::Int64(v) | Primitive::TimeSpan(v) => out.extend_from_slice(&v.to_le_bytes()),
        Primitive::SByte(v) => out.push(*v as u8),
        Primitive::Single(bits) | Primitive::UInt32(bits) => out.extend_from_slice(&bits.to_le_bytes()),
        Primitive::UInt16(v) => out.extend_from_slice(&v.to_le_bytes()),
        Primitive::Null => {}
    }
}

fn write_class_info(out: &mut Vec<u8>, info: &ClassInfo) {
    write_i32(out, info.object_id);
    write_string(out, &info.name);
    write_i32(out, info.member_names.len() as i32);
    for name in &info.member_names {
        write_string(out, name);
    }
}

fn write_binary_type_additional(out: &mut Vec<u8>, bt: &BinaryType) {
    match bt {
        BinaryType::Primitive(p) | BinaryType::PrimitiveArray(p) => out.push(*p as u8),
        BinaryType::SystemClass(name) => write_string(out, name),
        BinaryType::Class { type_name, library_id } => {
            write_string(out, type_name);
            write_i32(out, *library_id);
        }
        BinaryType::String | BinaryType::Object | BinaryType::ObjectArray | BinaryType::StringArray => {}
    }
}

fn write_member_type_info(out: &mut Vec<u8>, types: &[BinaryType]) {
    for bt in types {
        out.push(bt.tag());
    }
    for bt in types {
        write_binary_type_additional(out, bt);
    }
}

fn write_value(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Primitive(p) => write_primitive(out, p),
        Value::TypedPrimitive(p) => {
            out.push(8);
            out.push(p.kind() as u8);
            write_primitive(out, p);
        }
        Value::Reference(id_ref) => {
            out.push(9);
            write_i32(out, *id_ref);
        }
        Value::Null => out.push(10),
        Value::Record { libraries, record } => {
            for (lib_id, lib_name) in libraries {
                out.push(12);
                write_i32(out, *lib_id);
                write_string(out, lib_name);
            }
            write_record(out, record);
        }
    }
}

fn write_array_items(out: &mut Vec<u8>, items: &[ArrayItem]) {
    for item in items {
        match item {
            ArrayItem::Value(v) => write_value(out, v),
            ArrayItem::NullMultiple256(n) => {
                out.push(13);
                out.push(*n);
            }
            ArrayItem::NullMultiple(n) => {
                out.push(14);
                write_i32(out, *n);
            }
        }
    }
}

fn write_record(out: &mut Vec<u8>, rec: &Record) {
    match rec {
        Record::SerializedStreamHeader { root_id, header_id, major_version, minor_version } => {
            out.push(0);
            write_i32(out, *root_id);
            write_i32(out, *header_id);
            write_i32(out, *major_version);
            write_i32(out, *minor_version);
        }
        Record::ClassWithId { object_id, metadata_id, values } => {
            out.push(1);
            write_i32(out, *object_id);
            write_i32(out, *metadata_id);
            for v in values {
                write_value(out, v);
            }
        }
        Record::SystemClassWithMembersAndTypes { class_info, member_types, values } => {
            out.push(4);
            write_class_info(out, class_info);
            write_member_type_info(out, member_types);
            for v in values {
                write_value(out, v);
            }
        }
        Record::ClassWithMembersAndTypes { class_info, member_types, library_id, values } => {
            out.push(5);
            write_class_info(out, class_info);
            write_member_type_info(out, member_types);
            write_i32(out, *library_id);
            for v in values {
                write_value(out, v);
            }
        }
        Record::BinaryObjectString { object_id, value } => {
            out.push(6);
            write_i32(out, *object_id);
            write_string(out, value);
        }
        Record::BinaryArray { object_id, array_type, rank, lengths, lower_bounds, elem_type, data } => {
            out.push(7);
            write_i32(out, *object_id);
            out.push(*array_type as u8);
            write_i32(out, *rank);
            for &len in lengths {
                write_i32(out, len);
            }
            for &lb in lower_bounds {
                write_i32(out, lb);
            }
            out.push(elem_type.tag());
            write_binary_type_additional(out, elem_type);
            match data {
                ArrayData::Primitives(vals) => {
                    for p in vals {
                        write_primitive(out, p);
                    }
                }
                ArrayData::Items(items) => write_array_items(out, items),
            }
        }
        Record::BinaryLibrary { library_id, library_name } => {
            out.push(12);
            write_i32(out, *library_id);
            write_string(out, library_name);
        }
        Record::ArraySinglePrimitive { object_id, primitive_type, values } => {
            out.push(15);
            write_i32(out, *object_id);
            write_i32(out, values.len() as i32);
            out.push(*primitive_type as u8);
            for p in values {
                write_primitive(out, p);
            }
        }
        Record::ArraySingleObject { object_id, length, items } => {
            out.push(16);
            write_i32(out, *object_id);
            write_i32(out, *length);
            write_array_items(out, items);
        }
        Record::ArraySingleString { object_id, length, items } => {
            out.push(17);
            write_i32(out, *object_id);
            write_i32(out, *length);
            write_array_items(out, items);
        }
        Record::MessageEnd => out.push(11),
    }
}

