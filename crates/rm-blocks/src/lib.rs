//! Minimal reader/writer for reMarkable `.rm` v6 files.
//!
//! Only deep-parses what the RMTimeline project needs to mutate:
//! - `TreeNodeBlock` — layer label and visibility (not yet implemented)
//! - `SceneLineItemBlock` — parent_id (which layer the stroke is in), item_id (not yet implemented)
//!
//! Every other block is preserved as `OpaqueBlock` — the original payload bytes
//! pass through unchanged. This mirrors rmscene's `UnreadableBlock` design and
//! lets us survive future format additions without losing data on round-trip.
//!
//! ## File layout
//!
//! ```text
//! [43-byte ASCII header: "reMarkable .lines file, version=6          "]
//! [block 0]
//! [block 1]
//! ...
//! ```
//!
//! Each block has an 8-byte header followed by `payload_length` payload bytes:
//!
//! ```text
//! uint32 payload_length   (little-endian — bytes 0..4)
//! uint8  reserved         (byte 4 — always 0x00 in observed files; preserved verbatim)
//! uint8  min_version      (byte 5)
//! uint8  current_version  (byte 6)
//! uint8  block_type       (byte 7)
//! [payload_length bytes of payload]
//! ```

#![doc(html_root_url = "https://docs.rs/rm-blocks/0.1.0")]

pub mod chapter;
pub mod scene_group_item;
pub mod scene_line_item;
pub mod scene_tree;
pub mod tagged;
pub mod tree_node;

pub use chapter::{
    apply_chapter_plan, apply_layer_assignment, ChapterError, ChapterPlan, ChapterReport,
    LayerAssignment, LayerAssignmentReport, LayerSpec, ROOT_NODE_ID,
};
pub use scene_group_item::{SceneGroupItemBlock, BLOCK_TYPE_SCENE_GROUP_ITEM};
pub use scene_line_item::{Line, Point, SceneLineItemBlock};
pub use scene_tree::{SceneTreeBlock, BLOCK_TYPE_SCENE_TREE};
pub use tagged::{CrdtId, LwwValue, TagType, TaggedReader, TaggedWriter};
pub use tree_node::TreeNodeBlock;

/// The expected ASCII file header for a v6 `.rm` file. 43 bytes, space-padded.
pub const HEADER_V6: &[u8; 43] = b"reMarkable .lines file, version=6          ";

/// Block type byte for `TreeNodeBlock`.
pub const BLOCK_TYPE_TREE_NODE: u8 = 0x02;
/// Block type byte for `SceneLineItemBlock`.
pub const BLOCK_TYPE_SCENE_LINE_ITEM: u8 = 0x05;

/// Size of one block's fixed-size header (length + reserved + versions + type).
const BLOCK_HEADER_SIZE: usize = 8;

/// Errors that can occur while reading or parsing an `.rm` file.
#[derive(Debug)]
pub enum ReadError {
    /// File is shorter than the 43-byte ASCII header.
    HeaderTooShort(usize),
    /// File header does not match the expected `reMarkable .lines file, version=6` pattern.
    BadHeader,
    /// File ended mid-block-header (need 8 more bytes for a block header but fewer remain).
    TruncatedBlockHeader {
        /// Byte offset at which the truncated header would start.
        offset: usize,
        /// Number of bytes actually remaining in the file.
        remaining: usize,
    },
    /// A block claimed more payload bytes than remain in the file.
    TruncatedBlockPayload {
        /// Byte offset at which the payload would start.
        offset: usize,
        /// Number of payload bytes the block header claimed.
        claimed: u32,
        /// Number of bytes actually remaining in the file.
        remaining: usize,
    },
    /// Hit end of input while reading a tagged-field value.
    Truncated {
        /// Byte offset within the current payload at which we ran out.
        at: usize,
    },
    /// Varuint had more than 10 continuation bytes (overflows u64).
    VaruintOverflow,
    /// Tag's low-4-bits didn't match any known `TagType`.
    BadTagType(u8),
    /// Tag's (index, type) didn't match what the parser expected.
    UnexpectedTag {
        /// Field index the parser expected.
        expected_index: u64,
        /// Tag type the parser expected.
        expected_type: tagged::TagType,
        /// Field index actually encoded in the tag.
        got_index: u64,
        /// Tag type actually encoded in the tag.
        got_type: tagged::TagType,
    },
    /// `read_string` saw the `is_ascii` flag set to something other than 1.
    UnexpectedStringFlag(u8),
    /// String body bytes were not valid UTF-8.
    InvalidUtf8 {
        /// Byte offset where the string started.
        at: usize,
    },
}

impl core::fmt::Display for ReadError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::HeaderTooShort(n) => write!(f, "file too short for a v6 .rm header ({n} bytes)"),
            Self::BadHeader => f.write_str("bad header — not a v6 .rm file"),
            Self::TruncatedBlockHeader { offset, remaining } => write!(
                f,
                "truncated block header at offset {offset}: need 8 bytes but only {remaining} left",
            ),
            Self::TruncatedBlockPayload { offset, claimed, remaining } => write!(
                f,
                "truncated block payload at offset {offset}: claims {claimed} bytes but only {remaining} left",
            ),
            Self::Truncated { at } => write!(f, "truncated tagged-field stream at offset {at}"),
            Self::VaruintOverflow => f.write_str("varuint overflows u64"),
            Self::BadTagType(v) => write!(f, "unknown tag type 0x{v:x}"),
            Self::UnexpectedTag { expected_index, expected_type, got_index, got_type } => write!(
                f,
                "expected tag({expected_index}, {expected_type}); got tag({got_index}, {got_type})",
            ),
            Self::UnexpectedStringFlag(v) => write!(f, "string is_ascii flag = {v}, expected 1"),
            Self::InvalidUtf8 { at } => write!(f, "invalid UTF-8 in string at offset {at}"),
        }
    }
}

impl std::error::Error for ReadError {}

/// A single top-level block in an `.rm` file.
///
/// All variants except `Opaque` (currently: only `Opaque`) carry deeply-parsed
/// state; `Opaque` is a fallback that preserves the original payload bytes so
/// round-trips remain lossless even for block types we don't model yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// A block whose payload we don't currently parse — bytes preserved verbatim.
    Opaque(OpaqueBlock),
}

/// A block we don't currently deep-parse. Header fields are exposed; payload is bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpaqueBlock {
    /// The byte at header offset 4. Always `0x00` in observed files; preserved verbatim.
    pub reserved: u8,
    /// Minimum-version byte (header offset 5).
    pub min_version: u8,
    /// Current-version byte (header offset 6).
    pub current_version: u8,
    /// Block-type byte (header offset 7). Known values include `0x02` (TreeNode),
    /// `0x05` (SceneLineItem), `0x09` (AuthorIds), and others — see rmscene's
    /// `scene_stream.py` for the canonical enum.
    pub block_type: u8,
    /// Raw payload bytes (length = original `payload_length` from the header).
    pub payload: Vec<u8>,
}

impl Block {
    /// The block-type byte, regardless of variant.
    #[must_use]
    pub fn block_type(&self) -> u8 {
        match self {
            Self::Opaque(b) => b.block_type,
        }
    }
}

/// In-memory representation of an `.rm` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RmFile {
    /// Format version byte (`6` for current rMPP firmware). Only `6` supported.
    pub version: u8,
    /// All top-level blocks in file order.
    pub blocks: Vec<Block>,
}

impl RmFile {
    /// Parse an entire `.rm` file from bytes.
    ///
    /// Unrecognised blocks are preserved as `Block::Opaque` so the round-trip
    /// stays lossless even across format-version changes.
    pub fn read(bytes: &[u8]) -> Result<Self, ReadError> {
        if bytes.len() < HEADER_V6.len() {
            return Err(ReadError::HeaderTooShort(bytes.len()));
        }
        if &bytes[..HEADER_V6.len()] != HEADER_V6 {
            return Err(ReadError::BadHeader);
        }

        let mut blocks = Vec::new();
        let mut offset = HEADER_V6.len();

        while offset < bytes.len() {
            let remaining = bytes.len() - offset;
            if remaining < BLOCK_HEADER_SIZE {
                return Err(ReadError::TruncatedBlockHeader { offset, remaining });
            }

            let payload_len = u32::from_le_bytes([
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
            ]);
            let reserved = bytes[offset + 4];
            let min_version = bytes[offset + 5];
            let current_version = bytes[offset + 6];
            let block_type = bytes[offset + 7];

            let payload_start = offset + BLOCK_HEADER_SIZE;
            let payload_end = payload_start
                .checked_add(payload_len as usize)
                .ok_or(ReadError::TruncatedBlockPayload {
                    offset: payload_start,
                    claimed: payload_len,
                    remaining: bytes.len().saturating_sub(payload_start),
                })?;
            if payload_end > bytes.len() {
                return Err(ReadError::TruncatedBlockPayload {
                    offset: payload_start,
                    claimed: payload_len,
                    remaining: bytes.len() - payload_start,
                });
            }
            let payload = bytes[payload_start..payload_end].to_vec();

            blocks.push(Block::Opaque(OpaqueBlock {
                reserved,
                min_version,
                current_version,
                block_type,
                payload,
            }));

            offset = payload_end;
        }

        Ok(Self { version: 6, blocks })
    }

    /// Serialise this file back to bytes. For an unmodified `RmFile` produced by
    /// `read`, this returns the exact original byte sequence.
    #[must_use]
    pub fn write(&self) -> Vec<u8> {
        // Best-case pre-allocation: header + 8 bytes per block + sum of payload lengths
        let payload_total: usize = self
            .blocks
            .iter()
            .map(|b| match b {
                Block::Opaque(o) => o.payload.len(),
            })
            .sum();
        let mut out = Vec::with_capacity(HEADER_V6.len() + self.blocks.len() * BLOCK_HEADER_SIZE + payload_total);

        out.extend_from_slice(HEADER_V6);
        for block in &self.blocks {
            match block {
                Block::Opaque(o) => {
                    let len = u32::try_from(o.payload.len()).expect(".rm payloads are u32-bounded");
                    out.extend_from_slice(&len.to_le_bytes());
                    out.push(o.reserved);
                    out.push(o.min_version);
                    out.push(o.current_version);
                    out.push(o.block_type);
                    out.extend_from_slice(&o.payload);
                }
            }
        }
        out
    }
}

/// Convenience for the common case of parsing only the file header. Useful when
/// callers want to identify a file as v6 without iterating blocks.
impl RmFile {
    /// Parse just the file header and return an empty-block `RmFile`. Equivalent
    /// to `RmFile { version: 6, blocks: vec![] }` after a successful header check.
    pub fn read_header(bytes: &[u8]) -> Result<Self, ReadError> {
        if bytes.len() < HEADER_V6.len() {
            return Err(ReadError::HeaderTooShort(bytes.len()));
        }
        if &bytes[..HEADER_V6.len()] != HEADER_V6 {
            return Err(ReadError::BadHeader);
        }
        Ok(Self { version: 6, blocks: Vec::new() })
    }
}

#[cfg(test)]
mod tests {
    use super::{Block, HEADER_V6, ReadError, RmFile};

    #[test]
    fn header_too_short() {
        let err = RmFile::read_header(b"reMarkable").unwrap_err();
        assert!(matches!(err, ReadError::HeaderTooShort(10)));
    }

    #[test]
    fn header_wrong_signature() {
        let mut bytes = vec![0u8; HEADER_V6.len()];
        bytes[..10].copy_from_slice(b"NotReally\0");
        let err = RmFile::read_header(&bytes).unwrap_err();
        assert!(matches!(err, ReadError::BadHeader));
    }

    #[test]
    fn valid_v6_header_only() {
        let bytes = HEADER_V6.to_vec();
        let rm = RmFile::read(&bytes).expect("valid header parses");
        assert_eq!(rm.version, 6);
        assert!(rm.blocks.is_empty());
    }

    #[test]
    fn round_trip_empty_file() {
        let original = HEADER_V6.to_vec();
        let rm = RmFile::read(&original).unwrap();
        assert_eq!(rm.write(), original);
    }

    #[test]
    fn round_trip_synthetic_block() {
        // Synthetic file: header + one block with type 0x09 (AuthorIds), payload [0xAA, 0xBB, 0xCC]
        let mut original = HEADER_V6.to_vec();
        original.extend_from_slice(&3u32.to_le_bytes());
        original.push(0x00); // reserved
        original.push(0x01); // min_version
        original.push(0x01); // current_version
        original.push(0x09); // block_type = AuthorIds
        original.extend_from_slice(&[0xAA, 0xBB, 0xCC]);

        let rm = RmFile::read(&original).expect("parse");
        assert_eq!(rm.blocks.len(), 1);
        assert_eq!(rm.blocks[0].block_type(), 0x09);
        match &rm.blocks[0] {
            Block::Opaque(b) => {
                assert_eq!(b.payload, &[0xAA, 0xBB, 0xCC]);
                assert_eq!(b.reserved, 0x00);
                assert_eq!(b.min_version, 0x01);
                assert_eq!(b.current_version, 0x01);
            }
        }
        assert_eq!(rm.write(), original, "round-trip must be byte-exact");
    }

    #[test]
    fn round_trip_multiple_blocks() {
        let mut original = HEADER_V6.to_vec();
        // Block 1: type 0x09, payload [0x01]
        original.extend_from_slice(&1u32.to_le_bytes());
        original.extend_from_slice(&[0x00, 0x01, 0x01, 0x09, 0x01]);
        // Block 2: type 0x02, empty payload
        original.extend_from_slice(&0u32.to_le_bytes());
        original.extend_from_slice(&[0x00, 0x01, 0x01, 0x02]);
        // Block 3: type 0x05, payload [0x11, 0x22, 0x33, 0x44]
        original.extend_from_slice(&4u32.to_le_bytes());
        original.extend_from_slice(&[0x00, 0x02, 0x02, 0x05, 0x11, 0x22, 0x33, 0x44]);

        let rm = RmFile::read(&original).expect("parse");
        assert_eq!(rm.blocks.len(), 3);
        assert_eq!(rm.blocks[0].block_type(), 0x09);
        assert_eq!(rm.blocks[1].block_type(), 0x02);
        assert_eq!(rm.blocks[2].block_type(), 0x05);
        assert_eq!(rm.write(), original);
    }

    #[test]
    fn truncated_block_header() {
        // header + 5 random bytes — not enough for an 8-byte block header
        let mut original = HEADER_V6.to_vec();
        original.extend_from_slice(&[1, 2, 3, 4, 5]);
        let err = RmFile::read(&original).unwrap_err();
        assert!(matches!(
            err,
            ReadError::TruncatedBlockHeader { offset: 43, remaining: 5 }
        ));
    }

    #[test]
    fn truncated_block_payload() {
        // header + block header claiming 100-byte payload + only 3 bytes of payload
        let mut original = HEADER_V6.to_vec();
        original.extend_from_slice(&100u32.to_le_bytes());
        original.extend_from_slice(&[0x00, 0x01, 0x01, 0x09]);
        original.extend_from_slice(&[0xAA, 0xBB, 0xCC]);
        let err = RmFile::read(&original).unwrap_err();
        assert!(matches!(
            err,
            ReadError::TruncatedBlockPayload { offset: 51, claimed: 100, remaining: 3 }
        ));
    }

    #[test]
    fn opaque_block_modify_preserves_other_fields() {
        let mut original = HEADER_V6.to_vec();
        original.extend_from_slice(&3u32.to_le_bytes());
        original.extend_from_slice(&[0x00, 0x01, 0x01, 0x09, 0xAA, 0xBB, 0xCC]);

        let mut rm = RmFile::read(&original).unwrap();
        // Modify the opaque payload — confirms write reflects edits, not the original.
        let Block::Opaque(b) = &mut rm.blocks[0];
        b.payload = vec![0x11, 0x22];
        let rewritten = rm.write();

        let mut expected = HEADER_V6.to_vec();
        expected.extend_from_slice(&2u32.to_le_bytes());
        expected.extend_from_slice(&[0x00, 0x01, 0x01, 0x09, 0x11, 0x22]);
        assert_eq!(rewritten, expected);
    }
}
