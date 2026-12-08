//! Bridge between the mounted source editor's coordinates/viewport and state
//! text buffers: UTF-16 selection mapping and reload anchor restoration.

use super::*;

/// The source editor's primary selection in the editor's own coordinates:
/// a line from 0 and a column in UTF-16 code units, from where it started
/// (`anchor`) to where the caret is (`head`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SourceSelection {
    pub(super) anchor: (u32, u32),
    pub(super) head: (u32, u32),
}

impl SourceSelection {
    /// The selection as a byte range of `text`, ordered and clamped to the
    /// text; `None` when it selects nothing.
    pub(super) fn byte_range(&self, text: &str) -> Option<(usize, usize)> {
        let anchor = byte_offset(text, self.anchor);
        let head = byte_offset(text, self.head);
        let (start, end) = (anchor.min(head), anchor.max(head));
        (start < end).then_some((start, end))
    }
}

/// The byte offset of an editor position (line from 0, UTF-16 column) in
/// `text`, clamped to the end of its line (before its line break) and to the
/// end of the text.
fn byte_offset(text: &str, (line, column): (u32, u32)) -> usize {
    let mut start = 0;
    for _ in 0..line {
        match line_bounds(text, start).1 {
            Some(next) => start = next,
            None => return text.len(),
        }
    }
    let line_text = &text[start..line_bounds(text, start).0];
    let mut units = 0;
    for (offset, character) in line_text.char_indices() {
        if units >= column as usize {
            return start + offset;
        }
        units += character.len_utf16();
    }
    start + line_text.len()
}

/// Where the line starting at byte `start` of `text` ends (before its break)
/// and where the next line starts, if one does. Lines break as the source
/// editor breaks them: at `\r\n`, `\n` or a lone `\r`.
fn line_bounds(text: &str, start: usize) -> (usize, Option<usize>) {
    match text[start..].find(['\r', '\n']) {
        None => (text.len(), None),
        Some(at) => {
            let end = start + at;
            let next = if text[end..].starts_with("\r\n") {
                end + 2
            } else {
                end + 1
            };
            (end, Some(next))
        }
    }
}

/// The mounted editor's place in `tab`: its caret and selection in
/// line/column terms, the scroll offset it was read at, and whether the
/// caret was visible then — a reader who scrolled away keeps the viewport.
pub(super) struct EditorAnchor {
    pub(super) editor: ComponentRef<Editor>,
    pub(super) selections: Vec<EditorSelection>,
    pub(super) scroll: Point<Points>,
    pub(super) caret_visible: bool,
}

/// Puts the mounted editor's anchor back once the adopted text is in it, if
/// that adoption is still the shown one. The new value commits on a later
/// frame, so a few frames are spent waiting for it; then a caret is restored
/// by line and column — the editor's own offset mapping would land it on
/// another line when the text above it changed length — while a non-empty
/// selection keeps the editor's own mapping, which the Selection review scope
/// reads as it shows it (see `review.rs`'s stale-selection test). The scroll offset is
/// restored first, and a caret the restored offset cannot show is revealed,
/// so the caret line stays inside the viewport even when the new text wraps
/// more rows above it.
pub(super) fn restore_editor_anchor(
    anchor: EditorAnchor,
    text: String,
    revision: Signal<u64>,
    version: u64,
    frames_left: u8,
) {
    request_animation_frame(move |_| {
        if revision.get_untracked() != version {
            return;
        }
        let Some(api) = anchor.editor.api::<EditorApi>() else {
            return;
        };
        if api.value() != text {
            // The shown text is not the reloaded version — the retries ran
            // out, or something else replaced it. Its position is meaningless
            // against other text, so it is never applied there.
            if frames_left > 0 {
                restore_editor_anchor(anchor, text, revision, version, frames_left - 1);
            }
            return;
        }
        if !anchor.selections.is_empty()
            && anchor
                .selections
                .iter()
                .all(|selection| selection.anchor == selection.head)
        {
            api.set_selections(anchor.selections.clone());
        }
        api.set_scroll_offset(anchor.scroll);
        if anchor.caret_visible
            && let Some(head) = anchor.selections.last().map(|selection| selection.head)
        {
            api.reveal_position(head, false);
        }
    });
}
