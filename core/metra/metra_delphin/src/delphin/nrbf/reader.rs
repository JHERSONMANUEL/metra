//! Binary MS-NRBF stream parser (`NrbfStream::parse`) and reference validator.

use super::*;

impl NrbfStream {
    /// Parses a complete MS-NRBF binary stream without instantiating any types.
    pub fn parse(bytes: &[u8]) -> Result<Self, NrbfError> {
        let mut reader = Reader { bytes, pos: 0, metas: rustc_hash::FxHashMap::default() };
        if reader.pos >= bytes.len() {
            return Err(NrbfError::MissingHeader);
        }
        let tag = reader.read_u8()?;
        if tag != 0 {
            return Err(NrbfError::MissingHeader);
        }
        let root_id = reader.read_i32()?;
        let header_id = reader.read_i32()?;
        let major_version = reader.read_i32()?;
        let minor_version = reader.read_i32()?;

        let mut records = Vec::new();
        while reader.pos < bytes.len() {
            let rec = reader.read_record(0)?;
            let ended = matches!(rec, Record::MessageEnd);
            records.push(rec);
            if ended {
                break;
            }
        }
        let stream = Self { root_id, header_id, major_version, minor_version, records };
        stream.validate_references()?;
        Ok(stream)
    }


    /// Ensures every `MemberReference` in the stream points to a defined `object_id`.
    fn validate_references(&self) -> Result<(), NrbfError> {
        let idx = self.index();
        for rec in &self.records {
            check_refs_record(rec, &idx)?;
        }
        Ok(())
    }
}

fn check_refs_record(rec: &Record, idx: &GraphIndex<'_>) -> Result<(), NrbfError> {
    match rec {
        Record::ClassWithMembersAndTypes { values, .. } | Record::SystemClassWithMembersAndTypes { values, .. } | Record::ClassWithId { values, .. } => {
            for v in values {
                check_refs_value(v, idx)?;
            }
        }
        Record::ArraySingleObject { items, .. } | Record::ArraySingleString { items, .. } => {
            for item in items {
                if let ArrayItem::Value(v) = item {
                    check_refs_value(v, idx)?;
                }
            }
        }
        Record::BinaryArray { data: ArrayData::Items(items), .. } => {
            for item in items {
                if let ArrayItem::Value(v) = item {
                    check_refs_value(v, idx)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn check_refs_value(value: &Value, idx: &GraphIndex<'_>) -> Result<(), NrbfError> {
    match value {
        Value::Reference(id_ref) => {
            if !idx.objects.contains_key(id_ref) {
                return Err(NrbfError::InvalidReference { id_ref: *id_ref });
            }
        }
        Value::Record { record, .. } => check_refs_record(record, idx)?,
        _ => {}
    }
    Ok(())
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    metas: rustc_hash::FxHashMap<i32, std::rc::Rc<Vec<BinaryType>>>,
}

impl<'a> Reader<'a> {
    fn read_u8(&mut self) -> Result<u8, NrbfError> {
        let b = *self.bytes.get(self.pos).ok_or(NrbfError::UnexpectedEof { at: self.pos })?;
        self.pos += 1;
        Ok(b)
    }

    fn read_bytes<const N: usize>(&mut self) -> Result<[u8; N], NrbfError> {
        let end = self.pos.checked_add(N).ok_or(NrbfError::UnexpectedEof { at: self.pos })?;
        if end > self.bytes.len() {
            return Err(NrbfError::UnexpectedEof { at: self.pos });
        }
        let mut buf = [0u8; N];
        buf.copy_from_slice(&self.bytes[self.pos..end]);
        self.pos = end;
        Ok(buf)
    }

    fn read_i16(&mut self) -> Result<i16, NrbfError> {
        Ok(i16::from_le_bytes(self.read_bytes::<2>()?))
    }

    fn read_u16(&mut self) -> Result<u16, NrbfError> {
        Ok(u16::from_le_bytes(self.read_bytes::<2>()?))
    }

    fn read_i32(&mut self) -> Result<i32, NrbfError> {
        Ok(i32::from_le_bytes(self.read_bytes::<4>()?))
    }

    fn read_u32(&mut self) -> Result<u32, NrbfError> {
        Ok(u32::from_le_bytes(self.read_bytes::<4>()?))
    }

    fn read_i64(&mut self) -> Result<i64, NrbfError> {
        Ok(i64::from_le_bytes(self.read_bytes::<8>()?))
    }

    fn read_u64(&mut self) -> Result<u64, NrbfError> {
        Ok(u64::from_le_bytes(self.read_bytes::<8>()?))
    }

    fn read_var_usize(&mut self) -> Result<usize, NrbfError> {
        let start = self.pos;
        let mut value: u32 = 0;
        let mut shift = 0u32;
        for _ in 0..5 {
            let b = self.read_u8()?;
            value |= u32::from(b & 0x7F) << shift;
            if (b & 0x80) == 0 {
                return Ok(value as usize);
            }
            shift += 7;
        }
        Err(NrbfError::InvalidVarInt { at: start })
    }

    fn read_string(&mut self) -> Result<String, NrbfError> {
        let start = self.pos;
        let len = self.read_var_usize()?;
        if len > MAX_STRING_BYTES {
            return Err(NrbfError::LimitExceeded { what: "string", at: start });
        }
        let end = self.pos.checked_add(len).ok_or(NrbfError::UnexpectedEof { at: self.pos })?;
        if end > self.bytes.len() {
            return Err(NrbfError::UnexpectedEof { at: self.pos });
        }
        let slice = &self.bytes[self.pos..end];
        let s = std::str::from_utf8(slice).map_err(|_| NrbfError::InvalidUtf8 { at: self.pos })?;
        self.pos = end;
        Ok(s.to_owned())
    }

    fn read_utf8_char(&mut self) -> Result<char, NrbfError> {
        let start = self.pos;
        let first = self.read_u8()?;
        let width = if first < 0x80 {
            1
        } else if (first & 0xE0) == 0xC0 {
            2
        } else if (first & 0xF0) == 0xE0 {
            3
        } else if (first & 0xF8) == 0xF0 {
            4
        } else {
            return Err(NrbfError::InvalidUtf8 { at: start });
        };
        let mut buf = [0u8; 4];
        buf[0] = first;
        for slot in buf.iter_mut().take(width).skip(1) {
            *slot = self.read_u8()?;
        }
        std::str::from_utf8(&buf[..width]).ok().and_then(|s| s.chars().next()).ok_or(NrbfError::InvalidUtf8 { at: start })
    }

    fn read_primitive(&mut self, kind: PrimitiveType) -> Result<Primitive, NrbfError> {
        Ok(match kind {
            PrimitiveType::Boolean => Primitive::Boolean(self.read_u8()?),
            PrimitiveType::Byte => Primitive::Byte(self.read_u8()?),
            PrimitiveType::Char => Primitive::Char(self.read_utf8_char()?),
            PrimitiveType::Decimal => Primitive::Decimal(self.read_string()?),
            PrimitiveType::Double => Primitive::Double(self.read_u64()?),
            PrimitiveType::Int16 => Primitive::Int16(self.read_i16()?),
            PrimitiveType::Int32 => Primitive::Int32(self.read_i32()?),
            PrimitiveType::Int64 => Primitive::Int64(self.read_i64()?),
            PrimitiveType::SByte => Primitive::SByte(self.read_u8()? as i8),
            PrimitiveType::Single => Primitive::Single(self.read_u32()?),
            PrimitiveType::TimeSpan => Primitive::TimeSpan(self.read_i64()?),
            PrimitiveType::DateTime => Primitive::DateTime(self.read_u64()?),
            PrimitiveType::UInt16 => Primitive::UInt16(self.read_u16()?),
            PrimitiveType::UInt32 => Primitive::UInt32(self.read_u32()?),
            PrimitiveType::UInt64 => Primitive::UInt64(self.read_u64()?),
            PrimitiveType::Null => Primitive::Null,
            PrimitiveType::String => Primitive::String(self.read_string()?),
        })
    }

    fn read_class_info(&mut self) -> Result<ClassInfo, NrbfError> {
        let object_id = self.read_i32()?;
        let name = self.read_string()?;
        let count_at = self.pos;
        let count = self.read_i32()?;
        if count < 0 || count as usize > 65_536 {
            return Err(NrbfError::InvalidLength { len: count, at: count_at });
        }
        let mut member_names = Vec::with_capacity(count as usize);
        for _ in 0..count {
            member_names.push(self.read_string()?);
        }
        Ok(ClassInfo { object_id, name, member_names })
    }

    fn read_member_type_info(&mut self, count: usize) -> Result<Vec<BinaryType>, NrbfError> {
        let mut tags = Vec::with_capacity(count);
        for _ in 0..count {
            let at = self.pos;
            tags.push((self.read_u8()?, at));
        }
        let mut types = Vec::with_capacity(count);
        for (tag, at) in tags {
            types.push(self.read_binary_type_info(tag, at)?);
        }
        Ok(types)
    }

    fn read_binary_type_info(&mut self, tag: u8, at: usize) -> Result<BinaryType, NrbfError> {
        match tag {
            0 => {
                let p_at = self.pos;
                Ok(BinaryType::Primitive(PrimitiveType::from_u8(self.read_u8()?, p_at)?))
            }
            1 => Ok(BinaryType::String),
            2 => Ok(BinaryType::Object),
            3 => Ok(BinaryType::SystemClass(self.read_string()?)),
            4 => Ok(BinaryType::Class { type_name: self.read_string()?, library_id: self.read_i32()? }),
            5 => Ok(BinaryType::ObjectArray),
            6 => Ok(BinaryType::StringArray),
            7 => {
                let p_at = self.pos;
                Ok(BinaryType::PrimitiveArray(PrimitiveType::from_u8(self.read_u8()?, p_at)?))
            }
            _ => Err(NrbfError::InvalidBinaryType { tag, at }),
        }
    }

    fn read_member_values(&mut self, types: &[BinaryType], depth: usize) -> Result<Vec<Value>, NrbfError> {
        let mut values = Vec::with_capacity(types.len());
        for bt in types {
            match bt {
                BinaryType::Primitive(p) => values.push(Value::Primitive(self.read_primitive(*p)?)),
                _ => values.push(self.read_value_record(depth + 1)?),
            }
        }
        Ok(values)
    }

    fn read_value_record(&mut self, depth: usize) -> Result<Value, NrbfError> {
        if depth > MAX_DEPTH {
            return Err(NrbfError::DepthExceeded { at: self.pos });
        }
        let mut libraries = Vec::new();
        loop {
            let at = self.pos;
            let tag = self.read_u8()?;
            match tag {
                8 => {
                    let p_at = self.pos;
                    let pt = PrimitiveType::from_u8(self.read_u8()?, p_at)?;
                    return Ok(Value::TypedPrimitive(self.read_primitive(pt)?));
                }
                9 => return Ok(Value::Reference(self.read_i32()?)),
                10 => return Ok(Value::Null),
                12 => {
                    let library_id = self.read_i32()?;
                    let library_name = self.read_string()?;
                    libraries.push((library_id, library_name));
                }
                _ => {
                    let record = self.read_record_with_tag(tag, at, depth)?;
                    return Ok(Value::Record { libraries, record: Box::new(record) });
                }
            }
        }
    }

    fn read_array_items(&mut self, total: usize, depth: usize) -> Result<Vec<ArrayItem>, NrbfError> {
        let mut items = Vec::with_capacity(total.min(self.bytes.len().saturating_sub(self.pos)));
        let mut filled = 0usize;
        while filled < total {
            let at = self.pos;
            let tag = self.read_u8()?;
            match tag {
                13 => {
                    let count = self.read_u8()?;
                    if count == 0 {
                        return Err(NrbfError::InvalidLength { len: 0, at });
                    }
                    filled = filled.saturating_add(usize::from(count));
                    if filled > total {
                        return Err(NrbfError::InvalidLength { len: i32::from(count), at });
                    }
                    items.push(ArrayItem::NullMultiple256(count));
                }
                14 => {
                    let count = self.read_i32()?;
                    if count <= 0 {
                        return Err(NrbfError::InvalidLength { len: count, at });
                    }
                    filled = filled.saturating_add(count as usize);
                    if filled > total {
                        return Err(NrbfError::InvalidLength { len: count, at });
                    }
                    items.push(ArrayItem::NullMultiple(count));
                }
                8 => {
                    let p_at = self.pos;
                    let pt = PrimitiveType::from_u8(self.read_u8()?, p_at)?;
                    items.push(ArrayItem::Value(Value::TypedPrimitive(self.read_primitive(pt)?)));
                    filled += 1;
                }
                9 => {
                    items.push(ArrayItem::Value(Value::Reference(self.read_i32()?)));
                    filled += 1;
                }
                10 => {
                    items.push(ArrayItem::Value(Value::Null));
                    filled += 1;
                }
                12 => {
                    // Interleaved BinaryLibrary before an inline array element.
                    self.pos = at;
                    let val = self.read_value_record(depth + 1)?;
                    items.push(ArrayItem::Value(val));
                    filled += 1;
                }
                _ => {
                    let rec = self.read_record_with_tag(tag, at, depth + 1)?;
                    items.push(ArrayItem::Value(Value::Record { libraries: Vec::new(), record: Box::new(rec) }));
                    filled += 1;
                }
            }
        }
        Ok(items)
    }

    fn read_record(&mut self, depth: usize) -> Result<Record, NrbfError> {
        let at = self.pos;
        let tag = self.read_u8()?;
        self.read_record_with_tag(tag, at, depth)
    }

    fn read_record_with_tag(&mut self, tag: u8, at: usize, depth: usize) -> Result<Record, NrbfError> {
        if depth > MAX_DEPTH {
            return Err(NrbfError::DepthExceeded { at });
        }
        match tag {
            0 => Ok(Record::SerializedStreamHeader { root_id: self.read_i32()?, header_id: self.read_i32()?, major_version: self.read_i32()?, minor_version: self.read_i32()? }),
            1 => {
                let object_id = self.read_i32()?;
                let meta_at = self.pos;
                let metadata_id = self.read_i32()?;
                let types = std::rc::Rc::clone(self.metas.get(&metadata_id).ok_or(NrbfError::UnknownMetadata { metadata_id, at: meta_at })?);
                let values = self.read_member_values(&types, depth)?;
                Ok(Record::ClassWithId { object_id, metadata_id, values })
            }
            4 => {
                let class_info = self.read_class_info()?;
                let member_types = self.read_member_type_info(class_info.member_names.len())?;
                let shared = std::rc::Rc::new(member_types.clone());
                self.metas.insert(class_info.object_id, shared);
                let values = self.read_member_values(&member_types, depth)?;
                Ok(Record::SystemClassWithMembersAndTypes { class_info, member_types, values })
            }
            5 => {
                let class_info = self.read_class_info()?;
                let member_types = self.read_member_type_info(class_info.member_names.len())?;
                let library_id = self.read_i32()?;
                let shared = std::rc::Rc::new(member_types.clone());
                self.metas.insert(class_info.object_id, shared);
                let values = self.read_member_values(&member_types, depth)?;
                Ok(Record::ClassWithMembersAndTypes { class_info, member_types, library_id, values })
            }
            6 => {
                let object_id = self.read_i32()?;
                let value = self.read_string()?;
                Ok(Record::BinaryObjectString { object_id, value })
            }
            7 => {
                let object_id = self.read_i32()?;
                let arr_at = self.pos;
                let array_type = BinaryArrayType::from_u8(self.read_u8()?, arr_at)?;
                let rank_at = self.pos;
                let rank = self.read_i32()?;
                if !(1..=32).contains(&rank) {
                    return Err(NrbfError::InvalidLength { len: rank, at: rank_at });
                }
                let mut lengths = Vec::with_capacity(rank as usize);
                let mut total: usize = 1;
                for _ in 0..rank {
                    let l_at = self.pos;
                    let len = self.read_i32()?;
                    if len < 0 {
                        return Err(NrbfError::InvalidLength { len, at: l_at });
                    }
                    total = total.checked_mul(len as usize).ok_or(NrbfError::LimitExceeded { what: "array", at: l_at })?;
                    if total > MAX_ARRAY_LEN {
                        return Err(NrbfError::LimitExceeded { what: "array", at: l_at });
                    }
                    lengths.push(len);
                }
                let mut lower_bounds = Vec::new();
                if array_type.has_lower_bounds() {
                    lower_bounds.reserve(rank as usize);
                    for _ in 0..rank {
                        lower_bounds.push(self.read_i32()?);
                    }
                }
                let et_at = self.pos;
                let et_tag = self.read_u8()?;
                let elem_type = self.read_binary_type_info(et_tag, et_at)?;
                let data = match elem_type {
                    BinaryType::Primitive(p) => {
                        let cap = total.min(self.bytes.len().saturating_sub(self.pos));
                        let mut vals = Vec::with_capacity(cap);
                        for _ in 0..total {
                            vals.push(self.read_primitive(p)?);
                        }
                        ArrayData::Primitives(vals)
                    }
                    _ => ArrayData::Items(self.read_array_items(total, depth)?),
                };
                Ok(Record::BinaryArray { object_id, array_type, rank, lengths, lower_bounds, elem_type, data })
            }
            11 => Ok(Record::MessageEnd),
            12 => Ok(Record::BinaryLibrary { library_id: self.read_i32()?, library_name: self.read_string()? }),
            15 => {
                let object_id = self.read_i32()?;
                let l_at = self.pos;
                let length = self.read_i32()?;
                if length < 0 || length as usize > MAX_ARRAY_LEN {
                    return Err(NrbfError::InvalidLength { len: length, at: l_at });
                }
                let p_at = self.pos;
                let primitive_type = PrimitiveType::from_u8(self.read_u8()?, p_at)?;
                let cap = (length as usize).min(self.bytes.len().saturating_sub(self.pos));
                let mut values = Vec::with_capacity(cap);
                for _ in 0..length {
                    values.push(self.read_primitive(primitive_type)?);
                }
                Ok(Record::ArraySinglePrimitive { object_id, primitive_type, values })
            }
            16 => {
                let object_id = self.read_i32()?;
                let l_at = self.pos;
                let length = self.read_i32()?;
                if length < 0 || length as usize > MAX_ARRAY_LEN {
                    return Err(NrbfError::InvalidLength { len: length, at: l_at });
                }
                let items = self.read_array_items(length as usize, depth)?;
                Ok(Record::ArraySingleObject { object_id, length, items })
            }
            17 => {
                let object_id = self.read_i32()?;
                let l_at = self.pos;
                let length = self.read_i32()?;
                if length < 0 || length as usize > MAX_ARRAY_LEN {
                    return Err(NrbfError::InvalidLength { len: length, at: l_at });
                }
                let items = self.read_array_items(length as usize, depth)?;
                Ok(Record::ArraySingleString { object_id, length, items })
            }
            2 | 3 | 21 | 22 => Err(NrbfError::UnsupportedRecord { tag, at }),
            _ => Err(NrbfError::InvalidRecordType { tag, at }),
        }
    }
}

