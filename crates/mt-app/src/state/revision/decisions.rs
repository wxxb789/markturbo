//! Pure Revision decision stack and reading-position state machine bound to a
//! proposal's content identity.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

use super::RevisionHunkView;

/// One decision on one change, oldest first; the last record of a change id
/// is what it is decided as, and `current_before` restores the reading
/// position on `Undo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RevisionDecision {
    change_id: u32,
    accepted: bool,
    current_before: usize,
}

/// One tab's Revision decisions between rebuilds: which proposal they belong
/// to and which hunk holds the reading position. A proposal is its hunks'
/// content, so a new or re-rolled one never inherits a decision.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RevisionDecisions {
    proposal: u64,
    current: usize,
    decisions: Vec<RevisionDecision>,
}

impl RevisionDecisions {
    /// A fresh set bound to `hunks`' proposal.
    pub(super) fn for_proposal(hunks: &[RevisionHunkView]) -> RevisionDecisions {
        RevisionDecisions {
            proposal: proposal_id(hunks),
            ..RevisionDecisions::default()
        }
    }

    /// This set, made for `hunks`: a reset one when they are not the proposal
    /// it belongs to (a new run, whose outcome is the user's to see).
    pub(crate) fn synced(&self, hunks: &[RevisionHunkView]) -> RevisionDecisions {
        if self.proposal == proposal_id(hunks) {
            self.clone()
        } else {
            Self::for_proposal(hunks)
        }
    }

    pub(super) fn proposal(&self) -> u64 {
        self.proposal
    }

    /// The hunk in the reading position, clamped to the proposal.
    pub(crate) fn current(&self, hunks: &[RevisionHunkView]) -> Option<usize> {
        (!hunks.is_empty()).then(|| self.current.min(hunks.len() - 1))
    }

    /// What the change is decided as, if it is.
    pub(crate) fn decision(&self, change_id: u32) -> Option<bool> {
        self.decisions
            .iter()
            .rev()
            .find(|decision| decision.change_id == change_id)
            .map(|decision| decision.accepted)
    }

    /// Whether the hunk at `index` has a decided change.
    pub(crate) fn decided(&self, hunks: &[RevisionHunkView], index: usize) -> bool {
        hunks
            .get(index)
            .is_some_and(|hunk| self.decision(hunk.change_id).is_some())
    }

    /// The index of the hunk in the reading position: the field docks the
    /// current hunk whether or not it is decided, so nothing is ever decided
    /// without being on screen.
    pub(crate) fn docked(&self, hunks: &[RevisionHunkView]) -> Option<usize> {
        self.current(hunks)
    }

    /// Whether the docked hunk is one whose change is still to be judged —
    /// the only thing that stays HOT.
    pub(crate) fn undecided(&self, hunks: &[RevisionHunkView]) -> bool {
        self.docked(hunks)
            .is_some_and(|index| !self.decided(hunks, index))
    }

    /// Whether any decision was recorded (the `Undo` control).
    pub(crate) fn has_decisions(&self) -> bool {
        !self.decisions.is_empty()
    }

    /// Record a decision about the hunk at `index`, keeping the reading
    /// position on it (the docked proposal extinguishes first; [`advance`]
    /// then brings the next undecided hunk forward).
    ///
    /// [`advance`]: RevisionDecisions::advance
    pub(super) fn record(&mut self, hunks: &[RevisionHunkView], index: usize, accepted: bool) {
        let Some(hunk) = hunks.get(index) else {
            return;
        };
        self.decisions.push(RevisionDecision {
            change_id: hunk.change_id,
            accepted,
            current_before: self.current,
        });
        self.current = index;
    }

    /// Move the reading position to the next undecided hunk after `from`
    /// (wrapping, so hunks left undecided above are still reached), else keep
    /// it on `from`.
    pub(super) fn advance(&mut self, hunks: &[RevisionHunkView], from: usize) {
        let next = (from + 1..hunks.len())
            .chain(0..from.min(hunks.len()))
            .find(|&index| !self.decided(hunks, index));
        match next {
            Some(next) => self.current = next,
            None if !hunks.is_empty() => self.current = from.min(hunks.len() - 1),
            None => {}
        }
    }

    /// Advance after the extinguish delay only if this set still belongs to
    /// `proposal` and its reading position stayed on `decided`.
    pub(super) fn advance_if_still_at(
        &self,
        hunks: &[RevisionHunkView],
        proposal: u64,
        decided: usize,
    ) -> Option<Self> {
        if self.proposal != proposal || self.current != decided {
            return None;
        }
        let mut synced = self.synced(hunks);
        synced.advance(hunks, decided);
        Some(synced)
    }

    /// Move the reading position by `step` hunks, returning whether a valid
    /// proposal was present.
    pub(super) fn move_by(&mut self, hunks: &[RevisionHunkView], step: isize) -> bool {
        let Some(current) = self.current(hunks) else {
            return false;
        };
        let last = hunks.len() as isize - 1;
        self.current = (current as isize + step).clamp(0, last) as usize;
        true
    }

    /// Move the reading position to `index`, returning whether it changed.
    pub(super) fn move_to(&mut self, hunks: &[RevisionHunkView], index: usize) -> bool {
        let Some(current) = self.current(hunks) else {
            return false;
        };
        let target = index.min(hunks.len() - 1);
        if target == current {
            return false;
        }
        self.current = target;
        true
    }

    /// Take the last decision back: the change returns to what it was decided
    /// as before it, and the reading position to where it was.
    pub(super) fn undo(&mut self) -> Option<u32> {
        let decision = self.decisions.pop()?;
        self.current = decision.current_before;
        Some(decision.change_id)
    }

    /// The decided hunk count and the hunk count.
    pub(crate) fn counts(&self, hunks: &[RevisionHunkView]) -> (usize, usize) {
        let decided = hunks
            .iter()
            .filter(|hunk| self.decision(hunk.change_id).is_some())
            .count();
        (decided, hunks.len())
    }
}

/// The identity of a proposal: its hunks' content.
fn proposal_id(hunks: &[RevisionHunkView]) -> u64 {
    let mut hasher = DefaultHasher::new();
    hunks.len().hash(&mut hasher);
    for hunk in hunks {
        hunk.ordinal.hash(&mut hasher);
        hunk.change_id.hash(&mut hasher);
        hunk.before.hash(&mut hasher);
        hunk.after.hash(&mut hasher);
        hunk.rationale.hash(&mut hasher);
    }
    hasher.finish()
}
