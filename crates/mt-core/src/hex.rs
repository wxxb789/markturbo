//! One owner for SHA-256 digests and hexadecimal conversion.
//!
//! Parse strictness stays visible at the boundary that owns it: [`decode`]
//! accepts exactly two hexadecimal characters per byte in either case, while
//! a caller with a stricter receipt policy (for example a lowercase-only
//! digest field) applies that policy before calling here.

use sha2::{Digest as _, Sha256};

/// Lowercase hexadecimal of `bytes`.
pub fn encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";

    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[usize::from(byte >> 4)] as char);
        encoded.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    encoded
}

/// SHA-256 of `bytes`, rendered as lowercase hexadecimal.
pub fn sha256(bytes: &[u8]) -> String {
    encode(&Sha256::digest(bytes))
}

/// Decode exactly `2 * N` hexadecimal characters (either case) into `N`
/// bytes; `None` for any other length or for a non-hexadecimal character.
pub fn decode<const N: usize>(value: &str) -> Option<[u8; N]> {
    if value.len() != N * 2 {
        return None;
    }
    let mut decoded = [0_u8; N];
    for (index, pair) in value.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        decoded[index] = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(decoded)
}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
