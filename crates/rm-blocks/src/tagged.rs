//! Primitives for the tagged-field encoding used inside `.rm` block payloads.
//!
//! Each tagged field starts with a varuint where `low 4 bits = TagType` and the
//! remaining bits (after shifting right by 4) encode the field index. This
//! mirrors rmscene's `tagged_block_common.py` exactly.

use core::fmt;

use crate::ReadError;

/// Type discriminator embedded in the low 4 bits of every tag varuint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TagType {
    /// A CRDT id pair (`part1: u8, part2: varuint`).
    Id = 0xF,
    /// A length-prefixed subblock (`length: u32 LE` followed by `length` bytes).
    Length4 = 0xC,
    /// An 8-byte fixed-size value (double, int64, …).
    Byte8 = 0x8,
    /// A 4-byte fixed-size value (uint32, float32, …).
    Byte4 = 0x4,
    /// A 1-byte fixed-size value (bool, uint8).
    Byte1 = 0x1,
}

impl TagType {
    /// Construct from the raw 4-bit value extracted from a tag varuint.
    pub fn from_raw(v: u8) -> Result<Self, ReadError> {
        match v {
            0xF => Ok(Self::Id),
            0xC => Ok(Self::Length4),
            0x8 => Ok(Self::Byte8),
            0x4 => Ok(Self::Byte4),
            0x1 => Ok(Self::Byte1),
            _ => Err(ReadError::BadTagType(v)),
        }
    }
}

impl fmt::Display for TagType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id => f.write_str("ID"),
            Self::Length4 => f.write_str("Length4"),
            Self::Byte8 => f.write_str("Byte8"),
            Self::Byte4 => f.write_str("Byte4"),
            Self::Byte1 => f.write_str("Byte1"),
        }
    }
}

/// A CRDT id pair — used both for "stable identity of a value" and for
/// Lamport-clock-style timestamps on LWW values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CrdtId {
    /// Author byte (looked up via `AuthorIdsBlock`). Typically `0` for "root"
    /// items or `1` for "this device wrote me".
    pub part1: u8,
    /// Monotonically-increasing per-author clock value, encoded as a varuint.
    pub part2: u64,
}

impl CrdtId {
    /// Convenience constructor.
    #[must_use]
    pub const fn new(part1: u8, part2: u64) -> Self {
        Self { part1, part2 }
    }
}

/// Last-write-wins wrapper: any mutation must also bump the `timestamp` so the
/// CRDT merge resolves the new value as "newer".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LwwValue<T> {
    /// Lamport-style timestamp.
    pub timestamp: CrdtId,
    /// The actual value.
    pub value: T,
}

/// Cursor-style reader over a byte slice with tagged-field helpers.
#[derive(Debug)]
pub struct TaggedReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> TaggedReader<'a> {
    /// Build a new reader positioned at the start of `bytes`.
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    /// Current read offset within the input slice.
    #[must_use]
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Bytes still available to read.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    /// Consume the rest of the slice and return it. Useful when we want to
    /// preserve unparsed tail bytes verbatim.
    pub fn consume_remaining(&mut self) -> &'a [u8] {
        let out = &self.bytes[self.pos..];
        self.pos = self.bytes.len();
        out
    }

    /// Peek at the next 1-5 byte varuint *without* advancing the cursor —
    /// useful for "is there an optional field with index X next?".
    pub fn peek_tag(&self) -> Result<(u64, TagType), ReadError> {
        let mut tmp = TaggedReader { bytes: self.bytes, pos: self.pos };
        tmp.read_tag_raw()
    }

    /// Read the next varuint (Protobuf-style: 7 bits + continuation bit, LE).
    pub fn read_varuint(&mut self) -> Result<u64, ReadError> {
        let mut result: u64 = 0;
        let mut shift: u32 = 0;
        loop {
            if self.pos >= self.bytes.len() {
                return Err(ReadError::Truncated { at: self.pos });
            }
            let byte = self.bytes[self.pos];
            self.pos += 1;
            if shift >= 64 {
                return Err(ReadError::VaruintOverflow);
            }
            result |= u64::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                return Ok(result);
            }
            shift += 7;
        }
    }

    /// Read a tag varuint and split it into (field_index, tag_type).
    fn read_tag_raw(&mut self) -> Result<(u64, TagType), ReadError> {
        let raw = self.read_varuint()?;
        #[allow(clippy::cast_possible_truncation)]
        let tag = TagType::from_raw((raw & 0xF) as u8)?;
        let index = raw >> 4;
        Ok((index, tag))
    }

    /// Read a tag and require it to match the expected index and type. On
    /// mismatch, the cursor is rewound to its pre-call position so callers can
    /// retry as an optional field.
    pub fn read_tag(&mut self, expected_index: u64, expected_type: TagType) -> Result<(), ReadError> {
        let saved = self.pos;
        let (index, tag) = self.read_tag_raw()?;
        if index != expected_index || tag != expected_type {
            self.pos = saved;
            return Err(ReadError::UnexpectedTag {
                expected_index,
                expected_type,
                got_index: index,
                got_type: tag,
            });
        }
        Ok(())
    }

    /// Read `n` bytes, advancing the cursor.
    pub fn read_bytes(&mut self, n: usize) -> Result<&'a [u8], ReadError> {
        if self.bytes.len() - self.pos < n {
            return Err(ReadError::Truncated { at: self.pos });
        }
        let out = &self.bytes[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    /// Read a `u8`.
    pub fn read_u8(&mut self) -> Result<u8, ReadError> {
        Ok(self.read_bytes(1)?[0])
    }

    /// Read a little-endian `u32`.
    pub fn read_u32_le(&mut self) -> Result<u32, ReadError> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Read a `CrdtId`: `part1: u8` then `part2: varuint`.
    pub fn read_crdt_id(&mut self) -> Result<CrdtId, ReadError> {
        let part1 = self.read_u8()?;
        let part2 = self.read_varuint()?;
        Ok(CrdtId { part1, part2 })
    }

    /// Read a tagged CRDT id (`tag(index, ID) + CrdtId`).
    pub fn read_id(&mut self, index: u64) -> Result<CrdtId, ReadError> {
        self.read_tag(index, TagType::Id)?;
        self.read_crdt_id()
    }

    /// Enter a subblock: read `tag(index, Length4)` + `u32 length`, then return
    /// the inner byte slice for the caller to drive a nested reader.
    pub fn read_subblock(&mut self, index: u64) -> Result<&'a [u8], ReadError> {
        self.read_tag(index, TagType::Length4)?;
        let length = self.read_u32_le()? as usize;
        if self.bytes.len() - self.pos < length {
            return Err(ReadError::Truncated { at: self.pos });
        }
        let out = &self.bytes[self.pos..self.pos + length];
        self.pos += length;
        Ok(out)
    }

    /// Read a string subblock: `tag(index, Length4)` + `u32 length` of subblock,
    /// then inside: `varuint string_length` + `bool is_ascii=1` + UTF-8 bytes.
    pub fn read_string(&mut self, index: u64) -> Result<String, ReadError> {
        let sub = self.read_subblock(index)?;
        let mut inner = TaggedReader::new(sub);
        let str_len = inner.read_varuint()? as usize;
        let is_ascii = inner.read_u8()?;
        if is_ascii != 1 {
            return Err(ReadError::UnexpectedStringFlag(is_ascii));
        }
        let bytes = inner.read_bytes(str_len)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| ReadError::InvalidUtf8 { at: self.pos })
    }

    /// Read a LWW string at the given tag index.
    pub fn read_lww_string(&mut self, index: u64) -> Result<LwwValue<String>, ReadError> {
        let sub = self.read_subblock(index)?;
        let mut inner = TaggedReader::new(sub);
        let timestamp = inner.read_id(1)?;
        let value = inner.read_string(2)?;
        Ok(LwwValue { timestamp, value })
    }

    /// Read a tagged `u32` (`tag(index, Byte4)` + little-endian uint32).
    pub fn read_int(&mut self, index: u64) -> Result<u32, ReadError> {
        self.read_tag(index, TagType::Byte4)?;
        self.read_u32_le()
    }

    /// Read a tagged bool (`tag(index, Byte1)` + single byte).
    pub fn read_bool(&mut self, index: u64) -> Result<bool, ReadError> {
        self.read_tag(index, TagType::Byte1)?;
        Ok(self.read_u8()? != 0)
    }

    /// Read a LWW bool at the given tag index.
    pub fn read_lww_bool(&mut self, index: u64) -> Result<LwwValue<bool>, ReadError> {
        let sub = self.read_subblock(index)?;
        let mut inner = TaggedReader::new(sub);
        let timestamp = inner.read_id(1)?;
        inner.read_tag(2, TagType::Byte1)?;
        let value = inner.read_u8()? != 0;
        Ok(LwwValue { timestamp, value })
    }
}

/// Builder-style writer that accumulates tagged-field bytes into a `Vec<u8>`.
#[derive(Debug, Default)]
pub struct TaggedWriter {
    out: Vec<u8>,
}

impl TaggedWriter {
    /// New empty writer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Consume the writer and return the accumulated bytes.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.out
    }

    /// Borrowed view of the bytes written so far.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.out
    }

    /// Write a varuint (Protobuf-style).
    pub fn write_varuint(&mut self, mut value: u64) {
        loop {
            let to_write = (value & 0x7F) as u8;
            value >>= 7;
            if value == 0 {
                self.out.push(to_write);
                return;
            }
            self.out.push(to_write | 0x80);
        }
    }

    /// Write a tag: low 4 bits = `tag_type`, upper bits = `field_index`.
    pub fn write_tag(&mut self, index: u64, tag_type: TagType) {
        let raw = (index << 4) | u64::from(tag_type as u8);
        self.write_varuint(raw);
    }

    /// Write a CRDT id (`part1: u8` + `part2: varuint`).
    pub fn write_crdt_id(&mut self, id: CrdtId) {
        self.out.push(id.part1);
        self.write_varuint(id.part2);
    }

    /// Write a tagged CRDT id.
    pub fn write_id(&mut self, index: u64, id: CrdtId) {
        self.write_tag(index, TagType::Id);
        self.write_crdt_id(id);
    }

    /// Append raw bytes verbatim (e.g., the preserved tail of a partially-parsed block).
    pub fn write_raw(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
    }

    /// Write a subblock at the given index. The closure populates the inner
    /// bytes, then the wrapper handles the tag + length prefix.
    pub fn write_subblock(&mut self, index: u64, build: impl FnOnce(&mut TaggedWriter)) {
        let mut inner = TaggedWriter::new();
        build(&mut inner);
        let inner_bytes = inner.into_bytes();
        let len = u32::try_from(inner_bytes.len()).expect("subblock fits in u32");
        self.write_tag(index, TagType::Length4);
        self.out.extend_from_slice(&len.to_le_bytes());
        self.out.extend_from_slice(&inner_bytes);
    }

    /// Write a UTF-8 string subblock at the given index.
    pub fn write_string(&mut self, index: u64, value: &str) {
        self.write_subblock(index, |w| {
            #[allow(clippy::cast_possible_truncation)]
            w.write_varuint(value.len() as u64);
            w.out.push(1); // is_ascii flag (always 1 per rmscene)
            w.out.extend_from_slice(value.as_bytes());
        });
    }

    /// Write a tagged `u32` (`tag(index, Byte4)` + little-endian uint32).
    pub fn write_int(&mut self, index: u64, value: u32) {
        self.write_tag(index, TagType::Byte4);
        self.out.extend_from_slice(&value.to_le_bytes());
    }

    /// Write a tagged bool (`tag(index, Byte1)` + single byte).
    pub fn write_bool(&mut self, index: u64, value: bool) {
        self.write_tag(index, TagType::Byte1);
        self.out.push(u8::from(value));
    }

    /// Write a LWW string at the given tag index.
    pub fn write_lww_string(&mut self, index: u64, lww: &LwwValue<String>) {
        self.write_subblock(index, |w| {
            w.write_id(1, lww.timestamp);
            w.write_string(2, &lww.value);
        });
    }

    /// Write a LWW bool at the given tag index.
    pub fn write_lww_bool(&mut self, index: u64, lww: &LwwValue<bool>) {
        self.write_subblock(index, |w| {
            w.write_id(1, lww.timestamp);
            w.write_tag(2, TagType::Byte1);
            w.out.push(u8::from(lww.value));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{CrdtId, LwwValue, TagType, TaggedReader, TaggedWriter};

    #[test]
    fn varuint_round_trip() {
        for &v in &[0u64, 1, 0x7F, 0x80, 0x3FFF, 0x4000, 0xFFFF_FFFF, u64::MAX] {
            let mut w = TaggedWriter::new();
            w.write_varuint(v);
            let bytes = w.into_bytes();
            let mut r = TaggedReader::new(&bytes);
            assert_eq!(r.read_varuint().unwrap(), v, "round-trip failed for {v}");
            assert_eq!(r.remaining(), 0, "should consume all bytes for {v}");
        }
    }

    #[test]
    fn tag_round_trip() {
        let cases = [
            (0u64, TagType::Byte1),
            (1, TagType::Id),
            (2, TagType::Length4),
            (15, TagType::Byte4),
            (255, TagType::Byte8),
        ];
        for &(idx, tt) in &cases {
            let mut w = TaggedWriter::new();
            w.write_tag(idx, tt);
            let bytes = w.into_bytes();
            let mut r = TaggedReader::new(&bytes);
            r.read_tag(idx, tt).unwrap_or_else(|_| panic!("mismatch for tag({idx}, {tt:?})"));
        }
    }

    #[test]
    fn crdt_id_round_trip() {
        let id = CrdtId { part1: 1, part2: 42 };
        let mut w = TaggedWriter::new();
        w.write_id(3, id);
        let bytes = w.into_bytes();
        let mut r = TaggedReader::new(&bytes);
        assert_eq!(r.read_id(3).unwrap(), id);
    }

    #[test]
    fn lww_string_round_trip() {
        let lww = LwwValue {
            timestamp: CrdtId { part1: 1, part2: 20 },
            value: "Bottom".to_string(),
        };
        let mut w = TaggedWriter::new();
        w.write_lww_string(2, &lww);
        let bytes = w.into_bytes();
        let mut r = TaggedReader::new(&bytes);
        assert_eq!(r.read_lww_string(2).unwrap(), lww);
    }

    #[test]
    fn lww_bool_round_trip() {
        for value in [false, true] {
            let lww = LwwValue {
                timestamp: CrdtId { part1: 1, part2: 7 },
                value,
            };
            let mut w = TaggedWriter::new();
            w.write_lww_bool(3, &lww);
            let bytes = w.into_bytes();
            let mut r = TaggedReader::new(&bytes);
            assert_eq!(r.read_lww_bool(3).unwrap(), lww);
        }
    }

    #[test]
    fn unicode_string_round_trip() {
        // Even though rmscene calls the format "ascii", utf-8 bytes round-trip
        // as long as the byte length matches what was declared.
        let lww = LwwValue {
            timestamp: CrdtId { part1: 0, part2: 0 },
            value: "café — Stage1 → 一".to_string(),
        };
        let mut w = TaggedWriter::new();
        w.write_lww_string(2, &lww);
        let bytes = w.into_bytes();
        let mut r = TaggedReader::new(&bytes);
        let read = r.read_lww_string(2).unwrap();
        assert_eq!(read, lww);
    }
}
