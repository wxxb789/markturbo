//! Text encoding detection, newline normalization, and lossless re-encoding.

use encoding_rs::{Encoding, UTF_8};

use super::SaveError;

/// Which line ending the file uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Newline {
    Lf,
    Crlf,
}

impl Newline {
    pub fn as_str(self) -> &'static str {
        match self {
            Newline::Lf => "\n",
            Newline::Crlf => "\r\n",
        }
    }

    /// Detect the dominant convention.
    ///
    /// Mixed files exist; we pick the majority so a save does not rewrite every
    /// line of a file the user only touched in one place.
    pub fn detect(text: &str) -> Self {
        let crlf = text.matches("\r\n").count();
        let lf = text.matches('\n').count() - crlf;
        if crlf > lf {
            Newline::Crlf
        } else {
            Newline::Lf
        }
    }
}

/// Decide which encoding a file's bytes are in.
///
/// A BOM wins outright — it is a declaration, not a guess. Otherwise, valid
/// UTF-8 is taken at face value, because on a developer's machine that is what
/// almost every file is and running a detector over it can only introduce
/// error. Only bytes that are *not* valid UTF-8 reach the detector, which is
/// exactly the population it was built for: legacy content with no label.
///
/// Returns the encoding, the body with any BOM removed, and whether there was
/// one.
pub(super) fn sniff_encoding(bytes: &[u8]) -> (&'static Encoding, &[u8], bool) {
    if let Some((encoding, bom_len)) = Encoding::for_bom(bytes) {
        return (encoding, &bytes[bom_len..], true);
    }
    if std::str::from_utf8(bytes).is_ok() {
        return (UTF_8, bytes, false);
    }
    // `Iso2022JpDetection::Allow`: the security reason for denying it is that a
    // browser can be tricked into running script from a mis-detected page. This
    // is a text editor with no script engine, and denying it would misdecode
    // exactly the Japanese mail archives the encoding still appears in.
    let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Allow);
    detector.feed(bytes, true);
    // `Deny` — UTF-8 was already ruled out above, and letting the detector
    // return it anyway would put us back to lossy decoding.
    (
        detector.guess(None, chardetng::Utf8Detection::Deny),
        bytes,
        false,
    )
}

pub(super) fn encode(
    text: &str,
    newline: Newline,
    had_bom: bool,
    encoding: &'static Encoding,
) -> Result<Vec<u8>, SaveError> {
    let restored;
    let text = if newline == Newline::Crlf {
        // The in-memory text uses `\n`; restore the file's convention. Guard
        // against a stray `\r\n` already present so we never emit `\r\r\n`.
        restored = text.replace("\r\n", "\n").replace('\n', "\r\n");
        restored.as_str()
    } else {
        text
    };

    let mut bytes = Vec::with_capacity(text.len() + 3);
    if had_bom {
        // The BOM that belongs to *this* encoding, not always UTF-8's. A
        // UTF-16 file written back with a UTF-8 BOM would be undecodable by
        // whatever reads it next.
        bytes.extend_from_slice(match encoding.name() {
            "UTF-16LE" => &[0xFF, 0xFE][..],
            "UTF-16BE" => &[0xFE, 0xFF][..],
            _ => &[0xEF, 0xBB, 0xBF][..],
        });
    }

    match encoding.name() {
        // `encoding_rs` has no UTF-16 *encoder*: `Encoding::encode` silently
        // falls back to UTF-8 output for these two, which would write a
        // UTF-8 body under a UTF-16 BOM — a file nothing can read. Encoding
        // the code units directly is the whole of what the encoder would do.
        name @ ("UTF-16LE" | "UTF-16BE") => {
            let big_endian = name == "UTF-16BE";
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&if big_endian {
                    unit.to_be_bytes()
                } else {
                    unit.to_le_bytes()
                });
            }
        }
        // Refuse an unmappable edit. Encoding it as a numeric character
        // reference or replacement text would silently change the source.
        _ => {
            let (encoded, _, had_errors) = encoding.encode(text);
            if had_errors {
                return Err(SaveError::Unrepresentable {
                    encoding: encoding.name(),
                });
            }
            bytes.extend_from_slice(&encoded);
        }
    }

    Ok(bytes)
}
