//! Application state and the file operations the shell calls.
//!
//! One `AppState` owns the workspace root, the visible tree, open tabs and the
//! one `LoadedFile` per tab. Components hold a clone; every mutable value is a
//! signal so a change reaches only the bindings that read it. The workflows live
//! in the slice submodules below; this file keeps the struct, its construction
//! and the values every slice shares.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use mt_core::{
    Document,
    agent_artifacts::{
        context::{
            CODEX_PROFILE_ID, ContextInput, ProjectTrust, ResolvedContext, SelectedContext, resolve,
        },
        instruction::{self, Instruction},
        package::{ReviewRequestBuildRequest, ReviewTarget, build_review_request},
        skill::{self, Discovery, Skill},
    },
    credentials::{CredentialVault, ResolvedCredential},
    document::io::{
        self, FileStamp, LoadedFile, Newline, SaveAuthorization, SaveError, SourceIdentity,
    },
    model::{
        ConsentCapability, ConsentDecision, ModelCallError, ModelCallFailure, ModelFailureKind,
        ModelRequestDisclosure, OutboundScope, OutboundScopeKind,
    },
    recovery::{
        CheckpointSchedule, RecoveredRecord, RecoveryCheckpoint, RecoveryKey, RecoveryMetadata,
        RecoveryStore,
    },
    review::{
        ArtifactLens, ByteRange, ClarificationPriority, FindingKind, ReviewModelOutput,
        ReviewRequest, ReviewResult, ReviewScope, ReviewSource, ReviewStatus, SkillFilePayload,
        SourceAnchor, SourceLocation, SourceSnapshot,
        provider::{
            PreparedDocumentReviewRequest, PreparedReview, PreparedRevisionRequest,
            REVISION_REQUEST_TIMEOUT, ReviewError, ReviewLanguage, RevisionAnswer, RevisionAnswers,
            RevisionExecutionError,
        },
        revision::{ChangeId, RevisionProposal},
    },
    settings::{Language, RecentTarget, RecentTargetKind, SettingsData, ThemePreference},
    translate::{
        Scope, TRANSLATION_REQUEST_TIMEOUT, TranslationRequest,
        provider::{PreparedTranslation, PreparedTranslationRequest, TranslationError},
    },
    usage::{ReviewDurationBucket, UsageAggregate, UsageEvent, UsageEventKind, UsageStore},
    workspace::{
        WatchIdentity,
        search::{self, Query},
        tree::{self, FileNode},
    },
};
use nsh_base::editor::{Editor, EditorApi, EditorPosition, EditorSelection};
use nsh_core::{
    element::{create_root, sample_easing},
    file_dialog::SaveDialog,
    prelude::*,
};

use crate::{companion::Companion, ui::motion};

mod context;
mod copy;
pub(crate) mod disk;
pub(crate) mod drop;
pub(crate) mod flow_copy;
mod focus;
mod guard;
mod guard_types;
mod layer;
mod manifest;
mod notices;
mod recovery;
mod request;
mod review;
mod revision;
mod revision_ledger;
mod settings;
mod tabs;
mod translation;
mod view;
mod workspace;

pub(crate) use guard_types::SaveAsOutcome;
pub use guard_types::{GuardChoice, GuardKind, GuardRequest};
pub(crate) use layer::ClosedLayer;
pub use manifest::{OutboundConsent, OutboundItem, OutboundOrigin, ReviewScopeChoice};
#[cfg(test)]
pub(crate) use request::RequestPhase;
pub(crate) use request::{PendingConsent, RequestKind, RequestSlot, Ticket, TicketSlot};
pub(crate) use review::ReviewSessionSnapshot;
pub use review::{
    ReviewFailure, ReviewFindingView, ReviewQuestionView, ReviewSection, ReviewUnavailable,
    ReviewView,
};
pub(crate) use revision::{RevisionContext, RevisionDecisions, RevisionSession};
pub use revision::{RevisionHunkView, RevisionQuestionView};
use revision_ledger::{LedgerRefusal, RevisionLedger};
pub(crate) use translation::PendingTranslation;
#[cfg(any(test, feature = "test-vault"))]
pub use translation::translation_superseded;
pub(crate) use view::{FieldSurface, TrackCurve, TrackTween};
#[cfg(any(test, feature = "test-vault"))]
pub use workspace::search_superseded;
pub use workspace::{SearchHit, language_for_path};

static FIRST_LAUNCH_CHECKED: AtomicBool = AtomicBool::new(false);

/// Makes the next app in this process record its opted-in first launch
/// again: the check is once per process, and one test binary links many
/// apps.
#[cfg(any(test, feature = "test-vault"))]
pub(crate) fn reset_first_launch_check() {
    FIRST_LAUNCH_CHECKED.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// The three stops on the document's view track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Edit,
    Split,
    Preview,
}

impl View {
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Edit => Self::Split,
            Self::Split => Self::Preview,
            Self::Preview => Self::Edit,
        }
    }

    pub(crate) fn stop(self) -> f32 {
        match self {
            Self::Edit => 1.0,
            Self::Split => 0.5,
            Self::Preview => 0.0,
        }
    }
}

/// The stored pane, including the compatibility renderer where applicable.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Pane {
    #[default]
    Source,
    Preview,
    Web,
    Split,
    SplitWeb,
}

impl Pane {
    pub fn view(self) -> View {
        match self {
            Self::Source => View::Edit,
            Self::Split | Self::SplitWeb => View::Split,
            Self::Preview | Self::Web => View::Preview,
        }
    }

    pub fn web(self) -> bool {
        matches!(self, Self::Web | Self::SplitWeb)
    }

    pub fn from_view(view: View, web: bool) -> Self {
        match (view, web) {
            (View::Edit, _) => Self::Source,
            (View::Split, false) => Self::Split,
            (View::Split, true) => Self::SplitWeb,
            (View::Preview, false) => Self::Preview,
            (View::Preview, true) => Self::Web,
        }
    }

    pub(crate) fn of(stored: mt_core::settings::DocumentPane) -> Self {
        match stored {
            mt_core::settings::DocumentPane::Source => Pane::Source,
            mt_core::settings::DocumentPane::Preview => Pane::Preview,
            mt_core::settings::DocumentPane::Web => Pane::Web,
            mt_core::settings::DocumentPane::Split => Pane::Split,
            mt_core::settings::DocumentPane::SplitWeb => Pane::SplitWeb,
        }
    }

    #[cfg_attr(test, allow(dead_code))]
    pub(crate) fn stored(self) -> mt_core::settings::DocumentPane {
        match self {
            Pane::Source => mt_core::settings::DocumentPane::Source,
            Pane::Preview => mt_core::settings::DocumentPane::Preview,
            Pane::Web => mt_core::settings::DocumentPane::Web,
            Pane::Split => mt_core::settings::DocumentPane::Split,
            Pane::SplitWeb => mt_core::settings::DocumentPane::SplitWeb,
        }
    }
}

/// One row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
}

/// One open document.
#[derive(Clone)]
pub struct Tab {
    pub id: u64,
    pub path: PathBuf,
    pub title: SharedString,
    pub text: Signal<SharedString>,
    pub dirty: Signal<bool>,
    pub revision: Signal<u64>,
    pub pane: Signal<Pane>,
    // Edit has no compatibility variant in the stored pane enum.
    web_preference: Signal<bool>,
    pub conflict: Signal<bool>,
    /// The file this tab reads is gone from disk (moved or deleted): the
    /// banner offers Save As. Cleared when it appears again.
    pub disk_missing: Signal<bool>,
    pub untitled: bool,
    pub recovery_key: RecoveryKey,
    pub loaded: Rc<RefCell<LoadedFile>>,
    /// The normalized key a watcher event and a drop de-duplication match
    /// this tab by. Rebuilt when a disk snapshot is adopted, because a
    /// symbolic link's resolved target can change then.
    watch: Rc<RefCell<WatchIdentity>>,
    /// The latest Reload this tab asked for: an older request's answer that
    /// comes back later writes nothing.
    reload: TicketSlot,
    /// Advanced by every path that moves this tab's disk baseline: a save, a
    /// confirmation's overwrite, an adoption, or a disk event. A pending read
    /// or confirmation from an older baseline never commits.
    disk_generation: TicketSlot,
    /// Owns the two ticket signals above so closing the tab disposes their
    /// nodes instead of keeping them in the app's graph.
    tickets_owner: Rc<Owner>,
    /// The resolved target the latest disk read saw when it differed from the
    /// adopted identity, normalized. A dirty tab's retargeted link keeps this
    /// target watched until the conflict resolves.
    detected_target: Rc<RefCell<Option<PathBuf>>>,
}

impl Tab {
    pub(crate) fn web_compat(&self) -> bool {
        let pane = self.pane.get();
        if pane.view() == View::Edit {
            self.web_preference.get()
        } else {
            pane.web()
        }
    }

    // The exact spelling only: `Plan.md` and `plan.md` are two documents,
    // even where a case-sensitive directory keeps both.
    fn reads_key_exactly(&self, key: &Path) -> bool {
        !self.untitled
            && (self.watch.borrow().reads_exactly(key)
                || self.detected_target.borrow().as_deref() == Some(key))
    }
}

impl PartialEq for Tab {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

/// One folder open's request ticket and the "Opening folder…" status it wrote,
/// so a cancelled open clears a notice that is still its own and never the
/// newer open's.
#[derive(Clone, Copy)]
struct FolderOpenRequest {
    ticket: Ticket,
    status: Ticket,
}

/// A mounted source editor's handle and the tab it edits.
type SourceEditor = (u64, ComponentRef<Editor>);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StatusSurface {
    Editor,
    Review,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StatusKind {
    Info,
    Success,
    Error,
}

#[derive(Clone)]
pub(crate) struct UndoNotice {
    pub(crate) label: fn(Language) -> &'static str,
    /// Returns a localized failure notice when the reversal could not happen,
    /// so the caller can keep the action live for a retry.
    pub(crate) reverse: Rc<dyn Fn() -> Result<(), SharedString>>,
    pub(crate) commit: Rc<dyn Fn()>,
}

#[derive(Clone, Default)]
pub struct StatusMessage {
    pub(crate) text: SharedString,
    // A live Undo's own result: the status line re-renders it after a
    // language switch, and the hold's end clears it. A newer notice clears
    // this with its own text.
    pub(crate) text_fn: Option<fn(Language) -> &'static str>,
    pub(crate) count: Option<SharedString>,
    pub(crate) action: Option<UndoNotice>,
}

impl PartialEq for StatusMessage {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
            && self.count == other.count
            && self.action.is_some() == other.action.is_some()
    }
}

impl StatusMessage {
    pub(crate) fn plain(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    pub(crate) fn counted(text: impl Into<SharedString>, count: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            count: Some(count.into()),
            ..Self::default()
        }
    }

    pub(crate) fn undoable(
        text: fn(Language) -> &'static str,
        language: Language,
        action: UndoNotice,
    ) -> Self {
        Self {
            text: SharedString::from(text(language)),
            text_fn: Some(text),
            count: None,
            action: Some(action),
        }
    }

    pub(crate) fn text_in(&self, language: Language) -> SharedString {
        match self.text_fn {
            Some(text) => SharedString::from(text(language)),
            None => self.text.clone(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

struct PendingCredentialRemoval {
    target: String,
    captured: Option<ResolvedCredential>,
}

/// The shell's state.
#[derive(Clone)]
pub struct AppState {
    pub root: Signal<Option<PathBuf>>,
    pub entries: Signal<Vec<Entry>>,
    pub tabs: Signal<Vec<Tab>>,
    pub active: Signal<Option<u64>>,
    pub sidebar_open: Signal<bool>,
    pub sidebar_overlay: Signal<bool>,
    pub view_track: Signal<f32>,
    pub status: Signal<StatusMessage>,
    pub(crate) status_surface: Signal<StatusSurface>,
    pub(crate) status_error: Signal<bool>,
    /// Distinguishes notifications even when their text is identical, so an
    /// older fade cannot clear a newer status line.
    pub(crate) status_generation: TicketSlot,
    /// Whether the status line's message holds until the next one (an error,
    /// a refusal, a wait) rather than fading after a moment (something done).
    /// Write both through [`AppState::notify`] and [`AppState::notify_held`].
    pub status_held: Signal<bool>,
    pub search_query: Signal<String>,
    pub search_results: Signal<Vec<SearchHit>>,
    pub search_ran: Signal<bool>,
    pub search_truncated: Signal<bool>,
    pub(crate) palette_open: Signal<bool>,
    /// The Settings page's scroll offset: a language or layout rebuild
    /// restores it instead of snapping back to the top.
    pub(crate) settings_scroll_offset: Rc<Cell<f32>>,
    /// The window `App` declared as the app's main one, kept while its
    /// content renders; the close paths use it so they close that window
    /// instead of the hidden host.
    pub(crate) main_window: Rc<RefCell<Option<nsh_core::element::desktop::WindowRef>>>,
    /// Whether the titlebar menu is open: the first layer of the fixed
    /// Escape order.
    pub title_menu_open: Signal<bool>,
    pub settings: Signal<SettingsData>,
    pub settings_open: Signal<bool>,
    pub settings_credential: Signal<String>,
    pub settings_notice: Signal<SharedString>,
    pub(crate) settings_notice_error: Signal<bool>,
    /// Bumped after a credential is stored or removed, so the settings page
    /// re-reads the credential status: the vault has no signal of its own.
    pub settings_credential_revision: Signal<u64>,
    /// The last credential status and what it was computed for, so a render
    /// that changes nothing about the endpoint does not read the secure store
    /// again; the settings page is the only reader.
    pub(crate) settings_credential_status: Signal<Option<(CredentialStatusKey, CredentialStatus)>>,
    pending_undo: Rc<RefCell<Option<UndoNotice>>>,
    undo_generation: TicketSlot,
    credential_removal_pending: Rc<RefCell<Option<PendingCredentialRemoval>>>,
    settings_base_url_saved: Rc<RefCell<String>>,
    pub usage_counts: Signal<UsageAggregate>,
    pub usage_inspection_open: Signal<bool>,
    pub recovery_records: Signal<Vec<RecoveredRecord>>,
    pub context_open: Signal<bool>,
    pub context_resolved: Signal<Option<ResolvedContext>>,
    pub context_selected: Signal<Vec<usize>>,
    pub context_error: Signal<Option<SharedString>>,
    /// The one Effective Agent Context resolution in flight.
    pub(crate) context_request: RequestSlot<()>,
    pub harness_skills: Signal<Vec<Skill>>,
    pub harness_instructions: Signal<Vec<Instruction>>,
    pub review_open: Signal<bool>,
    /// The one model request waiting for consent — Review, Revision or
    /// Translation. At most one waits: the card is modal, and the kind is
    /// the value's own.
    pub(crate) pending_consent: Signal<Option<PendingConsent>>,
    /// The one Review request in flight, with the tab and source revision
    /// its result binds to.
    pub(crate) review_request: RequestSlot<ReviewOrigin>,
    pub review_view: Signal<Option<ReviewView>>,
    // Whether the shown status line is the Review wait notice, so a freed
    // Review slot clears exactly that notice and no newer one.
    review_wait_notice: Rc<Cell<bool>>,
    /// The source column's camera ([`DocumentFocus`]): the line a docked
    /// surface wants levelled with it. Set it with
    /// [`AppState::focus_document_line`].
    pub document_focus: Signal<DocumentFocus>,
    /// Why the last Review attempt could not be prepared, when it could not:
    /// the field explains it and offers Settings. `None` normally.
    pub review_unavailable: Signal<Option<ReviewUnavailable>>,
    /// The one Translation request in flight; its result binds to the tab
    /// its task captured.
    pub(crate) translation_request: RequestSlot<()>,
    /// Whether the mounted source editor holds the keyboard focus: background
    /// results must not steal it ([`ReviewView`] arrival).
    pub source_editor_focused: Signal<bool>,
    pub revision_questions: Signal<Vec<RevisionQuestionView>>,
    pub revision_hunks: Signal<Vec<RevisionHunkView>>,
    pub revision_status: Signal<Option<SharedString>>,
    pub(crate) revision_status_error: Signal<bool>,
    /// The tab's Revision decision stack and reading position; the shown
    /// copy swaps on a tab switch like the other Revision signals, and the
    /// writes go through [`AppState::revision_decide`] and its siblings.
    pub(crate) revision_decisions: Signal<RevisionDecisions>,
    /// The one Revision request in flight and the tab its answer will write.
    pub(crate) revision_request: RequestSlot<u64>,
    /// How many hunks the last `Done` discarded undecided (never written);
    /// zero when there is nothing to report.
    pub revision_not_applied: Signal<usize>,
    /// The destructive close or quit guard (`ui::notices`): up while a
    /// decision over dirty buffers is waiting.
    pub guard: Signal<Option<GuardRequest>>,
    /// The tab whose disk comparison (`ui::notices`) is open, if any.
    pub conflict_compare: Signal<Option<u64>>,
    /// Which difference the open comparison shows (`ui::notices`).
    pub conflict_difference: Signal<usize>,
    /// The file-on-disk text of each conflicted document (`ui::notices`),
    /// keyed by its tab, with the stamp it was read at: read when the
    /// comparison opens and dropped when a new conflict is noticed. A tab's
    /// entry is ignored while its `conflict` is false.
    pub conflict_disks: Signal<Vec<(u64, String, FileStamp)>>,
    /// The companion CJK face the settings page downloads on request.
    pub companion_font: Companion,
    owner: Owner,
    vault: CredentialVault,
    usage: Rc<RefCell<UsageStore>>,
    /// The non-empty source selection captured, as byte offsets into the
    /// frozen text, when the waiting Review consent was prepared: the
    /// `Selection` scope the card may switch to. `None` offers no selection.
    review_selection: Rc<Cell<Option<(usize, usize)>>>,
    /// The source editor `ui::document` mounted last, with the tab it edits.
    /// Its selection is read live when a Review is prepared. A hidden
    /// editor or one mounted for another tab supplies no selection.
    source_editor: Rc<Cell<Option<SourceEditor>>>,
    review_binding: Rc<RefCell<Option<ReviewOrigin>>>,
    /// The Review session a preparing Review parked: `cancel_review` puts it
    /// back untouched, then recomputes stale against the document.
    review_snapshot: Rc<RefCell<Option<ReviewSessionSnapshot>>>,
    /// The one session record per tab: the finished Review result and its
    /// binding, the field's open state, why a Review could not be prepared,
    /// and the Revision session. The signals above are the active tab's copy;
    /// a tab switch swaps it in, a background tab's answer writes here
    /// without touching what is on screen, and closing a tab drops the one
    /// record ([`AppState::remove_tab_session`]).
    tab_sessions: Rc<RefCell<HashMap<u64, tabs::TabSession>>>,
    revision_context: Rc<RefCell<Option<RevisionContext>>>,
    /// Where the live proposal's hunks sit in its tab's text: the one
    /// authority that writes an accepted change, or takes one back.
    revision_ledger: Rc<RefCell<Option<RevisionLedger>>>,
    recovery: Option<Rc<RecoveryStore>>,
    /// One core-owned checkpoint schedule per dirty tab: the 2 s idle and
    /// 10 s loss-window timing lives in mt-core; the app reports edits and
    /// dispatch outcomes.
    recovery_tracks: Rc<RefCell<HashMap<u64, CheckpointSchedule>>>,
    quit_discarded: Rc<Cell<bool>>,
    chosen_pane: Rc<Cell<Pane>>,
    chosen_web: Rc<Cell<bool>>,
    view_tween: TrackTween,
    /// The document view mounted last and the tab it belongs to: a retry
    /// waits for the tab it was asked to focus, never the ref it replaced.
    document_view: Rc<Cell<Option<(u64, ElementRef)>>>,
    reading_view: Rc<Cell<Option<(u64, ElementRef)>>>,
    /// The active tab awaiting keyboard focus, even if its view mounts
    /// after the frame retries finish.
    pending_editor_focus: Rc<Cell<Option<u64>>>,
    guard_view: Rc<Cell<Option<ElementRef>>>,
    compare_view: Rc<Cell<Option<ElementRef>>>,
    palette_view: Rc<Cell<Option<ElementRef>>>,
    /// The latest folder open's request token: a slower earlier scan must
    /// not commit its root, files, context, recents or status.
    folder_request: TicketSlot,
    /// The latest search's request slot: a slower earlier walk must not
    /// commit its results over a newer query, nor refill a cleared palette.
    search_request: RequestSlot<()>,
    // Shared by the watcher's refresh and Save As: a slower earlier scan of
    // either kind must not commit its entries over a newer one.
    tree_refresh: TicketSlot,
    // The root watch going live re-scans the tree; a document-directory
    // watch-set change re-checks open tabs once their watches are live.
    watcher_generations: Rc<Cell<(u64, u64)>>,
    /// The filesystem watcher, created when the first folder or document
    /// needs one. `None` until then, and after a watcher that could not
    /// start (saves keep their own check).
    watcher: Rc<RefCell<Option<mt_core::workspace::Watcher>>>,
    /// Why live watching is off, when it is: a diagnostic, never a blocking
    /// error. A signal so a surface that shows it re-renders when the
    /// watcher reports a failure after the fact.
    watcher_issue: Signal<Option<String>>,
    /// What a file drag hovering over the window offers; `None` when none is.
    /// The drop screen draws it.
    pub drop_offer: Signal<Option<drop::DropOffer>>,
    /// The document whose disk version was adopted last, with a ticket:
    /// the source editor plays its slip once per new marker.
    pub(crate) reload_slip: Signal<Option<(u64, Ticket)>>,
    slip_generation: TicketSlot,
    #[cfg(test)]
    pub(crate) focus_last: Signal<Option<FocusTarget>>,
    next_id: Rc<Cell<u64>>,
}

/// The source editor's primary selection in the editor's own coordinates:
/// a line from 0 and a column in UTF-16 code units, from where it started
/// (`anchor`) to where the caret is (`head`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SourceSelection {
    anchor: (u32, u32),
    head: (u32, u32),
}

impl SourceSelection {
    /// The selection as a byte range of `text`, ordered and clamped to the
    /// text; `None` when it selects nothing.
    fn byte_range(&self, text: &str) -> Option<(usize, usize)> {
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

/// The tab and source state a prepared Review belongs to.
#[derive(Clone, Copy)]
pub(crate) struct ReviewOrigin {
    tab_id: u64,
    snapshot: SourceSnapshot,
}

/// A request to align one source line with the column's reading position.
/// The request scrolls the source view only; document contents are unchanged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DocumentFocus {
    /// The tab the line belongs to; another tab's request is ignored.
    pub tab: u64,
    /// The line, from 0.
    pub line: u32,
    /// Whether this request may glide; frequent and keyboard navigation cuts.
    pub animated: bool,
    /// Bumped by every request, so asking again for the same line levels it
    /// again.
    pub request: u64,
}

impl AppState {
    /// The state over the platform's secure store; in a test build, over
    /// this process's in-memory store instead (the `test_vault` module).
    pub fn new() -> Self {
        #[cfg(not(any(test, feature = "test-vault")))]
        let vault = CredentialVault::production();
        #[cfg(any(test, feature = "test-vault"))]
        let vault = crate::test_vault::vault();
        Self::build(vault)
    }

    /// The state with the credential vault given: a test passes its own
    /// in-memory vault, so nothing it does can read, write or delete a
    /// credential in the platform's secure store.
    #[cfg(test)]
    pub(crate) fn with_vault(vault: CredentialVault) -> Self {
        Self::build(vault)
    }

    /// The constructor's body, with the one choice a test overrides made a
    /// parameter.
    fn build(vault: CredentialVault) -> Self {
        #[cfg(test)]
        {
            crate::test_env::hermetic();
        }
        let settings = SettingsData::load();
        let chosen_pane = Pane::of(settings.document_pane);
        set_color_scheme(match settings.theme {
            ThemePreference::System => nsh_core::platform::Appearance::System,
            ThemePreference::Light => nsh_core::platform::Appearance::Light,
            ThemePreference::Dark => nsh_core::platform::Appearance::Dark,
        });
        let (recovery, records, notice) = match RecoveryStore::open() {
            Ok((store, _maintenance)) => match store.recover() {
                Ok(scan) => {
                    let notice = (!scan.issues.is_empty()).then(|| {
                        SharedString::from(copy::recovery_records_unread(
                            settings.language,
                            scan.issues.len(),
                        ))
                    });
                    (Some(Rc::new(store)), scan.records, notice)
                }
                Err(error) => (
                    Some(Rc::new(store)),
                    Vec::new(),
                    Some(SharedString::from(copy::recovery_scan_failed(
                        settings.language,
                        &error,
                    ))),
                ),
            },
            Err(error) => (
                None,
                Vec::new(),
                Some(SharedString::from(copy::recovery_unavailable(
                    settings.language,
                    &error,
                ))),
            ),
        };
        // With nothing to report the status line starts empty: the welcome's
        // own choices and its local-only line say how to begin, once.
        let status = StatusMessage::plain(notice.clone().unwrap_or_default());
        let usage = UsageStore::open(settings.usage_metrics_enabled);
        let settings_base_url_saved = Rc::new(RefCell::new(settings.model_base_url.clone()));
        let state = Self {
            owner: Owner::current(),
            root: signal(None),
            entries: signal(Vec::new()),
            tabs: signal(Vec::new()),
            active: signal(None),
            sidebar_open: signal(settings.sidebar_expanded),
            sidebar_overlay: signal(false),
            view_track: signal(chosen_pane.view().stop()),
            status: signal(status),
            status_generation: TicketSlot::new(),
            status_held: signal(notice.is_some()),
            status_surface: signal(StatusSurface::Editor),
            status_error: signal(notice.is_some()),
            search_query: signal(String::new()),
            search_results: signal(Vec::new()),
            search_ran: signal(false),
            search_truncated: signal(false),
            palette_open: signal(false),
            main_window: Rc::new(RefCell::new(None)),
            title_menu_open: signal(false),
            settings: signal(settings),
            settings_open: signal(false),
            settings_credential: signal(String::new()),
            settings_notice: signal(SharedString::from("")),
            settings_notice_error: signal(false),
            settings_credential_revision: signal(0_u64),
            settings_credential_status: signal(None),
            pending_undo: Rc::new(RefCell::new(None)),
            undo_generation: TicketSlot::new(),
            credential_removal_pending: Rc::new(RefCell::new(None)),
            settings_base_url_saved,
            usage_counts: signal(UsageAggregate::default()),
            usage_inspection_open: signal(false),
            recovery_records: signal(records),
            context_open: signal(false),
            context_resolved: signal(None),
            context_selected: signal(Vec::new()),
            context_error: signal(None),
            context_request: RequestSlot::new(),
            harness_skills: signal(Vec::new()),
            harness_instructions: signal(Vec::new()),
            review_open: signal(false),
            pending_consent: signal_with(None, SignalEquals::Never),
            review_view: signal(None),
            review_request: RequestSlot::new(),
            review_wait_notice: Rc::new(Cell::new(false)),
            document_focus: signal(DocumentFocus::default()),
            review_unavailable: signal(None),
            translation_request: RequestSlot::new(),
            source_editor_focused: signal(false),
            revision_questions: signal(Vec::new()),
            revision_hunks: signal(Vec::new()),
            revision_status: signal(None),
            revision_status_error: signal(false),
            revision_decisions: signal(RevisionDecisions::default()),
            revision_request: RequestSlot::new(),
            revision_not_applied: signal(0),
            vault,
            guard: signal(None),
            conflict_compare: signal(None),
            conflict_difference: signal(0),
            conflict_disks: signal(Vec::new()),
            companion_font: Companion::new(),
            usage: Rc::new(RefCell::new(usage)),
            review_selection: Rc::new(Cell::new(None)),
            source_editor: Rc::new(Cell::new(None)),
            document_view: Rc::new(Cell::new(None)),
            reading_view: Rc::new(Cell::new(None)),
            pending_editor_focus: Rc::new(Cell::new(None)),
            review_binding: Rc::new(RefCell::new(None)),
            tab_sessions: Rc::new(RefCell::new(HashMap::new())),
            revision_context: Rc::new(RefCell::new(None)),
            review_snapshot: Rc::new(RefCell::new(None)),
            revision_ledger: Rc::new(RefCell::new(None)),
            recovery,
            recovery_tracks: Rc::new(RefCell::new(HashMap::new())),
            quit_discarded: Rc::new(Cell::new(false)),
            chosen_pane: Rc::new(Cell::new(chosen_pane)),
            chosen_web: Rc::new(Cell::new(chosen_pane.web())),
            view_tween: TrackTween::default(),
            guard_view: Rc::new(Cell::new(None)),
            compare_view: Rc::new(Cell::new(None)),
            palette_view: Rc::new(Cell::new(None)),
            settings_scroll_offset: Rc::new(Cell::new(0.0)),
            folder_request: TicketSlot::new(),
            search_request: RequestSlot::new(),
            tree_refresh: TicketSlot::new(),
            watcher_generations: Rc::new(Cell::new((0, 0))),
            watcher: Rc::new(RefCell::new(None)),
            watcher_issue: signal(None),
            drop_offer: signal(None),
            reload_slip: signal(None),
            slip_generation: TicketSlot::new(),
            #[cfg(test)]
            focus_last: signal(None),
            next_id: Rc::new(Cell::new(1)),
        };
        state.observe_view_stop();
        state.record_first_launch();
        state
    }

    /// Run app-owned async work with the window's lifetime. A `spawn` from a
    /// button handler otherwise inherits that transient element owner and is
    /// cancelled as soon as the handler's view is replaced.
    pub(crate) fn spawn_task<F>(&self, future: F)
    where
        F: Future<Output = ()> + 'static,
    {
        self.owner.run(|| {
            spawn(future);
        });
    }

    /// Run `f` under the state's own owner: what it makes (a new tab's
    /// signals, a new guard's) then belongs to the app, not to the element
    /// whose handler asked. A handler in a row that the action itself
    /// removes (a recovered record's Restore) would otherwise take the
    /// document's signals down with its owner.
    pub fn owned<R>(&self, f: impl FnOnce() -> R) -> R {
        self.owner.run(f)
    }

    pub fn set_active(&self, id: u64) {
        let previous = self.active.get();
        let changed = previous != Some(id);
        if changed {
            self.pending_editor_focus.set(None);
            self.reset_context();
        }
        if changed && let Some(previous) = previous {
            // A tab still open keeps its session; one that is gone already
            // had its record dropped.
            if self.tabs.get().iter().any(|tab| tab.id == previous) {
                self.store_shown_tab_session(previous);
            }
            // The destination's own open state; a first activation keeps
            // what is on screen (a probe may have opened the field).
            self.load_review_open(id);
        }
        self.active.set(Some(id));
        if changed {
            self.load_tab_session(id);
        }
        if changed && self.context_open.get() {
            self.refresh_context();
        }
        self.sync_undo_surface();
    }
}

pub(crate) fn model_base_url_valid(settings: &SettingsData) -> bool {
    let raw = settings.model_base_url.trim();
    if raw.is_empty() {
        return true;
    }
    let provider = mt_core::model::Provider::from_key(settings.model_provider.trim())
        .unwrap_or(mt_core::model::Provider::OpenAiChat);
    mt_core::model::EndpointIdentity::parse(provider, Some(raw)).is_ok()
}

/// The settings [`AppState::credential_status_cached`] depends on: the wire
/// format, the base URL, the endpoint's environment authorization, and the
/// credential revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CredentialStatusKey {
    provider: String,
    base_url: String,
    environment_identity: String,
    revision: u64,
}

/// How the configured endpoint's model credential resolves right now, as the
/// settings page's status line says it. Never carries the key itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialStatus {
    /// No usable endpoint: no wire format chosen, or the base URL is invalid.
    Unconfigured,
    /// A wire format and endpoint are set, but no key is available.
    Missing,
    /// A key held for this process only.
    Session,
    /// A key in the platform's secure store (Windows Credential Manager).
    Stored,
    /// A key from the provider's environment variable.
    Environment,
    /// The secure store could not be read.
    Unavailable,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

fn scan_workspace_entries(path: &Path) -> std::io::Result<(PathBuf, Vec<Entry>)> {
    #[cfg(any(test, feature = "test-vault"))]
    crate::test_vault::wait_for_read(path);
    let root = mt_core::workspace::long_path(path);
    let nodes = tree::read_dir_deep(&root, 4)?;
    #[cfg(any(test, feature = "test-vault"))]
    crate::test_vault::wait_for_commit(path);
    let mut entries = Vec::new();
    flatten(&nodes, 0, &mut entries);
    Ok((root, entries))
}

fn flatten(nodes: &[FileNode], depth: usize, out: &mut Vec<Entry>) {
    for node in nodes {
        out.push(Entry {
            path: node.path.clone(),
            name: node.name.clone(),
            depth,
            is_dir: node.is_dir,
        });
        if node.is_dir {
            flatten(&node.children, depth + 1, out);
        }
    }
}

/// The mounted editor's place in `tab`: its caret and selection in
/// line/column terms, the scroll offset it was read at, and whether the
/// caret was visible then — a reader who scrolled away keeps the viewport.
struct EditorAnchor {
    editor: ComponentRef<Editor>,
    selections: Vec<EditorSelection>,
    scroll: Point<Points>,
    caret_visible: bool,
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
fn restore_editor_anchor(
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
        if revision.get_untracked() != version {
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

/// The one absolute spelling the app registers and matches paths by: a path
/// already absolute is unchanged, and a relative one joins the process's
/// current directory, as `MARKTURBO_OPEN=notes` names one.
fn absolute_path(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

/// What the last local focus move handed the keyboard to, for the lib tests:
/// one per app, so parallel tests cannot see each other's focus.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FocusTarget {
    Editor,
    Document(u64),
    Guard,
    Palette,
    Compare,
}

#[cfg(test)]
mod tests;
