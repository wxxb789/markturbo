//! Shared state domain types: view/pane enums, tab and sidebar entries,
//! status notices, credential status, and cross-slice value carriers.

use super::*;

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
    /// The preprocessed Markdown the native preview renders. A scheduled
    /// rebuild writes it; the render only reads it.
    pub preview: Signal<SharedString>,
    /// The text and UI language `preview` was built from: `None` until the
    /// first rebuild.
    pub(crate) preview_source: Signal<Option<(SharedString, Language)>>,
    /// Committed preview rebuilds, so tests can prove keystroke bursts
    /// coalesce into one.
    pub preview_rebuilds: Signal<u64>,
    /// The newest rebuild requested: an older parse that finishes late never
    /// writes the preview.
    pub(crate) preview_generation: TicketSlot,
    /// The debounce timer in flight, replaced by every new edit.
    pub(crate) preview_timer: Rc<RefCell<Option<Spawned<()>>>>,
    // Edit has no compatibility variant in the stored pane enum.
    pub(super) web_preference: Signal<bool>,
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
    pub(super) watch: Rc<RefCell<WatchIdentity>>,
    /// The latest Reload this tab asked for: an older request's answer that
    /// comes back later writes nothing.
    pub(super) reload: TicketSlot,
    /// Advanced by every path that moves this tab's disk baseline: a save, a
    /// confirmation's overwrite, an adoption, or a disk event. A pending read
    /// or confirmation from an older baseline never commits.
    pub(super) disk_generation: TicketSlot,
    /// Owns the two ticket signals above so closing the tab disposes their
    /// nodes instead of keeping them in the app's graph.
    pub(super) tickets_owner: Rc<Owner>,
    /// The resolved target the latest disk read saw when it differed from the
    /// adopted identity, normalized. A dirty tab's retargeted link keeps this
    /// target watched until the conflict resolves.
    pub(super) detected_target: Rc<RefCell<Option<PathBuf>>>,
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

    /// The newest preview rebuild ticket. The coalescing tests use it to
    /// hand [`commit`] an older generation than the one already on screen.
    #[cfg(test)]
    pub(crate) fn preview_ticket(&self) -> Ticket {
        self.preview_generation.latest()
    }

    // The exact spelling only: `Plan.md` and `plan.md` are two documents,
    // even where a case-sensitive directory keeps both.
    pub(super) fn reads_key_exactly(&self, key: &Path) -> bool {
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
pub(super) struct FolderOpenRequest {
    pub(super) ticket: Ticket,
    pub(super) status: Ticket,
}

/// A mounted source editor's handle and the tab it edits.
pub(super) type SourceEditor = (u64, ComponentRef<Editor>);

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

pub(super) struct PendingCredentialRemoval {
    pub(super) target: String,
    pub(super) captured: Option<ResolvedCredential>,
}

/// The tab and source state a prepared Review belongs to.
#[derive(Clone, Copy)]
pub(crate) struct ReviewOrigin {
    pub(super) tab_id: u64,
    pub(super) snapshot: SourceSnapshot,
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
    /// The request came from the reading surface hand-off: it levels the
    /// source even when no docked surface is open.
    pub from_reading: bool,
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
    pub(super) provider: String,
    pub(super) base_url: String,
    pub(super) environment_identity: String,
    pub(super) revision: u64,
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
