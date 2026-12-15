//! Headless user settings: serializable schema and best-effort TOML persistence.
//!
//! Presentation stays in `mt-app`; this module owns only data, defaults, recent
//! target invariants, configuration path policy, and persistence/security rules.
//! A malformed settings file is left untouched and falls back to defaults so it
//! cannot prevent the application from opening.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

mod storage;

pub(crate) use storage::LegacyCredentialMigrationSaveError;
pub use storage::settings_path;

/// Stable preset id used for the default light appearance.
pub const DEFAULT_LIGHT_THEME_ID: &str = "light";
/// Stable preset id used for the default dark appearance.
pub const DEFAULT_DARK_THEME_ID: &str = "dark";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
struct LegacyCredential(String);

impl std::fmt::Debug for LegacyCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("<redacted>")
    }
}

/// Which theme to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    /// Follow the OS. The default: an app that ignores the system theme is the
    /// one bright window at night.
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub const ALL: [ThemePreference; 3] = [
        ThemePreference::System,
        ThemePreference::Light,
        ThemePreference::Dark,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ThemePreference::System => "System",
            ThemePreference::Light => "Light",
            ThemePreference::Dark => "Dark",
        }
    }

    /// The serialized form, which is also the settings-dropdown key.
    pub fn key(self) -> &'static str {
        match self {
            ThemePreference::System => "system",
            ThemePreference::Light => "light",
            ThemePreference::Dark => "dark",
        }
    }

    pub fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|preference| preference.key() == key)
            .unwrap_or_default()
    }
}

/// Which language the interface is written in.
///
/// Separate from `translate_to`, which is about documents: a user may well read
/// the UI in Chinese while translating documents into Japanese.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Language {
    #[default]
    #[serde(rename = "en-us")]
    English,
    #[serde(rename = "zh-cn")]
    Chinese,
}

impl Language {
    pub const ALL: [Language; 2] = [Language::English, Language::Chinese];

    /// The language's own name, written in itself.
    ///
    /// A picker that lists "Chinese" in English is unreadable to exactly the
    /// person who needs it; every UI that gets this right uses endonyms.
    pub fn label(self) -> &'static str {
        match self {
            Language::English => "English",
            Language::Chinese => "简体中文",
        }
    }

    /// BCP-47 tag, which is also the settings key.
    pub fn key(self) -> &'static str {
        match self {
            Language::English => "en-us",
            Language::Chinese => "zh-cn",
        }
    }

    pub fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|language| language.key().eq_ignore_ascii_case(key))
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DocumentPane {
    #[default]
    Source,
    Preview,
    Web,
    Split,
    SplitWeb,
}

/// How to group the Skills list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GroupBy {
    /// Workspace vs global.
    #[default]
    Origin,
    /// Which harness's directory it was found in (`claude-code`, `codex`, …).
    Harness,
    /// Valid vs invalid, so a conformance sweep is one click.
    Status,
    /// One flat alphabetical list.
    None,
}

impl GroupBy {
    pub const ALL: [GroupBy; 4] = [
        GroupBy::Origin,
        GroupBy::Harness,
        GroupBy::Status,
        GroupBy::None,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GroupBy::Origin => "Origin",
            GroupBy::Harness => "Harness",
            GroupBy::Status => "Status",
            GroupBy::None => "None",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            GroupBy::Origin => "origin",
            GroupBy::Harness => "harness",
            GroupBy::Status => "status",
            GroupBy::None => "none",
        }
    }

    pub fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|group| group.key() == key)
            .unwrap_or_default()
    }
}

/// A target the user can reopen from the welcome state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RecentTargetKind {
    #[default]
    File,
    Workspace,
}

/// Presentation data for an entry in the recently opened target list.
///
/// `path` is the source of truth; the kind and display name are persisted only
/// so the welcome screen can describe the target without opening it first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct RecentTarget {
    pub path: PathBuf,
    pub kind: RecentTargetKind,
    pub display_name: String,
}

impl RecentTarget {
    pub fn new(
        path: impl Into<PathBuf>,
        kind: RecentTargetKind,
        display_name: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            kind,
            display_name: display_name.into(),
        }
    }
}

/// The welcome screen keeps its history short enough to scan.
pub const MAX_RECENT_TARGETS: usize = 10;

/// Serializable settings shared with the presentation layer.
///
/// `#[serde(default)]` on every field lets settings written by older builds
/// load after fields are added. Scalar fields precede `recent_targets`: TOML
/// requires scalars to appear before an array table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct SettingsData {
    pub theme: ThemePreference,
    /// Preset id used when the effective mode is light.
    ///
    /// Two ids rather than one: the theme preference can be `System`, and a
    /// machine that flips at sunset should land on the user's chosen dark preset
    /// rather than a generic one.
    pub theme_light: String,
    /// Preset id used when the effective mode is dark.
    pub theme_dark: String,
    /// Which language the interface itself is written in.
    pub language: Language,
    /// Target language for translation, e.g. `zh`.
    pub translate_to: String,
    /// Provider wire-format id shared by every model-backed operation.
    #[serde(alias = "translate-provider")]
    pub model_provider: String,
    /// Model id shared by every model-backed operation.
    #[serde(alias = "translate-model")]
    pub model_name: String,
    /// Base URL shared by every model-backed operation.
    ///
    /// Empty means the schema's own default. Setting it is what points the app
    /// at a self-hosted or proxied server — the wire format is the same, so an
    /// OpenAI-compatible endpoint needs nothing else beyond including the
    /// version segment: `http://127.0.0.1:8000/v1`, not `http://127.0.0.1:8000`.
    /// Only the leaf path is appended, so a base URL missing `/v1` reaches an
    /// endpoint that is not there.
    #[serde(alias = "translate-base-url")]
    pub model_base_url: String,
    /// Exact custom endpoint identity authorized to receive the provider's
    /// ambient environment credential. Empty means no custom authorization.
    pub model_environment_key_identity: String,
    /// A key written by an older build. It remains in the original settings
    /// file until the user approves migration and secure storage verifies the
    /// write; current UI never creates or displays this field.
    #[serde(
        rename = "translate-api-key",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    legacy_model_api_key: Option<LegacyCredential>,
    /// Scroll the preview to follow the editor in Split mode.
    ///
    /// Off by default: the mapping is proportional, so on a document with one
    /// tall diagram the preview moves further than the eye expects. A user who
    /// wants the panes locked together says so.
    pub split_sync_scroll: bool,
    /// Reload an open document when the file changes on disk.
    ///
    /// Off by default: a reload the user did not ask for replaces what is on
    /// screen mid-read, so the safe version of this feature is the one they opt
    /// into. Even then the reload skips documents with unsaved edits — those
    /// keep the conflict banner, because automatic refresh must never discard
    /// typed text.
    pub watch_auto_reload: bool,
    /// Search the harness global directories as well as the workspace.
    pub skills_include_global: bool,
    /// Show skills marked `metadata.internal: true`.
    pub skills_include_internal: bool,
    pub skills_group_by: GroupBy,
    /// Whether a no-argument launch begins in the welcome state.
    pub show_welcome_on_startup: bool,
    pub document_pane: DocumentPane,
    /// The sidebar preference at widths that allow it to push the stage.
    pub sidebar_expanded: bool,
    /// Explicit consent to local, content-free usage counters. Never enables
    /// an upload; export remains a separate deliberate user action.
    pub usage_metrics_enabled: bool,
    /// Keep translated blocks in the local content-addressed cache.
    ///
    /// On by default: it only avoids repeated model calls and stores plaintext
    /// translations in the per-user data directory. Turning it off performs no
    /// cache reads or writes and fences any backfill already in flight.
    pub translation_cache_enabled: bool,
    /// Most-recently used paths shown by the welcome state.
    ///
    /// This must remain last so TOML writes all scalar fields before its array
    /// tables and can read its own output back.
    pub recent_targets: Vec<RecentTarget>,
}

impl Default for SettingsData {
    fn default() -> Self {
        Self {
            theme: ThemePreference::default(),
            theme_light: DEFAULT_LIGHT_THEME_ID.into(),
            theme_dark: DEFAULT_DARK_THEME_ID.into(),
            language: Language::default(),
            translate_to: "zh".into(),
            // Empty means "whatever is configured and available", so a machine
            // that gains an API key starts using it without editing settings.
            model_provider: String::new(),
            model_name: String::new(),
            model_base_url: String::new(),
            model_environment_key_identity: String::new(),
            legacy_model_api_key: None,
            split_sync_scroll: false,
            watch_auto_reload: false,
            skills_include_global: true,
            skills_include_internal: false,
            skills_group_by: GroupBy::default(),
            show_welcome_on_startup: true,
            document_pane: DocumentPane::default(),
            sidebar_expanded: true,
            usage_metrics_enabled: false,
            translation_cache_enabled: true,
            recent_targets: Vec::new(),
        }
    }
}

impl SettingsData {
    /// Place `target` first, replace an older entry for the same path, and cap
    /// the history at [`MAX_RECENT_TARGETS`].
    pub fn record_recent_target(&mut self, target: RecentTarget) {
        if target.path.as_os_str().is_empty() {
            return;
        }

        self.recent_targets
            .retain(|existing| existing.path != target.path);
        self.recent_targets.insert(0, target);
        self.recent_targets.truncate(MAX_RECENT_TARGETS);
    }

    /// Remove a stale or user-dismissed recent target by path.
    pub fn remove_recent_target(&mut self, path: &Path) -> bool {
        let len = self.recent_targets.len();
        self.recent_targets.retain(|target| target.path != path);
        self.recent_targets.len() != len
    }

    fn normalize_recent_targets(&mut self) {
        let mut normalized = Vec::with_capacity(self.recent_targets.len().min(MAX_RECENT_TARGETS));

        for target in std::mem::take(&mut self.recent_targets) {
            if target.path.as_os_str().is_empty()
                || normalized
                    .iter()
                    .any(|existing: &RecentTarget| existing.path == target.path)
            {
                continue;
            }

            normalized.push(target);
            if normalized.len() == MAX_RECENT_TARGETS {
                break;
            }
        }

        self.recent_targets = normalized;
    }

    /// The only value-bearing access to the legacy credential is a trimmed,
    /// borrowed value for the secure-storage migration workflow.
    pub fn legacy_model_api_key(&self) -> Option<&str> {
        self.legacy_model_api_key
            .as_ref()
            .map(|credential| credential.0.trim())
            .filter(|credential| !credential.is_empty())
    }

    /// Change only an in-memory copy of the legacy credential field.
    #[cfg(any(test, feature = "test-support"))]
    pub fn clear_legacy_model_api_key(&mut self) {
        self.legacy_model_api_key = None;
    }
}

#[cfg(test)]
mod tests;
