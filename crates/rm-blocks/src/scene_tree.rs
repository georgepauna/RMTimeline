//! `SceneTreeBlock` (block type `0x01`) — declares a tree node's existence under
//! a parent. Always accompanied by a `TreeNodeBlock` (the group definition) and
//! a `SceneGroupItemBlock` (which places the node as a child of its parent).
//!
//! When the chapter editor creates a new stage layer, it emits one of each.

use crate::tagged::{CrdtId, TaggedReader, TaggedWriter};
use crate::{Block, OpaqueBlock, ReadError};

/// Block type byte for `SceneTreeBlock`.
pub const BLOCK_TYPE_SCENE_TREE: u8 = 0x01;

/// Deep-parsed `SceneTreeBlock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneTreeBlock {
    /// Reserved byte from the block header.
    pub reserved: u8,
    /// `min_version` from the block header.
    pub min_version: u8,
    /// `current_version` from the block header.
    pub current_version: u8,
    /// Per rmscene this serves as the "Id" used by SceneTree.NodeMap. In
    /// practice it equals the node_id of the `TreeNodeBlock` that defines this
    /// node's group.
    pub tree_id: CrdtId,
    /// Per rmscene this is often `CrdtId(0, 0)`. Purpose unclear; preserved
    /// verbatim.
    pub node_id: CrdtId,
    /// Always `true` in observed files; meaning unclear.
    pub is_update: bool,
    /// CRDT id of the parent tree node (root = `CrdtId(0, 1)`).
    pub parent_id: CrdtId,
}

impl SceneTreeBlock {
    /// Parse a `SceneTreeBlock` from an `OpaqueBlock`.
    pub fn parse(opaque: &OpaqueBlock) -> Result<Self, ReadError> {
        if opaque.block_type != BLOCK_TYPE_SCENE_TREE {
            return Err(ReadError::UnexpectedTag {
                expected_index: u64::from(BLOCK_TYPE_SCENE_TREE),
                expected_type: crate::tagged::TagType::Length4,
                got_index: u64::from(opaque.block_type),
                got_type: crate::tagged::TagType::Length4,
            });
        }
        let mut r = TaggedReader::new(&opaque.payload);
        let tree_id = r.read_id(1)?;
        let node_id = r.read_id(2)?;
        let is_update = r.read_bool(3)?;
        let sub = r.read_subblock(4)?;
        let mut inner = TaggedReader::new(sub);
        let parent_id = inner.read_id(1)?;
        Ok(Self {
            reserved: opaque.reserved,
            min_version: opaque.min_version,
            current_version: opaque.current_version,
            tree_id,
            node_id,
            is_update,
            parent_id,
        })
    }

    /// Convenience: parse if this is a SceneTreeBlock, else `None`.
    pub fn from_block(block: &Block) -> Option<Result<Self, ReadError>> {
        let Block::Opaque(o) = block;
        if o.block_type != BLOCK_TYPE_SCENE_TREE {
            return None;
        }
        Some(Self::parse(o))
    }

    /// Serialise back to an `OpaqueBlock`.
    #[must_use]
    pub fn to_opaque(&self) -> OpaqueBlock {
        let mut w = TaggedWriter::new();
        w.write_id(1, self.tree_id);
        w.write_id(2, self.node_id);
        w.write_bool(3, self.is_update);
        w.write_subblock(4, |sub| {
            sub.write_id(1, self.parent_id);
        });
        OpaqueBlock {
            reserved: self.reserved,
            min_version: self.min_version,
            current_version: self.current_version,
            block_type: BLOCK_TYPE_SCENE_TREE,
            payload: w.into_bytes(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SceneTreeBlock, BLOCK_TYPE_SCENE_TREE};
    use crate::tagged::CrdtId;
    use crate::OpaqueBlock;

    #[test]
    fn round_trip() {
        let block = SceneTreeBlock {
            reserved: 0,
            min_version: 1,
            current_version: 1,
            tree_id: CrdtId::new(0, 11),
            node_id: CrdtId::new(0, 0),
            is_update: true,
            parent_id: CrdtId::new(0, 1),
        };
        let opaque = block.to_opaque();
        assert_eq!(opaque.block_type, BLOCK_TYPE_SCENE_TREE);
        let reparsed = SceneTreeBlock::parse(&opaque).unwrap();
        assert_eq!(reparsed, block);
    }

    #[test]
    fn from_block_rejects_other_types() {
        let other = OpaqueBlock {
            reserved: 0,
            min_version: 1,
            current_version: 1,
            block_type: 0x02,
            payload: vec![],
        };
        assert!(SceneTreeBlock::from_block(&crate::Block::Opaque(other)).is_none());
    }
}
