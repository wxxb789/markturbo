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
        inventory::{self, Artifact},
        package::{ReviewRequestBuildRequest, ReviewTarget, build_review_request},
        skill::{self, Discovery, DiscoveryCache, Skill},
    },
    credentials::{CredentialVault, ResolvedCredential},
    document::io::{
        self, FileStamp, LoadedFile, Newline, SaveAuthorization, SaveError, SourceIdentity,
    },
    editing::EditHistory,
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
        TRANSLATION_REQUEST_TIMEOUT,
        cache::TranslationCache,
        provider::{
            PreparedTranslation, PreparedTranslationRequest, TranslationError, TranslationIdentity,
        },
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

mod agent_edit;
mod artifacts;
mod bilingual;
mod context;
mod copy;
pub(crate) mod disk;
pub(crate) mod drop;
mod editor_bridge;
pub(crate) mod flow_copy;
mod focus;
mod guard;
mod guard_types;
mod layer;
mod manifest;
mod notices;
mod reading;
mod recovery;
mod request;
mod review;
mod revision;
mod revision_ledger;
mod settings;
mod tabs;
mod translation;
mod types;
mod undo;
mod view;
mod workspace;

pub use agent_edit::AgentEditView;
pub(crate) use agent_edit::{AgentEditOrigin, PendingAgentEdit};
#[cfg(test)]
pub(crate) use bilingual::set_translation_service_for_test;
pub use bilingual::{BilingualBlockView, BilingualView};
pub(crate) use bilingual::{BilingualFacts, BilingualScroll, BilingualSide};
use editor_bridge::{EditorAnchor, SourceSelection};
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
#[cfg(test)]
pub(crate) use types::FocusTarget;
pub use types::{CredentialStatus, DocumentFocus, Entry, Pane, StatusMessage, Tab, View};
pub(crate) use types::{
    CredentialStatusKey, ReviewOrigin, StatusKind, StatusSurface, UndoNotice, model_base_url_valid,
};
use types::{FolderOpenRequest, PendingCredentialRemoval, SourceEditor};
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
    /// The non-destructive bilingual reading surface; `None` when it is closed.
    pub bilingual: Signal<Option<BilingualView>>,
    pub(crate) bilingual_scroll: BilingualScroll,
    /// Opened lazily so a launch that never translates creates no cache file.
    translation_cache: Rc<RefCell<Option<TranslationCache>>>,
    /// A deterministic translation service installed by a headless test.
    #[cfg(test)]
    pub(crate) translation_fake:
        Rc<RefCell<Option<Arc<dyn mt_core::translate::TranslationService>>>>,
    pub context_resolved: Signal<Option<ResolvedContext>>,
    pub context_selected: Signal<Vec<usize>>,
    pub context_error: Signal<Option<SharedString>>,
    /// The one Effective Agent Context resolution in flight.
    pub(crate) context_request: RequestSlot<()>,
    pub harness_skills: Signal<Vec<Skill>>,
    pub harness_instructions: Signal<Vec<Instruction>>,
    pub artifacts: Signal<Vec<Artifact>>,
    pub(crate) artifact_request: TicketSlot,
    artifact_cache: Rc<RefCell<DiscoveryCache>>,
    artifact_global: Rc<RefCell<artifacts::ArtifactGlobalRoots>>,
    /// Distraction-free full-screen reading mode.
    pub fullscreen_reading: Signal<bool>,
    pub(crate) fullscreen_prior_panes: Rc<RefCell<HashMap<u64, Pane>>>,
    pub(crate) fullscreen_window: Rc<RefCell<Option<reading::FullscreenWindow>>>,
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
    /// How far down the rendered Preview the reader is, from 0 (its top) to
    /// 1 (its end). The hand-off into editing maps it to a source line.
    pub(crate) reading_progress: Signal<f32>,
    /// Why the last Review attempt could not be prepared, when it could not:
    /// the field explains it and offers Settings. `None` normally.
    pub review_unavailable: Signal<Option<ReviewUnavailable>>,
    /// The one Translation request in flight; its result binds to the tab
    /// its task captured.
    pub(crate) translation_request: RequestSlot<()>,
    /// Whether the mounted source editor holds the keyboard focus: background
    /// results must not steal it ([`ReviewView`] arrival).
    pub source_editor_focused: Signal<bool>,
    /// The last source line the Split editor reported, for the headless scroll
    /// probe only.
    #[cfg(test)]
    pub bilingual_editor_line: Signal<u32>,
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
    /// The docked inline agent surface: the quick-action bar, the single-span
    /// proposal, and the one CLI run in flight.
    pub agent_edit_bar_open: Signal<bool>,
    pub agent_edit_instruction: Signal<String>,
    pub agent_edit_include_context: Signal<bool>,
    pub(crate) agent_edit_view: Signal<Option<AgentEditView>>,
    pub agent_edit_status: Signal<Option<SharedString>>,
    pub(crate) agent_edit_status_error: Signal<bool>,
    pub(crate) agent_edit_request: RequestSlot<AgentEditOrigin>,
    /// The tab whose verification/hash/scratch preparation is on a worker
    /// thread, if any: no filesystem work runs on the UI thread.
    pub(crate) agent_edit_preparing: Signal<Option<u64>>,
    /// Supersedes a preparation whose answer must be discarded.
    pub(crate) agent_edit_prepare: TicketSlot,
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
    agent_edit_ledger: Rc<RefCell<Option<RevisionLedger>>>,
    /// The disk stamp the shown proposal was validated against: a change on
    /// disk between presentation and Accept refuses the write.
    agent_edit_stamp: Rc<RefCell<Option<FileStamp>>>,
    #[cfg(test)]
    pub(crate) agent_edit_runtime_for_test:
        Rc<RefCell<Option<mt_core::agent_edit::AgentEditRuntime>>>,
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
    /// The translated pane mounted in the bilingual surface, so the editor's
    /// scroll can drive it in Split without a second scroll bridge.
    pub(crate) bilingual_right_view: Rc<Cell<Option<ElementRef>>>,
    /// One editor scroll report came from the app's own Split alignment.
    pub(crate) bilingual_editor_echo: Rc<Cell<bool>>,
    /// The translated pane's last reported offset and where a Split
    /// alignment is taking it, so its animated echoes cannot drive the
    /// editor back.
    pub(crate) bilingual_right_offset: Rc<Cell<f32>>,
    pub(crate) bilingual_right_target: Rc<Cell<Option<f32>>>,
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
        let has_notice = notice.is_some();
        let status = StatusMessage::plain(notice.unwrap_or_default());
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
            status_held: signal(has_notice),
            status_surface: signal(StatusSurface::Editor),
            status_error: signal(has_notice),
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
            bilingual: signal(None),
            bilingual_scroll: BilingualScroll::default(),
            translation_cache: Rc::new(RefCell::new(None)),
            #[cfg(test)]
            translation_fake: Rc::new(RefCell::new(None)),
            context_resolved: signal(None),
            context_selected: signal(Vec::new()),
            context_error: signal(None),
            context_request: RequestSlot::new(),
            harness_skills: signal(Vec::new()),
            harness_instructions: signal(Vec::new()),
            artifacts: signal(Vec::new()),
            artifact_request: TicketSlot::new(),
            artifact_cache: Rc::new(RefCell::new(DiscoveryCache::default())),
            artifact_global: Rc::new(RefCell::new(artifacts::ArtifactGlobalRoots {
                roots: None,
                include: !cfg!(any(test, feature = "test-vault")),
            })),
            fullscreen_reading: signal(false),
            fullscreen_prior_panes: Rc::new(RefCell::new(HashMap::new())),
            fullscreen_window: Rc::new(RefCell::new(None)),
            review_open: signal(false),
            pending_consent: signal_with(None, SignalEquals::Never),
            review_view: signal(None),
            review_request: RequestSlot::new(),
            review_wait_notice: Rc::new(Cell::new(false)),
            document_focus: signal(DocumentFocus::default()),
            reading_progress: signal(0.0),
            review_unavailable: signal(None),
            translation_request: RequestSlot::new(),
            source_editor_focused: signal(false),
            #[cfg(test)]
            bilingual_editor_line: signal(0),
            revision_questions: signal(Vec::new()),
            revision_hunks: signal(Vec::new()),
            revision_status: signal(None),
            revision_status_error: signal(false),
            revision_decisions: signal(RevisionDecisions::default()),
            revision_request: RequestSlot::new(),
            revision_not_applied: signal(0),
            agent_edit_bar_open: signal(false),
            agent_edit_instruction: signal(String::new()),
            agent_edit_include_context: signal(false),
            agent_edit_view: signal_with(None, SignalEquals::Never),
            agent_edit_status: signal(None),
            agent_edit_status_error: signal(false),
            agent_edit_request: RequestSlot::new(),
            agent_edit_preparing: signal(None),
            agent_edit_prepare: TicketSlot::new(),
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
            bilingual_right_view: Rc::new(Cell::new(None)),
            bilingual_editor_echo: Rc::new(Cell::new(false)),
            bilingual_right_offset: Rc::new(Cell::new(0.0)),
            bilingual_right_target: Rc::new(Cell::new(None)),
            pending_editor_focus: Rc::new(Cell::new(None)),
            review_binding: Rc::new(RefCell::new(None)),
            tab_sessions: Rc::new(RefCell::new(HashMap::new())),
            revision_context: Rc::new(RefCell::new(None)),
            review_snapshot: Rc::new(RefCell::new(None)),
            revision_ledger: Rc::new(RefCell::new(None)),
            agent_edit_ledger: Rc::new(RefCell::new(None)),
            agent_edit_stamp: Rc::new(RefCell::new(None)),
            #[cfg(test)]
            agent_edit_runtime_for_test: Rc::new(RefCell::new(None)),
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
        state.refresh_artifacts();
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
        let previous = self.active_id();
        let changed = previous != Some(id);
        if changed {
            self.clear_pending_editor_focus();
            self.reset_context();
            self.abandon_bilingual_for(id);
            // A new tab starts at the top of its preview.
            self.reading_progress.set(0.0);
        }
        if changed && let Some(previous) = previous {
            // A tab still open keeps its session; one that is gone already
            // had its record dropped.
            if self.tab(previous).is_some() {
                self.store_shown_tab_session(previous);
            }
            // The destination's own open state; a first activation keeps
            // what is on screen (a probe may have opened the field).
            self.load_review_open(id);
            self.load_agent_edit_session(id);
        }
        self.set_active_id(id);
        if changed {
            self.load_tab_session(id);
        }
        if changed && self.fullscreen_reading.get_untracked() {
            self.prepare_fullscreen_tab(id);
        }
        if changed && self.context_field_open() {
            self.refresh_context();
        }
        self.sync_undo_surface();
    }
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

/// The one absolute spelling the app registers and matches paths by: a path
/// already absolute is unchanged, and a relative one joins the process's
/// current directory, as `MARKTURBO_OPEN=notes` names one.
fn absolute_path(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

#[cfg(test)]
mod tests;
