//! Anchor resolution and byte-to-editor-coordinate mapping for review findings.

use mt_core::review::SourceLocation;
use nsh_base::editor::{EditorPosition, EditorRange};

use crate::state::{ReviewFindingView, ReviewView};

/// One finding's anchor, in the editor's own coordinates.
#[derive(Clone)]
pub(super) struct Anchor {
    /// The range the light sits on (the anchored words of a stated finding,
    /// the rows of an inferred one).
    pub(super) range: EditorRange,
    /// The anchored glyphs themselves emit; else the air beside them does.
    pub(super) stated: bool,
}

/// The 1-based, inclusive line range `finding` is anchored to, against the
/// text it was reviewed from: what the field writes as `lines 14–16`.
/// `None` for a document-wide finding or one anchored in another file.
pub fn finding_lines(finding: &ReviewFindingView, text: &str) -> Option<(u64, u64)> {
    let location = finding.location?;
    let (start, end) = anchored_bytes(text, location)?;
    let first = line_of(text, start) + 1;
    let last = line_of(text, end.saturating_sub(1)) + 1;
    Some((first, last))
}

/// Resolves every finding's anchor against `text`: the quote's words for a
/// stated finding, the anchored range otherwise.
pub(super) fn resolve_anchors(view: &ReviewView, text: &str) -> Vec<Option<Anchor>> {
    view.findings_anchored
        .iter()
        .map(|finding| {
            Some(Anchor {
                range: finding_range(text, finding)?,
                stated: finding.stated,
            })
        })
        .collect()
}

/// The range one finding lights up, in the editor's coordinates.
pub(super) fn finding_range(text: &str, finding: &ReviewFindingView) -> Option<EditorRange> {
    let location = finding.location?;
    let (start, end) = anchored_bytes(text, location)?;
    // A stated finding's text is the source's own words: light exactly them
    // inside the anchored range (the core expands the anchor to the
    // paragraph, so the quote is found within). Without a locatable quote,
    // the anchored range itself is the light.
    if finding.stated
        && !finding.text.is_empty()
        && let Some(at) = text.get(start..end).and_then(|hay| hay.find(&finding.text))
    {
        let quote = start + at;
        return positions(text, quote, quote + finding.text.len());
    }
    positions(text, start, end)
}

/// The byte span a location anchors: the bytes themselves, or the lines'
/// bytes (from the start of the first to the end of the last).
fn anchored_bytes(text: &str, location: SourceLocation) -> Option<(usize, usize)> {
    let len = text.len();
    match location {
        SourceLocation::ByteRange { start, end } => {
            let start = floor_char_boundary(text, start as usize);
            let end = floor_char_boundary(text, end as usize).max(start);
            Some((start, end))
        }
        SourceLocation::LineRange { start, end } => {
            if start == 0 || start > end {
                return None;
            }
            let first = line_start_byte(text, start - 1)?;
            let last = line_start_byte(text, end - 1)?;
            let last_end = text[last..].find('\n').map_or(len, |at| last + at);
            Some((first, last_end.max(first)))
        }
    }
}

fn floor_char_boundary(text: &str, byte: usize) -> usize {
    let mut byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

fn line_start_byte(text: &str, line: u64) -> Option<usize> {
    let mut at = 0usize;
    for _ in 0..line {
        at += text.get(at..)?.find('\n')? + 1;
    }
    Some(at.min(text.len()))
}

fn line_of(text: &str, byte: usize) -> u64 {
    let byte = floor_char_boundary(text, byte);
    text[..byte].bytes().filter(|&b| b == b'\n').count() as u64
}

/// The editor range from byte `start` to byte `end` (`end` not included);
/// `None` for an empty range or one past the text. The revision's column
/// marks (`ui::revision`) place their ranges with it too.
pub(crate) fn positions(text: &str, start: usize, end: usize) -> Option<EditorRange> {
    if start >= end || start >= text.len() {
        return None;
    }
    Some(EditorRange::new(
        position_of(text, start),
        position_of(text, end.min(text.len())),
    ))
}

/// The editor position of a byte: its line and its UTF-16 column, as the
/// editor counts columns.
pub(super) fn position_of(text: &str, byte: usize) -> EditorPosition {
    let byte = floor_char_boundary(text, byte);
    let before = &text[..byte];
    let line = before.bytes().filter(|&b| b == b'\n').count() as u32;
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let column = before[line_start..].encode_utf16().count() as u32;
    EditorPosition::new(line, column)
}
