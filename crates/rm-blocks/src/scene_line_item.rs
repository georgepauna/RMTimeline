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

use crate::tagged::{CrdtId, TaggedReader, TaggedWriter};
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
