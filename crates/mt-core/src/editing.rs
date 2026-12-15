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
        self.redo.clear();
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
        self.redo.clear();
        let (start, removed, inserted) = diff_span(before, after);
        self.push_step(Some(change_id), start, removed, inserted);
        true
    }

    /// Follow a Revision revert of change `change_id` from `before` to
    /// `after`: remove the step its accept wrote and rebase the edits made
    /// since, so walking the tab's history can never replay the reverted
    /// change. Returns whether an accept step was removed.
    pub fn revert_revision(&mut self, change_id: u32, before: &str, after: &str) -> bool {
        if before == after {
            return false;
        }
        self.redo.clear();
        let (start, old_end, new_end) = span_between(before, after);
        let Some(index) = self
            .steps
            .iter()
            .rposition(|step| step.revision == Some(change_id))
        else {
            return false;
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
        for step in newer {
            let end = step.start + step.inserted.len();
            if end <= start {
                self.steps.push_back(step);
            } else if step.start >= old_end {
                let mut step = step;
                step.start = step.start - old_end + new_end;
                self.steps.push_back(step);
            } else {
                // The revert replaced bytes this edit covered: it can no
                // longer be taken back, and keeping it would point at text
                // that is gone.
                self.bytes = self.bytes.saturating_sub(step.stored_bytes());
            }
        }
        true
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
        self.evict();
    }

    fn coalesce(&mut self, start: usize, removed: &str, inserted: &str) -> bool {
        if !removed.is_empty() || inserted.is_empty() {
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

    /// Forget every step and mark the current (empty) position as the file's:
    /// what adopting a disk version leaves, so undo cannot resurrect bytes the
    /// reload replaced.
    pub fn reset(&mut self) {
        self.steps.clear();
        self.redo.clear();
        self.bytes = 0;
        self.clean = Some(self.position_serial());
    }

    /// Forget every step and mark the buffer as differing from disk: what a
    /// recovered buffer holds before its first save.
    pub fn reset_dirty(&mut self) {
        self.steps.clear();
        self.redo.clear();
        self.bytes = 0;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(history: &mut EditHistory, text: &str, additions: &[&str]) -> String {
        let mut current = text.to_owned();
        for addition in additions {
            let mut next = current.clone();
            next.push_str(addition);
            history.record(&current, &next);
            current = next;
        }
        current
    }

    #[test]
    fn multi_step_undo_and_redo_walk_the_history() {
        let mut history = EditHistory::new();
        let first = typed(&mut history, "alpha\n", &["beta "]);
        let second = typed(&mut history, &first, &["gamma "]);
        let third = typed(&mut history, &second, &["delta "]);
        assert_eq!(third, "alpha\nbeta gamma delta ");
        assert_eq!(history.undo_len(), 3, "one step per edit");
        assert!(!history.is_clean(), "unsaved edits are dirty");
        history.mark_clean();
        assert!(history.is_clean(), "the save at the newest edit is clean");

        let back = history.undo(&third).expect("the last step").text;
        assert_eq!(back, "alpha\nbeta gamma ");
        let back = history.undo(&back).expect("the next step").text;
        assert_eq!(back, "alpha\nbeta ");
        let back = history.undo(&back).expect("the next step").text;
        assert_eq!(back, "alpha\n");
        assert_eq!(history.undo_len(), 0);
        assert!(
            !history.is_clean(),
            "undoing past the save leaves the buffer unlike disk"
        );

        let mut forward = back;
        for expected in [
            "alpha\nbeta ",
            "alpha\nbeta gamma ",
            "alpha\nbeta gamma delta ",
        ] {
            forward = history.redo(&forward).expect("a redo step").text;
            assert_eq!(forward, expected);
        }
        assert!(history.is_clean(), "the walk returned to the clean state");
    }

    #[test]
    fn a_typed_run_coalesces_until_a_new_line_or_another_edit() {
        let mut history = EditHistory::new();
        let typed_text = typed(&mut history, "a", &["b", "c", "d"]);
        assert_eq!(typed_text, "abcd");
        assert_eq!(history.undo_len(), 1, "the run is one step");
        let back = history.undo(&typed_text).expect("undo the run").text;
        assert_eq!(back, "a");
        assert_eq!(history.redo_len(), 1);

        let mut line = EditHistory::new();
        let typed_text = typed(&mut line, "", &["a", "b", "c"]);
        assert_eq!(typed_text, "abc");
        line.record("abc", "abc\n");
        line.record("abc\n", "abc\nd");
        assert_eq!(line.undo_len(), 3, "the new line starts another step");
    }

    #[test]
    fn a_new_edit_truncates_the_redo_steps() {
        let mut history = EditHistory::new();
        let one = typed(&mut history, "one", &[" two"]);
        let back = history.undo(&one).expect("undo").text;
        assert_eq!(back, "one");
        assert_eq!(history.redo_len(), 1);

        let mut replaced = back.clone();
        replaced.push('!');
        history.record(&back, &replaced);
        assert_eq!(history.redo_len(), 0, "the abandoned branch is gone");
        assert!(history.redo(&replaced).is_none());
    }

    #[test]
    fn a_clean_mark_tracks_the_saved_position_and_dirty_past_it() {
        let mut history = EditHistory::new();
        assert!(history.is_clean(), "a fresh history matches disk");
        let typed_text = typed(&mut history, "rule\n", &["text"]);
        assert!(!history.is_clean(), "an unsaved edit is dirty");
        history.mark_clean();
        assert!(history.is_clean(), "the save at this position is clean");

        let mut after_save = typed_text.clone();
        after_save.push('!');
        history.record(&typed_text, &after_save);
        assert!(!history.is_clean(), "an edit after the save is dirty");
        let undone = history.undo(&after_save).expect("undo the later edit").text;
        assert!(history.is_clean(), "undoing back to the save is clean");
        let past_save = history.undo(&undone).expect("undo the saved edit").text;
        assert_eq!(past_save, "rule\n");
        assert!(
            !history.is_clean(),
            "undoing past the save leaves the buffer unlike disk"
        );
    }

    #[test]
    fn the_loop_bounds_drop_old_steps_and_keep_the_newest() {
        let mut history = EditHistory::with_limits(2, 1024);
        history.record("", "aa");
        history.record("aa", "aabb");
        history.record("aabb", "aabbcc");
        assert_eq!(history.undo_len(), 2, "the oldest step is evicted");
        let back = history.undo("aabbcc").expect("undo cc").text;
        assert_eq!(back, "aabb");
        let back = history.undo(&back).expect("undo bb").text;
        assert_eq!(back, "aa");
        assert!(
            history.undo(&back).is_none(),
            "the evicted insertion cannot be taken back"
        );

        let mut bytes = EditHistory::with_limits(100, 4);
        let long = "0123456789";
        bytes.record("", long);
        assert_eq!(bytes.undo_len(), 1, "the newest step survives its own size");
        let short = format!("{long}xy");
        bytes.record(long, &short);
        assert_eq!(bytes.undo_len(), 1, "the older step is evicted");
    }

    #[test]
    fn reset_clears_every_step_and_forgets_a_recovered_dirty_buffer() {
        let mut history = EditHistory::new();
        let typed_text = typed(&mut history, "a\n", &["b"]);
        let back = history.undo(&typed_text).expect("undo").text;
        assert_eq!(history.redo_len(), 1);
        history.reset();
        assert_eq!(history.undo_len(), 0);
        assert_eq!(history.redo_len(), 0);
        assert!(
            history.undo(&back).is_none(),
            "reload leaves nothing to undo"
        );
        assert!(history.is_clean(), "the adopted text matches disk");

        history.reset_dirty();
        assert!(!history.is_clean(), "a recovered buffer is dirty");
        assert!(
            history.has_state(),
            "a dirty buffer keeps its record even with no step"
        );
        history.reset();
        assert!(!history.has_state(), "a clean empty history is not kept");
    }

    #[test]
    fn a_step_whose_bytes_moved_is_refused_without_changing_the_history() {
        let mut history = EditHistory::new();
        assert_eq!(typed(&mut history, "abc", &["d"]), "abcd");
        let moved = "xabc";
        assert!(
            history.undo(moved).is_none(),
            "the bytes are not where left"
        );
        assert_eq!(history.undo_len(), 1, "the refused undo keeps the step");
        assert_eq!(history.redo_len(), 0);
    }

    #[test]
    fn multi_character_edits_record_one_span_each() {
        let mut history = EditHistory::new();
        history.record("alpha beta\n", "alpha BETA!\n");
        let one = "alpha BETA!\ngamma";
        history.record("alpha BETA!\n", one);
        assert_eq!(history.undo_len(), 2);
        let back = history.undo(one).expect("undo the insertion").text;
        assert_eq!(back, "alpha BETA!\n");
        let back = history.undo(&back).expect("undo the replacement").text;
        assert_eq!(back, "alpha beta\n");
    }

    #[test]
    fn coalesced_growth_evicts_older_steps_past_the_byte_limit() {
        let mut history = EditHistory::with_limits(10, 6);
        history.record("", "aa");
        history.record("aa", "aabb");
        let text = typed(&mut history, "aabb", &["c", "d", "e"]);
        assert_eq!(text, "aabbcde");
        assert_eq!(
            history.undo_len(),
            1,
            "coalesced growth past max_bytes evicts older steps"
        );
    }

    #[test]
    fn a_revision_accept_is_its_own_step_and_a_revert_removes_it() {
        let mut history = EditHistory::new();
        assert_eq!(
            typed(&mut history, "alpha\n", &["manual\n"]),
            "alpha\nmanual\n"
        );
        assert!(history.record_revision(7, "alpha\nmanual\n", "alpha\nAI\nmanual\n"));
        let later = "alpha\nAI\nmanual\nlater\n";
        history.record("alpha\nAI\nmanual\n", later);
        history.mark_clean();
        assert_eq!(history.undo_len(), 3, "typing never merges into an accept");

        let reverted = "alpha\nmanual\nlater\n";
        assert!(history.revert_revision(7, later, reverted));
        assert!(
            !history.is_clean(),
            "the saved text held the accepted change the revert took back"
        );
        let back = history.undo(reverted).expect("the later edit still undoes");
        assert_eq!(back.text, "alpha\nmanual\n");
        let back = history
            .undo(&back.text)
            .expect("the manual edit still undoes");
        assert_eq!(back.text, "alpha\n");
        assert!(
            history.undo(&back.text).is_none(),
            "nothing replays the reverted accept"
        );
    }

    #[test]
    fn reverting_an_accept_with_nothing_after_it_leaves_no_undo_step() {
        let mut history = EditHistory::new();
        history.record_revision(3, "compiles but\n", "compiles, but\n");
        assert_eq!(history.undo_len(), 1);
        assert!(history.revert_revision(3, "compiles, but\n", "compiles but\n"));
        assert_eq!(history.undo_len(), 0);
        assert!(history.undo("compiles but\n").is_none());
    }
}
