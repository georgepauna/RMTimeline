//! Deep-parsed form of a `TreeNodeBlock` (block type `0x02`) — the structure
//! that holds a layer's name and visibility flag.
//!
//! Storage in the file stays as `Block::Opaque` by default; callers convert to
//! `TreeNodeBlock` only when they want to inspect or mutate one, then convert
//! back to opaque bytes when writing. This keeps unmodified blocks
//! byte-identical on round-trip while still letting us edit the fields we care
//! about.

use crate::tagged::{CrdtId, LwwValue, TaggedReader, TaggedWriter};
use crate::{Block, BLOCK_TYPE_TREE_NODE, OpaqueBlock, ReadError};

/// Deep-parsed `TreeNodeBlock` payload.
///
/// Only the fields RMTimeline needs to mutate are surfaced. Anchor fields
/// (tags 7–10) and any future additions are preserved verbatim in `tail`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNodeBlock {
    /// The byte at header offset 4. Always `0x00` in observed files; preserved
    /// so a round-trip via `to_opaque` matches the original header.
    pub reserved: u8,
    /// `min_version` from the block header.
    pub min_version: u8,
    /// `current_version` from the block header.
    pub current_version: u8,
    /// Stable identifier for this group within the scene tree.
    pub node_id: CrdtId,
    /// Layer label (what xochitl shows in its layer panel).
    pub label: LwwValue<String>,
    /// Visibility — `true` means the layer's strokes are drawn.
    pub visible: LwwValue<bool>,
    /// Any payload bytes after the three known fields (anchor stuff at tags
    /// 7–10, future format additions, …). Preserved verbatim.
    pub tail: Vec<u8>,
}

impl TreeNodeBlock {
    /// Parse a `TreeNodeBlock` from an `OpaqueBlock`. Returns an error if the
    /// opaque block isn't `block_type == 0x02` or its payload doesn't match the
    /// expected tagged-field layout.
    pub fn parse(opaque: &OpaqueBlock) -> Result<Self, ReadError> {
        if opaque.block_type != BLOCK_TYPE_TREE_NODE {
            return Err(ReadError::UnexpectedTag {
                expected_index: u64::from(BLOCK_TYPE_TREE_NODE),
                expected_type: crate::tagged::TagType::Length4,
                got_index: u64::from(opaque.block_type),
                got_type: crate::tagged::TagType::Length4,
            });
        }
        let mut r = TaggedReader::new(&opaque.payload);
        let node_id = r.read_id(1)?;
        let label = r.read_lww_string(2)?;
        let visible = r.read_lww_bool(3)?;
        let tail = r.consume_remaining().to_vec();
        Ok(Self {
            reserved: opaque.reserved,
            min_version: opaque.min_version,
            current_version: opaque.current_version,
            node_id,
            label,
            visible,
            tail,
        })
    }

    /// Convenience for the common case of "given a `Block`, give me a
    /// `TreeNodeBlock` if it's the right kind". Returns `None` for non-tree-node
    /// blocks; returns the parse error for malformed ones.
    pub fn from_block(block: &Block) -> Option<Result<Self, ReadError>> {
        let Block::Opaque(o) = block;
        if o.block_type != BLOCK_TYPE_TREE_NODE {
            return None;
        }
        Some(Self::parse(o))
    }

    /// Serialise back to an `OpaqueBlock` ready for `RmFile::write`. The block
    /// header bytes (reserved, min/current_version, block_type) are restored.
    #[must_use]
    pub fn to_opaque(&self) -> OpaqueBlock {
        let mut w = TaggedWriter::new();
        w.write_id(1, self.node_id);
        w.write_lww_string(2, &self.label);
        w.write_lww_bool(3, &self.visible);
        w.write_raw(&self.tail);
        OpaqueBlock {
            reserved: self.reserved,
            min_version: self.min_version,
            current_version: self.current_version,
            block_type: BLOCK_TYPE_TREE_NODE,
            payload: w.into_bytes(),
        }
    }

    /// Bump the label's LWW timestamp by `n` (default for callers wanting a
    /// "make this write win" helper). Returns a new `CrdtId` without mutating
    /// `self`; callers assign it.
    #[must_use]
    pub fn bumped_label_timestamp(&self, n: u64) -> CrdtId {
        bump(self.label.timestamp, n)
    }

    /// Bump the visibility's LWW timestamp by `n`. See [`bumped_label_timestamp`].
    #[must_use]
    pub fn bumped_visible_timestamp(&self, n: u64) -> CrdtId {
        bump(self.visible.timestamp, n)
    }
}

fn bump(ts: CrdtId, by: u64) -> CrdtId {
    CrdtId {
        part1: if ts.part1 == 0 { 1 } else { ts.part1 },
        part2: ts.part2 + by,
    }
}

#[cfg(test)]
mod tests {
    use super::TreeNodeBlock;
    use crate::tagged::{CrdtId, LwwValue, TaggedWriter};
    use crate::{Block, OpaqueBlock, BLOCK_TYPE_TREE_NODE};

    fn synthetic_tree_node(label_value: &str, label_ts: (u8, u64), visible: bool) -> OpaqueBlock {
        let mut w = TaggedWriter::new();
        w.write_id(1, CrdtId::new(0, 11));
        w.write_lww_string(
            2,
            &LwwValue {
                timestamp: CrdtId::new(label_ts.0, label_ts.1),
                value: label_value.to_string(),
            },
        );
        w.write_lww_bool(
            3,
            &LwwValue {
                timestamp: CrdtId::new(0, 0),
                value: visible,
            },
        );
        OpaqueBlock {
            reserved: 0,
            min_version: 1,
            current_version: 1,
            block_type: BLOCK_TYPE_TREE_NODE,
            payload: w.into_bytes(),
        }
    }

    #[test]
    fn parse_synthetic() {
        let opaque = synthetic_tree_node("Bottom", (1, 20), true);
        let tn = TreeNodeBlock::parse(&opaque).expect("parse");
        assert_eq!(tn.node_id, CrdtId::new(0, 11));
        assert_eq!(tn.label.value, "Bottom");
        assert_eq!(tn.label.timestamp, CrdtId::new(1, 20));
        assert!(tn.visible.value);
    }

    #[test]
    fn round_trip_synthetic() {
        let original = synthetic_tree_node("Top", (1, 21), true);
        let tn = TreeNodeBlock::parse(&original).unwrap();
        let rebuilt = tn.to_opaque();
        assert_eq!(rebuilt, original);
    }

    #[test]
    fn modify_label_and_visibility() {
        let original = synthetic_tree_node("Top", (1, 21), true);
        let mut tn = TreeNodeBlock::parse(&original).unwrap();

        let new_label_ts = tn.bumped_label_timestamp(100);
        let new_visible_ts = tn.bumped_visible_timestamp(100);
        tn.label = LwwValue {
            timestamp: new_label_ts,
            value: "RMT-Stage2-HIDDEN".to_string(),
        };
        tn.visible = LwwValue {
            timestamp: new_visible_ts,
            value: false,
        };

        let new_opaque = tn.to_opaque();
        // Round-trip through parse again to confirm the bytes parse cleanly.
        let reparsed = TreeNodeBlock::parse(&new_opaque).unwrap();
        assert_eq!(reparsed.label.value, "RMT-Stage2-HIDDEN");
        assert_eq!(reparsed.label.timestamp, CrdtId::new(1, 121));
        assert!(!reparsed.visible.value);
        assert_eq!(reparsed.visible.timestamp, CrdtId::new(1, 100));
    }

    #[test]
    fn from_block_returns_none_for_other_types() {
        let other = Block::Opaque(OpaqueBlock {
            reserved: 0,
            min_version: 1,
            current_version: 1,
            block_type: 0x09, // AuthorIdsBlock
            payload: vec![],
        });
        assert!(TreeNodeBlock::from_block(&other).is_none());
    }

    #[test]
    fn from_block_returns_some_for_tree_node() {
        let opaque = synthetic_tree_node("X", (1, 1), true);
        let block = Block::Opaque(opaque);
        let result = TreeNodeBlock::from_block(&block).expect("is tree node");
        let tn = result.expect("parses");
        assert_eq!(tn.label.value, "X");
    }

    #[test]
    fn tail_preserves_unknown_bytes() {
        // Synthetic block where, after the 3 known fields, an extra anchor-ish
        // section is appended. We don't parse it but must preserve it.
        let mut opaque = synthetic_tree_node("WithTail", (1, 5), true);
        let extra = [0xAA, 0xBB, 0xCC, 0xDD];
        opaque.payload.extend_from_slice(&extra);

        let tn = TreeNodeBlock::parse(&opaque).unwrap();
        assert_eq!(tn.tail, extra);
        let rebuilt = tn.to_opaque();
        assert_eq!(rebuilt.payload, opaque.payload);
    }
}
