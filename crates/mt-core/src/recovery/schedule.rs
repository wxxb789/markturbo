//! Pure recovery checkpoint timing.
//!
//! A caller keeps one [`CheckpointSchedule`] per dirty buffer and reports every
//! dispatch outcome; the store never reads wall-clock state itself.

use super::*;

/// Immutable timing contract for one dispatched recovery checkpoint.
///
/// A caller keeps this with its in-flight snapshot, then reports the outcome
/// with one of the corresponding [`CheckpointSchedule`] methods. The durable
/// deadline is intentionally based on dispatch rather than completion: a slow
/// write must not postpone the next recovery cadence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckpointAttemptTiming {
    pub snapshot_at: Instant,
    pub oldest_covered_edit: Option<Instant>,
    pub durable_complete_by: Instant,
    previous_dispatch: Option<Instant>,
}

/// Pure timing state for recovery checkpoints.
#[derive(Debug, Default)]
pub struct CheckpointSchedule {
    dirty: bool,
    last_uncovered_edit: Option<Instant>,
    pub(super) oldest_uncovered_edit: Option<Instant>,
    last_dispatch: Option<Instant>,
    failure_retry_not_before: Option<Instant>,
    fresh_commit_budget_on_next_dispatch: bool,
}

impl CheckpointSchedule {
    pub fn mark_dirty(&mut self, now: Instant) {
        self.dirty = true;
        self.last_uncovered_edit = Some(now);
        self.oldest_uncovered_edit.get_or_insert(now);
    }

    pub fn mark_clean(&mut self) {
        *self = Self::default();
    }

    /// Start periodic refresh timing from a checkpoint that is already durable.
    pub fn mark_durable_baseline(&mut self, now: Instant) {
        self.dirty = true;
        self.last_uncovered_edit = None;
        self.oldest_uncovered_edit = None;
        self.last_dispatch = Some(now);
        self.failure_retry_not_before = None;
        self.fresh_commit_budget_on_next_dispatch = false;
    }

    /// Capture the coverage boundary immediately before the caller snapshots
    /// text for background persistence. The dispatch covers every edit at or
    /// before `now`: the next deadline stays `MAX_LOSS_WINDOW` away until a
    /// new edit arrives, and an outcome that wrote nothing restores the
    /// coverage.
    pub fn checkpoint_dispatched(&mut self, now: Instant) -> Option<CheckpointAttemptTiming> {
        if !self.dirty {
            return None;
        }
        let oldest_covered_edit = self.oldest_uncovered_edit.take();
        self.last_uncovered_edit = None;
        let durable_complete_by = if self.fresh_commit_budget_on_next_dispatch {
            now + CHECKPOINT_COMMIT_BUDGET
        } else {
            oldest_covered_edit.map_or(now + CHECKPOINT_COMMIT_BUDGET, |edit| {
                (edit + MAX_LOSS_WINDOW).min(now + CHECKPOINT_COMMIT_BUDGET)
            })
        };
        let timing = CheckpointAttemptTiming {
            snapshot_at: now,
            oldest_covered_edit,
            durable_complete_by,
            previous_dispatch: self.last_dispatch,
        };
        self.last_dispatch = Some(now);
        self.failure_retry_not_before = None;
        self.fresh_commit_budget_on_next_dispatch = false;
        Some(timing)
    }

    /// Record a durable write for exactly the work covered by `timing`.
    pub fn checkpoint_written(&mut self, _timing: CheckpointAttemptTiming) {
        self.failure_retry_not_before = None;
    }

    /// Restore covered edits after a stale result. This is due immediately if
    /// its original deadline has already passed.
    pub fn checkpoint_superseded(&mut self, timing: CheckpointAttemptTiming) {
        self.restore_coverage(timing);
        self.last_dispatch = timing.previous_dispatch;
        self.failure_retry_not_before = None;
    }

    /// Restore covered edits after a failed write, but delay the retry enough
    /// to prevent a timer-driven busy loop.
    pub fn checkpoint_failed(&mut self, timing: CheckpointAttemptTiming, now: Instant) {
        self.restore_coverage(timing);
        self.last_dispatch = timing.previous_dispatch;
        self.failure_retry_not_before = Some(now + CHECKPOINT_RETRY_DELAY);
    }

    /// Restore covered edits after cancellation without acknowledging a
    /// durable checkpoint. Cancellation shares the failure retry throttle so
    /// a timer cannot immediately dispatch another cancelled attempt.
    pub fn checkpoint_cancelled(&mut self, timing: CheckpointAttemptTiming, now: Instant) {
        self.checkpoint_failed(timing, now);
    }

    /// Retry after the product loss-window deadline has already been missed.
    ///
    /// The uncovered edits remain pending, but their original deadline cannot
    /// be reused: it is already in the past and would cancel every retry before
    /// it could commit. The next dispatch therefore receives one fresh
    /// operational commit budget while the caller keeps the visible warning.
    pub fn checkpoint_deadline_missed(&mut self, timing: CheckpointAttemptTiming, now: Instant) {
        self.last_dispatch = timing.previous_dispatch;
        if self.oldest_uncovered_edit.is_some() {
            // A later edit still owns a valid loss-window deadline. The next
            // snapshot includes the entire buffer, so restoring the already
            // missed edit timestamp would only make that retry impossible.
            self.failure_retry_not_before = None;
            self.fresh_commit_budget_on_next_dispatch = false;
        } else {
            self.restore_coverage(timing);
            self.failure_retry_not_before = Some(now + CHECKPOINT_RETRY_DELAY);
            self.fresh_commit_budget_on_next_dispatch = true;
        }
    }

    pub fn is_due(&self, now: Instant) -> bool {
        self.next_deadline().is_some_and(|deadline| now >= deadline)
    }

    /// The next instant a checkpoint is due: at once for a dirty buffer with no
    /// durable checkpoint yet; otherwise 2 s after the last uncovered edit or
    /// 10 s after the last dispatch, whichever comes first. A failed or
    /// cancelled dispatch delays the retry (`checkpoint_failed`).
    pub fn next_deadline(&self) -> Option<Instant> {
        if !self.dirty {
            return None;
        }
        let deadline = match self.last_dispatch {
            None => self.last_uncovered_edit?,
            Some(dispatch) => match self.last_uncovered_edit {
                Some(edit) => (edit + IDLE_CHECKPOINT_DELAY).min(dispatch + MAX_LOSS_WINDOW),
                None => dispatch + MAX_LOSS_WINDOW,
            },
        };
        Some(
            self.failure_retry_not_before
                .map_or(deadline, |retry| deadline.max(retry)),
        )
    }

    fn restore_coverage(&mut self, timing: CheckpointAttemptTiming) {
        if !self.dirty {
            return;
        }
        let Some(covered) = timing.oldest_covered_edit else {
            return;
        };
        self.last_uncovered_edit = Some(
            self.last_uncovered_edit
                .map_or(covered, |existing| existing.min(covered)),
        );
        self.oldest_uncovered_edit = Some(
            self.oldest_uncovered_edit
                .map_or(covered, |existing| existing.min(covered)),
        );
    }
}
