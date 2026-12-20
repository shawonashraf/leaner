//! Content hashing for provenance records. Every report ties its verdict to
//! exact input hashes so results can be reproduced and cached safely.

use sha2::{Digest, Sha256};

/// Returns "sha256:<hex>" for the given bytes.
pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    format!("sha256:{:x}", hasher.finalize())
}
