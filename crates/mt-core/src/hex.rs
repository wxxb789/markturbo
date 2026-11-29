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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_and_sha256_render_lowercase_hex() {
        assert_eq!(encode(&[0x00, 0x0f, 0xff]), "000fff");
        assert_eq!(
            sha256(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn decode_accepts_either_case_and_exactly_two_characters_per_byte() {
        assert_eq!(decode::<1>("0f"), Some([0x0f]));
        assert_eq!(decode::<2>("abcd"), Some([0xab, 0xcd]));
        assert_eq!(decode::<1>("0"), None);
        assert_eq!(decode::<1>("0f0"), None);
        assert_eq!(decode::<1>("0g"), None);
        assert_eq!(decode::<1>(""), None);
    }

    #[test]
    fn sha256_round_trips_through_decode() {
        let digest = sha256(b"round trip");
        let decoded = decode::<32>(&digest).expect("the digest is lowercase hex");
        assert_eq!(encode(&decoded), digest);
    }
}
