//! The frozen, selection-scoped request one inline agent edit carries.
//!
//! A request is built from the document as the buffer holds it at invocation
//! time and never rereads it. The selection must be a strict proper sub-range:
//! a caret and a whole-document selection are refused before any consent card
//! opens or any process could run.

use crate::review::{ByteRange, SourceSnapshot};

use super::AgentEditError;

/// Largest selection bytes one inline agent edit accepts.
pub const MAX_SELECTION_BYTES: usize = 64 * 1024;
/// Largest opted-in enclosing context the request discloses.
pub const MAX_CONTEXT_BYTES: usize = 16 * 1024;
/// Largest custom instruction retained.
pub const MAX_INSTRUCTION_BYTES: usize = 400;
/// Largest source document the request accepts.
pub const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;

/// The fixed reply framing: the model answers with one JSON object.
pub const REPLY_FRAMING: &str = concat!(
    "Rewrite only the selected bytes. ",
    "Reply with exactly one JSON object {\"replacement\":\"<new text>\"} ",
    "and nothing else."
);

/// Which quick action an inline agent edit runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentEditAction {
    Tighten,
    Rewrite,
    Translate,
    Custom,
}

impl AgentEditAction {
    /// The stable identifier the envelope and the wire contract use.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Tighten => "tighten",
            Self::Rewrite => "rewrite",
            Self::Translate => "translate",
            Self::Custom => "custom",
        }
    }

    /// What the action asks for when the user supplies no instruction.
    pub const fn default_instruction(self) -> &'static str {
        match self {
            Self::Tighten => "Tighten this text without losing meaning.",
            Self::Rewrite => "Rewrite this text for clarity.",
            Self::Translate => "Translate this text.",
            Self::Custom => "",
        }
    }
}

/// One frozen inline agent edit: the source snapshot it was cut from, the
/// exact selected bytes, and the disclosed framing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEditRequest {
    snapshot: SourceSnapshot,
    source_len: u64,
    range: ByteRange,
    selection: String,
    context: Option<String>,
    action: AgentEditAction,
    instruction: String,
}

impl AgentEditRequest {
    /// Cut a request from `source`. `start..end` is the editor's selection in
    /// bytes; `include_context` opts into the bounded enclosing section.
    ///
    /// Refuses empty and whole-document selections, out-of-bounds or
    /// non-boundary ranges, oversized selections, and a blank custom
    /// instruction.
    pub fn new(
        source: &str,
        snapshot: SourceSnapshot,
        start: usize,
        end: usize,
        action: AgentEditAction,
        instruction: &str,
        include_context: bool,
    ) -> Result<Self, AgentEditError> {
        if source.len() > MAX_SOURCE_BYTES {
            return Err(AgentEditError::SourceTooLarge);
        }
        if start > end || end > source.len() {
            return Err(AgentEditError::SelectionOutsideSource);
        }
        if start == end {
            return Err(AgentEditError::SelectionEmpty);
        }
        if !source.is_char_boundary(start) || !source.is_char_boundary(end) {
            return Err(AgentEditError::SelectionNotUtf8Boundary);
        }
        if selection_is_whole_document(source, start, end) {
            return Err(AgentEditError::SelectionWholeDocument);
        }
        let selection = &source[start..end];
        if selection.len() > MAX_SELECTION_BYTES {
            return Err(AgentEditError::SelectionTooLarge);
        }
        let instruction = instruction.trim();
        if action == AgentEditAction::Custom && instruction.is_empty() {
            return Err(AgentEditError::InstructionEmpty);
        }
        if instruction.len() > MAX_INSTRUCTION_BYTES {
            return Err(AgentEditError::InstructionTooLong);
        }
        let context = include_context
            .then(|| enclosing_context(source, start, end, MAX_CONTEXT_BYTES))
            .flatten()
            .map(|(context_start, context_end)| source[context_start..context_end].to_owned());
        Ok(Self {
            snapshot,
            source_len: source.len() as u64,
            range: ByteRange::new(start as u64, end as u64)
                .map_err(|_| AgentEditError::SelectionOutsideSource)?,
            selection: selection.to_owned(),
            context,
            action,
            instruction: instruction.to_owned(),
        })
    }

    pub const fn snapshot(&self) -> SourceSnapshot {
        self.snapshot
    }

    pub const fn source_len(&self) -> u64 {
        self.source_len
    }

    pub const fn range(&self) -> ByteRange {
        self.range
    }

    pub fn selection(&self) -> &str {
        &self.selection
    }

    pub fn context(&self) -> Option<&str> {
        self.context.as_deref()
    }

    pub const fn action(&self) -> AgentEditAction {
        self.action
    }

    pub fn instruction(&self) -> &str {
        &self.instruction
    }

    /// The question put to the adapter: the fixed reply framing plus the
    /// action's default or the user's instruction.
    pub fn composed_instruction(&self) -> String {
        let asked = if self.instruction.is_empty() {
            self.action.default_instruction()
        } else {
            self.instruction.as_str()
        };
        if asked.is_empty() {
            REPLY_FRAMING.to_owned()
        } else {
            format!("{asked} {REPLY_FRAMING}")
        }
    }

    /// The disclosed byte count of the selected text.
    pub fn selection_bytes(&self) -> u64 {
        self.selection.len() as u64
    }

    /// The disclosed byte count of the opted-in context, zero when none.
    pub fn context_bytes(&self) -> u64 {
        self.context
            .as_ref()
            .map_or(0, |context| context.len() as u64)
    }

    /// Whether `source` still holds exactly the reviewed bytes this request
    /// selected from.
    pub fn matches(&self, source: &str, snapshot: SourceSnapshot) -> bool {
        self.snapshot.matches(snapshot)
            && source.len() as u64 == self.source_len
            && source.get(self.range.start as usize..self.range.end as usize)
                == Some(self.selection.as_str())
    }
}

/// Whether `start..end` covers every non-whitespace byte of `source`: an edit
/// of that range would replace the document, however its edges are spelled.
pub fn selection_is_whole_document(source: &str, start: usize, end: usize) -> bool {
    source.get(..start).is_none_or(|prefix| {
        prefix.chars().all(char::is_whitespace)
            && source
                .get(end..)
                .is_some_and(|suffix| suffix.chars().all(char::is_whitespace))
    })
}

/// The bounded enclosing section around `start..end`: the paragraph of
/// consecutive non-blank lines holding the selection, or a cap-sized window
/// of it when the paragraph is longer. `None` when the section would disclose
/// the whole document or cannot be bounded.
pub fn enclosing_context(
    source: &str,
    start: usize,
    end: usize,
    cap: usize,
) -> Option<(usize, usize)> {
    if start >= end || end > source.len() || !source.is_char_boundary(start) {
        return None;
    }
    let selection_len = end - start;
    if cap <= selection_len {
        return None;
    }
    let lines = line_bounds(source);
    let first_line = lines
        .iter()
        .position(|line| line.0 <= start && start <= line.1)?;
    let last_selected = end.saturating_sub(1).max(start);
    let last_line = lines
        .iter()
        .position(|line| line.0 <= last_selected && last_selected <= line.1)
        .unwrap_or(first_line);
    let mut first = first_line;
    while first > 0
        && !source[lines[first - 1].0..lines[first - 1].1]
            .trim()
            .is_empty()
    {
        first -= 1;
    }
    let mut last = last_line;
    while last + 1 < lines.len()
        && !source[lines[last + 1].0..lines[last + 1].1]
            .trim()
            .is_empty()
    {
        last += 1;
    }
    // A section's bytes end where its last line's break ends, so a selection
    // that includes the break still lies wholly inside it.
    let block_end = lines.get(last + 1).map_or(source.len(), |next| next.0);
    let block = (lines[first].0, block_end);
    let (context_start, context_end) = if block.1 - block.0 <= cap {
        block
    } else {
        window_around(&lines, first_line, last_line, selection_len, cap)?
    };
    if context_end - context_start > cap
        || context_start > start
        || end > context_end
        || context_start == start && context_end == end
    {
        return None;
    }
    if selection_is_whole_document(source, context_start, context_end) {
        return None;
    }
    Some((context_start, context_end))
}

/// A cap-sized window of whole lines around the selection, growing before and
/// after it in turn so neither side is preferred when the cap is reached.
fn window_around(
    lines: &[(usize, usize)],
    first_line: usize,
    last_line: usize,
    selection_len: usize,
    cap: usize,
) -> Option<(usize, usize)> {
    let mut first = first_line;
    let mut last = last_line;
    loop {
        let mut grew = false;
        if last + 1 < lines.len() && lines[last + 1].1 - lines[first].0 <= cap {
            last += 1;
            grew = true;
        }
        if first > 0 && lines[last].1 - lines[first - 1].0 <= cap {
            first -= 1;
            grew = true;
        }
        if !grew {
            break;
        }
    }
    if lines[last].1 - lines[first].0 < selection_len {
        return None;
    }
    Some((lines[first].0, lines[last].1))
}

/// Each line of `source` as `(start, end)` without its break.
fn line_bounds(source: &str) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    let mut start = 0;
    while start <= source.len() {
        match source[start..].find(['\r', '\n']) {
            None => {
                lines.push((start, source.len()));
                break;
            }
            Some(at) => {
                let end = start + at;
                lines.push((start, end));
                let next = if source[end..].starts_with("\r\n") {
                    end + 2
                } else {
                    end + 1
                };
                if next > source.len() {
                    break;
                }
                start = next;
            }
        }
    }
    lines
}
