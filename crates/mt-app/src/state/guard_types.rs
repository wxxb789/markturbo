//! The guard card's request and choice types.
//!
//! `state/guard.rs` owns the workflow; these are the values the card and the
//! workflow hand each other, split out so `state.rs` keeps only `AppState`.
//! `state.rs` re-exports them, so `crate::state::GuardRequest` and the
//! sibling slice paths stay the same.

use super::*;

/// One destructive decision the guard is asking about (`ui::notices`).
#[derive(Clone, PartialEq)]
pub struct GuardRequest {
    pub kind: GuardKind,
    pub choice: Signal<GuardChoice>,
    /// A save is going on: the guard's controls wait for it.
    pub busy: Signal<bool>,
    /// Why the guard is still up (a save that could not finish).
    pub notice: Signal<Option<SharedString>>,
    /// The disk version an Overwrite confirmation is bound to, captured when
    /// the card opened; the commit refuses if the disk no longer matches it.
    pub overwrite: Option<SaveAuthorization>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GuardKind {
    CloseTab(u64),
    QuitApp,
    ReloadFromDisk(u64),
    OverwriteDisk(u64),
}

impl GuardKind {
    /// The card's controls, in the order it draws them (`ui::notices`).
    pub fn choices(self) -> &'static [GuardChoice] {
        match self {
            GuardKind::CloseTab(_) | GuardKind::QuitApp => {
                &[GuardChoice::Save, GuardChoice::Discard, GuardChoice::Cancel]
            }
            GuardKind::ReloadFromDisk(_) | GuardKind::OverwriteDisk(_) => {
                &[GuardChoice::Confirm, GuardChoice::Cancel]
            }
        }
    }

    /// The control the keyboard starts on: Cancelling is the default, so the
    /// destructive choice is never one Enter away from the open.
    pub(super) fn default_choice(self) -> GuardChoice {
        self.choices()
            .last()
            .copied()
            .unwrap_or(GuardChoice::Cancel)
    }
}

/// One control of the guard's card: the decision its press takes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GuardChoice {
    /// Save, then close (the close and quit guards offer it).
    Save,
    /// Close without saving.
    Discard,
    /// Take the guard back; nothing changes.
    Cancel,
    /// The card's own action: reload from disk, or overwrite it.
    Confirm,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum SaveAsOutcome {
    Saved(u64),
    Cancelled,
    Failed(SharedString),
}
