//! `SceneGroupItemBlock` (block type `0x04`) — places a tree node as a child of
//! another tree node within the latter's CRDT sequence. Together with
//! `SceneTreeBlock` and `TreeNodeBlock` this is one of the three blocks the
//! chapter editor creates per new stage layer (to register the layer as a
//! child of the page's root group).
//!
//! Wire format mirrors `SceneLineItemBlock` except the value subblock at tag 6
//! contains `uint8 item_type = 0x02` followed by `read_id(2)` — the CRDT id of
//! the child being placed.

use crate::tagged::{CrdtId, TaggedReader, TaggedWriter};
use crate::{Block, OpaqueBlock, ReadError};

/// Block type byte for `SceneGroupItemBlock`.
pub const BLOCK_TYPE_SCENE_GROUP_ITEM: u8 = 0x04;

/// `ITEM_TYPE` byte inside the value subblock for a group item.
const ITEM_TYPE_GROUP: u8 = 0x02;

/// Deep-parsed `SceneGroupItemBlock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneGroupItemBlock {
    /// Reserved byte from the block header.
    pub reserved: u8,
    /// `min_version` from the block header.
    pub min_version: u8,
    /// `current_version` from the block header.
    pub current_version: u8,
    /// CRDT id of the parent tree node into whose sequence we're placing the child.
    pub parent_id: CrdtId,
    /// This sequence item's own identity.
    pub item_id: CrdtId,
    /// CRDT predecessor in the parent's child sequence.
    pub left_id: CrdtId,
    /// CRDT successor in the parent's child sequence.
    pub right_id: CrdtId,
    /// Tombstone marker — see `SceneLineItemBlock::deleted_length`.
    pub deleted_length: u32,
    /// The child node's CRDT id (i.e. the `tree_id` of the `SceneTreeBlock` we
    /// declared for it, which is also the `node_id` on its `TreeNodeBlock`).
    /// `None` if this group item is tombstoned (no value subblock present).
    pub value: Option<CrdtId>,
    /// Any bytes that came after the known value subblock fields. Preserved verbatim.
    pub extra_value_data: Vec<u8>,
}

impl SceneGroupItemBlock {
    /// Parse a `SceneGroupItemBlock` from an `OpaqueBlock`.
    pub fn parse(opaque: &OpaqueBlock) -> Result<Self, ReadError> {
        if opaque.block_type != BLOCK_TYPE_SCENE_GROUP_ITEM {
            return Err(ReadError::UnexpectedTag {
                expected_index: u64::from(BLOCK_TYPE_SCENE_GROUP_ITEM),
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

        let (value, extra_value_data) = if r.remaining() == 0 {
            (None, Vec::new())
        } else {
            let sub_bytes = r.read_subblock(6)?;
            let mut inner = TaggedReader::new(sub_bytes);
            let item_type = inner.read_u8()?;
            if item_type != ITEM_TYPE_GROUP {
                return Err(ReadError::UnexpectedTag {
                    expected_index: u64::from(ITEM_TYPE_GROUP),
                    expected_type: crate::tagged::TagType::Byte1,
                    got_index: u64::from(item_type),
                    got_type: crate::tagged::TagType::Byte1,
                });
            }
            let value = inner.read_id(2)?;
            let extras = inner.consume_remaining().to_vec();
            (Some(value), extras)
        };

        Ok(Self {
            reserved: opaque.reserved,
            min_version: opaque.min_version,
            current_version: opaque.current_version,
            parent_id,
            item_id,
            left_id,
            right_id,
            deleted_length,
            value,
            extra_value_data,
        })
    }

    /// Convenience: parse if this is a SceneGroupItemBlock, else `None`.
    pub fn from_block(block: &Block) -> Option<Result<Self, ReadError>> {
        let Block::Opaque(o) = block;
        if o.block_type != BLOCK_TYPE_SCENE_GROUP_ITEM {
            return None;
        }
        Some(Self::parse(o))
    }

    /// `true` if this group-item is a CRDT tombstone (`deleted_length > 0` or
    /// the value subblock is absent).
    #[must_use]
    pub fn is_tombstoned(&self) -> bool {
        self.deleted_length != 0 || self.value.is_none()
    }

    /// Serialise back to an `OpaqueBlock`.
    #[must_use]
    pub fn to_opaque(&self) -> OpaqueBlock {
        let mut w = TaggedWriter::new();
        w.write_id(1, self.parent_id);
        w.write_id(2, self.item_id);
        w.write_id(3, self.left_id);
        w.write_id(4, self.right_id);
        w.write_int(5, self.deleted_length);
        if let Some(value) = self.value {
            let extras = self.extra_value_data.clone();
            w.write_subblock(6, |sub| {
                sub.write_raw(&[ITEM_TYPE_GROUP]);
                sub.write_id(2, value);
                sub.write_raw(&extras);
            });
        }
        OpaqueBlock {
            reserved: self.reserved,
            min_version: self.min_version,
            current_version: self.current_version,
            block_type: BLOCK_TYPE_SCENE_GROUP_ITEM,
            payload: w.into_bytes(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SceneGroupItemBlock;
    use crate::tagged::CrdtId;
    use crate::{Block, OpaqueBlock};

    fn synthetic(parent: CrdtId, item: CrdtId, left: CrdtId, value: Option<CrdtId>) -> SceneGroupItemBlock {
        SceneGroupItemBlock {
            reserved: 0,
            min_version: 1,
            current_version: 1,
            parent_id: parent,
            item_id: item,
            left_id: left,
            right_id: CrdtId::new(0, 0),
            deleted_length: 0,
            value,
            extra_value_data: Vec::new(),
        }
    }

    #[test]
    fn round_trip_with_value() {
        let block = synthetic(
            CrdtId::new(0, 1),
            CrdtId::new(0, 13),
            CrdtId::new(0, 0),
            Some(CrdtId::new(0, 11)),
        );
        let opaque = block.to_opaque();
        let reparsed = SceneGroupItemBlock::parse(&opaque).unwrap();
        assert_eq!(reparsed, block);
    }

    #[test]
    fn round_trip_tombstone() {
        let mut block = synthetic(CrdtId::new(0, 1), CrdtId::new(0, 13), CrdtId::new(0, 0), None);
        block.deleted_length = 6;
        let opaque = block.to_opaque();
        let reparsed = SceneGroupItemBlock::parse(&opaque).unwrap();
        assert_eq!(reparsed, block);
    }

    #[test]
    fn from_block_rejects_other_types() {
        let other = Block::Opaque(OpaqueBlock {
            reserved: 0,
            min_version: 1,
            current_version: 1,
            block_type: 0x02,
            payload: vec![],
        });
        assert!(SceneGroupItemBlock::from_block(&other).is_none());
    }
}
