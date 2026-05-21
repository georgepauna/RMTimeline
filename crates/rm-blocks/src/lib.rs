//! Minimal reader/writer for reMarkable `.rm` v6 files.
//!
//! Only deep-parses what the RMTimeline project needs to mutate:
//! - `TreeNodeBlock` — layer label and visibility
//! - `SceneLineItemBlock` — parent_id (which layer the stroke is in), item_id
//!
//! Every other block is preserved as opaque bytes (the `preserve-unknowns`
//! pattern, mirroring rmscene). This lets us survive future format additions
//! without losing data on round-trip.

#![doc(html_root_url = "https://docs.rs/rm-blocks/0.1.0")]

/// The expected ASCII file header for a v6 `.rm` file. 43 bytes, space-padded.
pub const HEADER_V6: &[u8; 43] = b"reMarkable .lines file, version=6          ";

/// Errors that can occur while reading an `.rm` file.
#[derive(Debug)]
pub enum ReadError {
    /// File is shorter than the 43-byte ASCII header.
    HeaderTooShort(usize),
    /// File header does not match the expected `reMarkable .lines file, version=6` pattern.
    BadHeader,
    /// A block claimed more payload bytes than remain in the file.
    TruncatedBlock {
        /// Byte offset at which the truncated block starts.
        offset: usize,
        /// Number of payload bytes the block header claimed.
        claimed: u32,
        /// Number of bytes actually remaining in the file.
        remaining: usize,
    },
}

impl core::fmt::Display for ReadError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::HeaderTooShort(n) => write!(f, "file too short for a v6 .rm header ({n} bytes)"),
            Self::BadHeader => f.write_str("bad header — not a v6 .rm file"),
            Self::TruncatedBlock { offset, claimed, remaining } => write!(
                f,
                "truncated block at offset {offset}: claims {claimed} bytes but only {remaining} left",
            ),
        }
    }
}

impl std::error::Error for ReadError {}

/// Block-level handle for a parsed `.rm` file.
///
/// The current scaffold only parses the file header and counts top-level blocks.
/// Deeper parsing (TreeNodeBlock, SceneLineItemBlock fields) lands in follow-on
/// commits.
#[derive(Debug, Clone)]
pub struct RmFile {
    /// Format version byte (`6` for current rMPP firmware). Only `6` supported.
    pub version: u8,
}

impl RmFile {
    /// Parse the file header of an `.rm` file. Block-stream parsing is not yet
    /// implemented; this is a scaffold to validate the workspace setup.
    pub fn read_header(bytes: &[u8]) -> Result<Self, ReadError> {
        if bytes.len() < HEADER_V6.len() {
            return Err(ReadError::HeaderTooShort(bytes.len()));
        }
        if &bytes[..HEADER_V6.len()] != HEADER_V6 {
            return Err(ReadError::BadHeader);
        }
        Ok(Self { version: 6 })
    }
}

#[cfg(test)]
mod tests {
    use super::{HEADER_V6, ReadError, RmFile};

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
    fn valid_v6_header() {
        let bytes = HEADER_V6.to_vec();
        let rm = RmFile::read_header(&bytes).expect("valid header parses");
        assert_eq!(rm.version, 6);
    }
}
