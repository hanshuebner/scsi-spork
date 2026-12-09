//! The release signature block (PLT-114b): 80 bytes after the image.
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0 | 8 | magic `SPORKSIG` |
//! | 8 | 4 | key number, little-endian |
//! | 12 | 4 | zero |
//! | 16 | 64 | Ed25519 signature over the image's SHA-256 (32 bytes) |

use crate::ed25519::Verify;

pub const MAGIC: [u8; 8] = *b"SPORKSIG";
pub const SIZE: usize = 80;

/// A release key the firmware trusts: its number and public key.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub number: u32,
    pub public: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub key: u32,
    pub sig: [u8; 64],
}

impl Block {
    pub fn parse(b: &[u8]) -> Option<Block> {
        if b.len() != SIZE || b[..8] != MAGIC {
            return None;
        }
        let mut sig = [0u8; 64];
        sig.copy_from_slice(&b[16..80]);
        Some(Block {
            key: u32::from_le_bytes([b[8], b[9], b[10], b[11]]),
            sig,
        })
    }

    pub fn bytes(&self) -> [u8; SIZE] {
        let mut out = [0u8; SIZE];
        out[..8].copy_from_slice(&MAGIC);
        out[8..12].copy_from_slice(&self.key.to_le_bytes());
        out[16..].copy_from_slice(&self.sig);
        out
    }

    /// The check of the block over `digest` with the key it names, or
    /// `None` when no key of `keys` has its number or the signature is
    /// malformed.
    pub fn verifier(&self, digest: &[u8; 32], keys: &[Key]) -> Option<Verify> {
        let k = keys.iter().find(|k| k.number == self.key)?;
        Verify::new(&k.public, &self.sig, digest)
    }
}
