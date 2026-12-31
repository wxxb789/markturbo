//! One document's undo and redo history, as data.
//!
//! The native editor keeps an undo stack of its own inside its mounted
//! component, which is lost when the component is replaced on a tab switch.
//! [`EditHistory`] stores bounded single-span diffs with typing coalescing,
//! a clean-save mark, and reload reset so per-tab undo/redo survives
//! remounts.

use std::collections::VecDeque;

/// The steps a fresh history keeps; older ones are dropped.
pub const DEFAULT_MAX_STEPS: usize = 200;
/// The bytes a fresh history stores; older steps are dropped first.
pub const DEFAULT_MAX_BYTES: usize = 4 * 1024 * 1024;
/// Maximum bytes one coalesced typing run keeps in one step.
const COALESCE_LIMIT: usize = 80;

/// One replaced span of a document: `removed` left at `start`, `inserted`
/// arrived there.
#[derive(Debug, Clone)]
struct Step {
    /// Distinguishes history positions; a clean mark is one of these.
    serial: u64,
    /// The Revision change this step wrote, when an accepted change did:
    /// taking the decision back removes exactly this step.
    revision: Option<u32>,
    start: usize,
    removed: String,
    inserted: String,
}

impl Step {
    fn stored_bytes(&self) -> usize {
        self.removed.len() + self.inserted.len()
    }
}

/// One document's bounded undo and redo history.
#[derive(Debug, Clone)]
pub struct EditHistory {
    /// The applied steps, oldest first.
    steps: VecDeque<Step>,
    /// The undone steps; the last one is the next to redo.
    redo: Vec<Step>,
    /// The state before the oldest kept step: the position once `steps` is
    /// empty after evictions.
    base_serial: u64,
    /// The history position the file was last saved at; `None` when no
    /// history position is known to match the file (a recovered buffer).
    clean: Option<u64>,
    /// The next serial to give a new step.
    next_serial: u64,
    /// A save snapshot sealed the current step: the next edit starts a new
    /// step instead of growing it, so the snapshot serial stays distinct.
    sealed: bool,
    /// The bytes the stored steps hold.
    bytes: usize,
    max_steps: usize,
    max_bytes: usize,
}

impl Default for EditHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl EditHistory {
    pub fn new() -> Self {
        Self::with_limits(DEFAULT_MAX_STEPS, DEFAULT_MAX_BYTES)
    }

    pub fn with_limits(max_steps: usize, max_bytes: usize) -> Self {
        Self {
            steps: VecDeque::new(),
            redo: Vec::new(),
            base_serial: 0,
            clean: Some(0),
            next_serial: 0,
            sealed: false,
            bytes: 0,
            max_steps: max_steps.max(1),
            max_bytes: max_bytes.max(1),
        }
    }

    /// Record the edit that turned `before` into `after`; returns `false`
    /// when the texts are identical.
    pub fn record(&mut self, before: &str, after: &str) -> bool {
        if before == after {
            return false;
        }
        self.clear_redo();
        let (start, removed, inserted) = diff_span(before, after);
        if self.coalesce(start, removed, inserted) {
            return true;
        }
        self.push_step(None, start, removed, inserted);
        true
    }

    /// Record the write that accepts Revision change `change_id`: always its
    /// own step, never merged into a typing run, so a ledger undo can remove
    /// exactly this step and no later keystroke can replay it.
    pub fn record_revision(&mut self, change_id: u32, before: &str, after: &str) -> bool {
        if before == after {
            return false;
        }
        self.clear_redo();
        let (start, removed, inserted) = diff_span(before, after);
        self.push_step(Some(change_id), start, removed, inserted);
        true
    }

    /// Follow a Revision revert of change `change_id` from `before` to
    /// `after`: remove the step its accept wrote and rebase the edits made
    /// since, so walking the tab's history can never replay the reverted
    /// change. When the accept step was already evicted, the revert becomes
    /// its own step: the position moves past the clean mark and undo/redo
    /// still walk the buffer. Returns whether the history changed.
    pub fn revert_revision(&mut self, change_id: u32, before: &str, after: &str) -> bool {
        if before == after {
            return false;
        }
        self.clear_redo();
        let (start, old_end, new_end) = span_between(before, after);
        let Some(index) = self
            .steps
            .iter()
            .rposition(|step| step.revision == Some(change_id))
        else {
            // The accept fell outside the bounds. Record the transition as
            // the revert's own step so a saved buffer is dirty again and
            // undo/redo remain aligned with the live text.
            let (start, removed, inserted) = diff_span(before, after);
            self.push_step(Some(change_id), start, removed, inserted);
            self.sealed = true;
            return true;
        };
        let newer = self.steps.split_off(index + 1);
        let Some(removed) = self.steps.pop_back() else {
            return false;
        };
        self.bytes = self.bytes.saturating_sub(removed.stored_bytes());
        // A save at or after the accepted text held the bytes this revert
        // took back: no stored position reproduces that file any more.
        if self.clean.is_some_and(|serial| serial >= removed.serial) {
            self.clean = None;
        }
        // The revert's range is in the final buffer; each newer step's
        // offsets are in the text it was recorded against. Walk the range
        // back through those steps, judge each edit where it was written,
        // and shift only the edits entirely after the reverted span.
        let delta = new_end as isize - old_end as isize;
        let mut range = (start, old_end);
        let mut text_len = before.len();
        let mut decisions = Vec::with_capacity(newer.len());
        let mut dropped = 0usize;
        for step in newer.iter().rev() {
            let end = step.start + step.inserted.len();
            let touched = if range.1 > range.0 {
                step.start < range.1 && end > range.0
            } else {
                (step.start <= range.0 && range.0 < end) || (range.0 == text_len && end == text_len)
            };
            let after = !touched && step.start >= range.1;
            if touched {
                dropped += step.stored_bytes();
            }
            decisions.push((touched, after));
            range = map_span_back(step, range);
            text_len = text_len - step.inserted.len() + step.removed.len();
        }
        decisions.reverse();
        self.bytes = self.bytes.saturating_sub(dropped);
        for (mut step, (touched, after)) in newer.into_iter().zip(decisions) {
            if touched {
                // The revert replaced bytes this edit covered: it can no
                // longer be taken back, and keeping it would point at text
                // that is gone.
                continue;
            }
            if after {
                step.start = (step.start as isize + delta) as usize;
            }
            self.steps.push_back(step);
        }
        self.sealed = true;
        true
    }

    fn clear_redo(&mut self) {
        let dropped = self.redo.iter().map(Step::stored_bytes).sum::<usize>();
        self.bytes = self.bytes.saturating_sub(dropped);
        self.redo.clear();
    }

    fn push_step(&mut self, revision: Option<u32>, start: usize, removed: &str, inserted: &str) {
        let serial = self.next_serial + 1;
        self.next_serial = serial;
        let step = Step {
            serial,
            revision,
            start,
            removed: removed.to_owned(),
            inserted: inserted.to_owned(),
        };
        self.bytes += step.stored_bytes();
        self.steps.push_back(step);
        self.sealed = false;
        self.evict();
    }

    fn coalesce(&mut self, start: usize, removed: &str, inserted: &str) -> bool {
        if self.sealed || !removed.is_empty() || inserted.is_empty() {
            return false;
        }
        let Some(last) = self.steps.back_mut() else {
            return false;
        };
        // A step that ends at the clean mark is the saved buffer's own
        // history: growing it would take the saved text back with the new
        // keystroke, and undo could no longer land on the clean state.
        if last.revision.is_some()
            || self.clean == Some(last.serial)
            || !last.removed.is_empty()
            || last.start + last.inserted.len() != start
            || last.inserted.len() + inserted.len() > COALESCE_LIMIT
            || inserted == "\n"
            || inserted.chars().count() != 1
            || last.inserted.ends_with('\n')
        {
            return false;
        }
        last.inserted.push_str(inserted);
        self.bytes += inserted.len();
        self.evict();
        true
    }

    fn evict(&mut self) {
        while self.steps.len() > 1
            && (self.steps.len() > self.max_steps || self.bytes > self.max_bytes)
        {
            let Some(evicted) = self.steps.pop_front() else {
                break;
            };
            self.base_serial = evicted.serial;
            self.bytes = self.bytes.saturating_sub(evicted.stored_bytes());
        }
    }

    fn position_serial(&self) -> u64 {
        self.steps
            .back()
            .map_or(self.base_serial, |step| step.serial)
    }

    /// Whether the buffer currently reads as the last saved (or adopted)
    /// file did.
    pub fn is_clean(&self) -> bool {
        self.clean == Some(self.position_serial())
    }

    /// Mark the current position as the file's: what a verified save leaves.
    pub fn mark_clean(&mut self) {
        self.clean = Some(self.position_serial());
    }

    /// Mark `serial` as the file's, not necessarily the current position: a
    /// save that finished after newer edits anchors the snapshot it wrote so
    /// undoing back to it clears the dirty mark.
    pub fn mark_clean_at(&mut self, serial: u64) {
        self.clean = Some(serial);
    }

    /// The history position a save snapshot captured; see
    /// [`Self::mark_clean_at`].
    pub fn serial(&self) -> u64 {
        self.position_serial()
    }

    /// Seal the current position and return it: a save snapshot's later
    /// keystroke starts a new step, so the snapshot serial can never absorb
    /// text that was not written.
    pub fn snapshot_position(&mut self) -> u64 {
        self.sealed = true;
        self.position_serial()
    }

    /// Forget every step and mark the current (empty) position as the file's:
    /// what adopting a disk version leaves, so undo cannot resurrect bytes the
    /// reload replaced.
    pub fn reset(&mut self) {
        self.steps.clear();
        self.redo.clear();
        self.bytes = 0;
        self.sealed = false;
        self.clean = Some(self.position_serial());
    }

    /// Forget every step and mark the buffer as differing from disk: what a
    /// recovered buffer holds before its first save.
    pub fn reset_dirty(&mut self) {
        self.steps.clear();
        self.redo.clear();
        self.bytes = 0;
        self.sealed = false;
        self.clean = None;
    }

    /// Whether the history holds anything a tab must keep: a step, an undone
    /// step, or a buffer that is known to differ from disk (a recovered text).
    pub fn has_state(&self) -> bool {
        !self.steps.is_empty() || !self.redo.is_empty() || !self.is_clean()
    }

    /// How many steps an undo can take back.
    pub fn undo_len(&self) -> usize {
        self.steps.len()
    }

    /// How many steps a redo can put back.
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Take the newest step back out of `current`. A step whose inserted
    /// bytes are not where the history left them — the text moved underneath
    /// it — is refused, and the history stays as it was.
    pub fn undo(&mut self, current: &str) -> Option<HistoryEdit> {
        let step = self.steps.back()?;
        let text = Self::replace(current, step.start, &step.inserted, &step.removed)?;
        let caret = step.start;
        let step = self.steps.pop_back()?;
        self.redo.push(step);
        Some(HistoryEdit { text, caret })
    }

    /// Put the newest undone step back into `current`. A step whose removed
    /// bytes are not where the history left them is refused, and the history
    /// stays as it was.
    pub fn redo(&mut self, current: &str) -> Option<HistoryEdit> {
        let step = self.redo.last()?;
        let text = Self::replace(current, step.start, &step.removed, &step.inserted)?;
        let caret = step.start + step.inserted.len();
        let step = self.redo.pop()?;
        self.steps.push_back(step);
        Some(HistoryEdit { text, caret })
    }

    fn replace(current: &str, start: usize, expected: &str, replacement: &str) -> Option<String> {
        let end = start.checked_add(expected.len())?;
        if current.get(start..end)? != expected {
            return None;
        }
        let mut text = String::with_capacity(current.len() - expected.len() + replacement.len());
        text.push_str(&current[..start]);
        text.push_str(replacement);
        text.push_str(&current[end..]);
        Some(text)
    }
}

/// One walk of the history: the text it leaves and where the caret belongs
/// in it (a byte offset).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEdit {
    pub text: String,
    pub caret: usize,
}

/// Narrowest single replaced span explaining `old` -> `new` on UTF-8 char
/// boundaries: `(start, removed, inserted)`.
fn diff_span<'a>(old: &'a str, new: &'a str) -> (usize, &'a str, &'a str) {
    let (start, old_end, new_end) = span_between(old, new);
    (start, &old[start..old_end], &new[start..new_end])
}

/// The narrowest single span explaining `old` -> `new` on UTF-8 char
/// boundaries: `(start, old_end, new_end)`; `None` when they are equal.
pub fn changed_span(old: &str, new: &str) -> Option<(usize, usize, usize)> {
    (old != new).then(|| span_between(old, new))
}

fn span_between(old: &str, new: &str) -> (usize, usize, usize) {
    let mut start = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(left, right)| left == right)
        .count();
    while !old.is_char_boundary(start) {
        start -= 1;
    }
    let limit = old.len().min(new.len()) - start;
    let mut suffix = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(limit)
        .take_while(|(left, right)| left == right)
        .count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    let old_end = old.len() - suffix;
    let new_end = new.len() - suffix;
    (start, old_end, new_end)
}

/// Map a byte range from the text `step` produced back to the text it was
/// recorded from: a boundary after its inserted bytes moves back by the
/// length difference, one inside them lands in the removed span.
fn map_span_back(step: &Step, range: (usize, usize)) -> (usize, usize) {
    let start = step.start;
    let inserted_end = start + step.inserted.len();
    let delta = step.removed.len() as isize - step.inserted.len() as isize;
    let map = |at: usize| {
        if at <= start {
            at
        } else if at >= inserted_end {
            (at as isize + delta) as usize
        } else {
            start + (at - start).min(step.removed.len())
        }
    };
    (map(range.0), map(range.1))
}
