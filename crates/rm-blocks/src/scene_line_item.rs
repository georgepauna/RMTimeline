//! Deep-parsed form of `SceneLineItemBlock` (block type `0x05`) — a single
//! drawn stroke and its CRDT identity.
//!
//! We do *not* model the stroke's interior (points, color, pen, color_rgba):
//! the chapter-editor flow only needs the CRDT header fields. Specifically:
//!
//! - `parent_id` — which layer (TreeNodeBlock) this stroke is under. We
//!   mutate this when reassigning strokes between stage layers.
//! - `item_id` — stable identity for sorting strokes in chronological order
//!   (file order matches creation order for single-author pages).
//! - `left_id` / `right_id` — CRDT sibling links. Need updating when a stroke
//!   moves to a new parent (handled by the chapter-editor logic, not here).
//! - `deleted_length` — `> 0` for tombstoned (erased) strokes; we preserve
//!   these verbatim since they still matter for CRDT merge.
//!
//! The optional value subblock at tag 6 (containing the `Line` itself) is
//! captured as `value_tail` raw bytes and round-tripped untouched.

use crate::tagged::{CrdtId, TagType, TaggedReader, TaggedWriter};
use crate::{Block, BLOCK_TYPE_SCENE_LINE_ITEM, OpaqueBlock, ReadError};

/// Deep-parsed CRDT header of a `SceneLineItemBlock`, with the stroke's
/// value subblock preserved verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneLineItemBlock {
    /// Reserved byte from the block header. Always `0x00` in observed files.
    pub reserved: u8,
    /// `min_version` from the block header.
    pub min_version: u8,
    /// `current_version` from the block header — also signals whether the
    /// stroke uses Line v1 (24-byte points) or Line v2 (14-byte points).
    pub current_version: u8,
    /// CRDT id of the parent group (a `TreeNodeBlock`). Mutate this to move
    /// the stroke to a different layer.
    pub parent_id: CrdtId,
    /// CRDT id of this item.
    pub item_id: CrdtId,
    /// CRDT predecessor in the parent's child sequence (`(0, 0)` if first).
    pub left_id: CrdtId,
    /// CRDT successor in the parent's child sequence (`(0, 0)` if last).
    pub right_id: CrdtId,
    /// `> 0` if the stroke has been erased. We preserve tombstones verbatim.
    pub deleted_length: u32,
    /// The remaining payload (the optional value subblock containing the
    /// `Line` itself, plus any trailing bytes). Round-tripped verbatim.
    pub value_tail: Vec<u8>,
}

impl SceneLineItemBlock {
    /// Parse a `SceneLineItemBlock` from an `OpaqueBlock`.
    pub fn parse(opaque: &OpaqueBlock) -> Result<Self, ReadError> {
        if opaque.block_type != BLOCK_TYPE_SCENE_LINE_ITEM {
            return Err(ReadError::UnexpectedTag {
                expected_index: u64::from(BLOCK_TYPE_SCENE_LINE_ITEM),
                expected_type: crate::tagged::TagType::Length4,
                got_index: u64::from(opaque.block_type),
                got_type: crate::tagged::TagType::Length4,
            });
        }
        let mut r = TaggedReader::new(&opaque.payload);
        let parent_id = r.read_id(1)?;
        let item_id = r.read_id(2)?;
        let left_id = r.read_id(3)?;
        let right_id = r.read_id(4)?;
        let deleted_length = r.read_int(5)?;
        let value_tail = r.consume_remaining().to_vec();
        Ok(Self {
            reserved: opaque.reserved,
            min_version: opaque.min_version,
            current_version: opaque.current_version,
            parent_id,
            item_id,
            left_id,
            right_id,
            deleted_length,
            value_tail,
        })
    }

    /// Convenience for "given a `Block`, give me a `SceneLineItemBlock` if it's
    /// one". Returns `None` for non-line-item blocks; the parse error if the
    /// block is the right type but malformed.
    pub fn from_block(block: &Block) -> Option<Result<Self, ReadError>> {
        let Block::Opaque(o) = block;
        if o.block_type != BLOCK_TYPE_SCENE_LINE_ITEM {
            return None;
        }
        Some(Self::parse(o))
    }

    /// Serialise back to an `OpaqueBlock` for `RmFile::write`.
    #[must_use]
    pub fn to_opaque(&self) -> OpaqueBlock {
        let mut w = TaggedWriter::new();
        w.write_id(1, self.parent_id);
        w.write_id(2, self.item_id);
        w.write_id(3, self.left_id);
        w.write_id(4, self.right_id);
        w.write_int(5, self.deleted_length);
        w.write_raw(&self.value_tail);
        OpaqueBlock {
            reserved: self.reserved,
            min_version: self.min_version,
            current_version: self.current_version,
            block_type: BLOCK_TYPE_SCENE_LINE_ITEM,
            payload: w.into_bytes(),
        }
    }

    /// `true` if this stroke has been erased and persists only as a CRDT
    /// tombstone for sync. Callers that count user-visible strokes should
    /// skip these.
    #[must_use]
    pub fn is_tombstoned(&self) -> bool {
        self.deleted_length != 0
    }

    /// Parse the value subblock — the actual stroke geometry (points, color,
    /// tool, etc.). Returns `None` for tombstoned strokes or any line with no
    /// value subblock present.
    ///
    /// Supports both `Line v1` (24-byte points, firmware 3.0 only) and
    /// `Line v2` (14-byte quantized points, firmware > 3.0). Dispatch is on
    /// `self.current_version` from the block header.
    pub fn parse_line(&self) -> Result<Option<Line>, ReadError> {
        if self.is_tombstoned() || self.value_tail.is_empty() {
            return Ok(None);
        }
        let mut outer = TaggedReader::new(&self.value_tail);
        let sub_bytes = outer.read_subblock(6)?;
        let mut r = TaggedReader::new(sub_bytes);
        let item_type = r.read_u8()?;
        if item_type != 0x03 {
            // Not a Line value (rmscene's SceneLineItemBlock::ITEM_TYPE is 0x03).
            return Ok(None);
        }
        let tool = r.read_int(1)?;
        let color = r.read_int(2)?;
        r.read_tag(3, TagType::Byte8)?;
        let thickness_scale = read_f64_le(&mut r)?;
        r.read_tag(4, TagType::Byte4)?;
        let starting_length = read_f32_le(&mut r)?;
        let point_bytes = r.read_subblock(5)?;
        let points = parse_points(point_bytes, self.current_version)?;
        // The remainder of the value subblock (`timestamp` CrdtId, optional
        // `move_id`, optional `color_rgba`) is not modelled here; for the
        // chapter editor's visual preview we only need geometry + tool/color.
        Ok(Some(Line {
            tool,
            color,
            thickness_scale,
            starting_length,
            points,
        }))
    }
}

/// One sample from the digitizer along a stroke. Fields are normalised across
/// the two on-disk point encodings:
///
/// - `x`, `y`: float32 page coordinates. **In v6 Line v2 (firmware > 3.0)
///   `x` is centred on the page** — i.e. `x ∈ [-page_width/2, +page_width/2]`.
///   `y` is from the page top.
/// - `speed`, `width`, `direction`, `pressure`: normalised to `f32` regardless
///   of whether the on-disk encoding was uint8/uint16-quantised (v2) or float32
///   (v1). `direction` is in **radians** (0..2π), `pressure` is in **0..1**.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// Page-centred x coordinate in v2; from-left x in v1.
    pub x: f32,
    /// y coordinate from page top.
    pub y: f32,
    /// Stylus speed (units are unclear; v2 is `u16` raw, v1 is `float * 4`).
    pub speed: f32,
    /// Effective stroke width at this point (v2 `u16` raw, v1 `int(round(float * 4))`).
    pub width: f32,
    /// Stylus tilt direction in radians, 0..2π.
    pub direction: f32,
    /// Pen pressure normalised to 0..1.
    pub pressure: f32,
}

/// A drawn stroke — the value carried inside a `SceneLineItemBlock`'s value subblock.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// Pen enum value (rmscene `Pen`). Stable across format versions: `2`=Ballpoint,
    /// `4`=Fineliner, `5`=Highlighter, `6`=Eraser, etc.
    pub tool: u32,
    /// Coarse `PenColor` enum (0=Black, 1=Gray, ..., 9=Highlight, ...). For
    /// rMPP custom colors the real RGBA is in the optional `color_rgba` field,
    /// which we don't yet model.
    pub color: u32,
    /// Per-stroke scalar applied on top of pen width (typically near 1.0).
    pub thickness_scale: f64,
    /// Length-to-this-point at the start of the stroke (rmscene tracks this).
    pub starting_length: f32,
    /// Points in chronological order.
    pub points: Vec<Point>,
}

fn read_f32_le(r: &mut TaggedReader<'_>) -> Result<f32, ReadError> {
    let bytes = r.read_bytes(4)?;
    Ok(f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn read_f64_le(r: &mut TaggedReader<'_>) -> Result<f64, ReadError> {
    let bytes = r.read_bytes(8)?;
    Ok(f64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3],
        bytes[4], bytes[5], bytes[6], bytes[7],
    ]))
}

/// Decode the point-data byte slice into a vector of `Point`s.
fn parse_points(bytes: &[u8], current_version: u8) -> Result<Vec<Point>, ReadError> {
    let point_size = if current_version >= 2 { 14 } else { 24 };
    if bytes.len() % point_size != 0 {
        // Point data not a multiple of point size — file is corrupt for this stroke.
        return Err(ReadError::Truncated { at: bytes.len() });
    }
    let count = bytes.len() / point_size;
    let mut points = Vec::with_capacity(count);
    let mut r = TaggedReader::new(bytes);
    for _ in 0..count {
        let pt = if current_version >= 2 {
            parse_point_v2(&mut r)?
        } else {
            parse_point_v1(&mut r)?
        };
        points.push(pt);
    }
    Ok(points)
}

fn parse_point_v2(r: &mut TaggedReader<'_>) -> Result<Point, ReadError> {
    let x = read_f32_le(r)?;
    let y = read_f32_le(r)?;
    let bytes = r.read_bytes(2)?;
    let speed_q = u16::from_le_bytes([bytes[0], bytes[1]]);
    let bytes = r.read_bytes(2)?;
    let width_q = u16::from_le_bytes([bytes[0], bytes[1]]);
    let direction_q = r.read_u8()?;
    let pressure_q = r.read_u8()?;
    Ok(Point {
        x,
        y,
        speed: f32::from(speed_q),
        width: f32::from(width_q),
        direction: f32::from(direction_q) * (core::f32::consts::TAU / 255.0),
        pressure: f32::from(pressure_q) / 255.0,
    })
}

fn parse_point_v1(r: &mut TaggedReader<'_>) -> Result<Point, ReadError> {
    let x = read_f32_le(r)?;
    let y = read_f32_le(r)?;
    let speed = read_f32_le(r)? * 4.0;
    let direction = read_f32_le(r)?; // already in radians
    let width = read_f32_le(r)? * 4.0;
    let pressure = read_f32_le(r)? * 255.0;
    Ok(Point { x, y, speed, width, direction, pressure })
}

#[cfg(test)]
mod tests {
    use super::SceneLineItemBlock;
    use crate::tagged::{CrdtId, TaggedWriter};
    use crate::{Block, OpaqueBlock, BLOCK_TYPE_SCENE_LINE_ITEM};

    fn synthetic(parent: CrdtId, item: CrdtId, left: CrdtId, right: CrdtId, deleted: u32, tail: &[u8]) -> OpaqueBlock {
        let mut w = TaggedWriter::new();
        w.write_id(1, parent);
        w.write_id(2, item);
        w.write_id(3, left);
        w.write_id(4, right);
        w.write_int(5, deleted);
        w.write_raw(tail);
        OpaqueBlock {
            reserved: 0,
            min_version: 2,
            current_version: 2,
            block_type: BLOCK_TYPE_SCENE_LINE_ITEM,
            payload: w.into_bytes(),
        }
    }

    #[test]
    fn parse_minimal() {
        let opaque = synthetic(
            CrdtId::new(0, 11),
            CrdtId::new(1, 23),
            CrdtId::new(0, 0),
            CrdtId::new(0, 0),
            0,
            &[],
        );
        let line = SceneLineItemBlock::parse(&opaque).expect("parse");
        assert_eq!(line.parent_id, CrdtId::new(0, 11));
        assert_eq!(line.item_id, CrdtId::new(1, 23));
        assert_eq!(line.deleted_length, 0);
        assert!(!line.is_tombstoned());
        assert!(line.value_tail.is_empty());
    }

    #[test]
    fn round_trip_minimal() {
        let opaque = synthetic(
            CrdtId::new(0, 11),
            CrdtId::new(1, 23),
            CrdtId::new(1, 22),
            CrdtId::new(1, 24),
            0,
            &[],
        );
        let line = SceneLineItemBlock::parse(&opaque).unwrap();
        assert_eq!(line.to_opaque(), opaque);
    }

    #[test]
    fn round_trip_with_value_tail() {
        // Value subblock is opaque bytes for us; just verify it round-trips.
        let tail = vec![0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF];
        let opaque = synthetic(
            CrdtId::new(0, 11),
            CrdtId::new(1, 35),
            CrdtId::new(1, 34),
            CrdtId::new(0, 0),
            0,
            &tail,
        );
        let line = SceneLineItemBlock::parse(&opaque).unwrap();
        assert_eq!(line.value_tail, tail);
        assert_eq!(line.to_opaque(), opaque);
    }

    #[test]
    fn tombstone_round_trip() {
        let opaque = synthetic(
            CrdtId::new(1, 16),
            CrdtId::new(1, 29),
            CrdtId::new(0, 0),
            CrdtId::new(0, 0),
            6, // tombstoned
            &[], // no value subblock for tombstones
        );
        let line = SceneLineItemBlock::parse(&opaque).unwrap();
        assert!(line.is_tombstoned());
        assert_eq!(line.deleted_length, 6);
        assert_eq!(line.to_opaque(), opaque);
    }

    #[test]
    fn modify_parent_id_round_trips() {
        let opaque = synthetic(
            CrdtId::new(0, 11),
            CrdtId::new(1, 23),
            CrdtId::new(0, 0),
            CrdtId::new(0, 0),
            0,
            &[0x55, 0x66],
        );
        let mut line = SceneLineItemBlock::parse(&opaque).unwrap();
        line.parent_id = CrdtId::new(1, 16);

        let rebuilt = line.to_opaque();
        let reparsed = SceneLineItemBlock::parse(&rebuilt).unwrap();
        assert_eq!(reparsed.parent_id, CrdtId::new(1, 16));
        // Other fields unchanged.
        assert_eq!(reparsed.item_id, CrdtId::new(1, 23));
        assert_eq!(reparsed.value_tail, vec![0x55, 0x66]);
    }

    #[test]
    fn from_block_returns_none_for_other_types() {
        let other = Block::Opaque(OpaqueBlock {
            reserved: 0,
            min_version: 1,
            current_version: 1,
            block_type: 0x02, // TreeNodeBlock
            payload: vec![],
        });
        assert!(SceneLineItemBlock::from_block(&other).is_none());
    }
}
