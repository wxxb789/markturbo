//! Agent Skills: model, parsing, validation, and workspace discovery.
//!
//! Implements the vendor-neutral spec at <https://agentskills.io/specification>
//! (required `name`/`description`; optional `license`, `allowed-tools`,
//! `metadata`, `compatibility`).
//!
//! Two deliberate departures from a strict spec reading, both to avoid
//! rejecting real skills in the wild:
//!
//! * `name` is optional and defaults to the directory name — that is what
//!   Claude Code does, and a large share of published skills rely on it. A
//!   mismatch is reported as a conformance diagnostic, not a parse failure.
//! * Unknown frontmatter keys are a warning, not an error, because several
//!   vendors add their own (`model`, `paths`, `icon`, …) to otherwise valid
//!   skills.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::diagnostic::{Diagnostic, Severity};

mod discovery;
mod parse;
#[cfg(test)]
mod tests;

pub(crate) use discovery::discover_from_roots;
pub use discovery::{
    Discovery, DiscoveryCache, discover, discover_with, discover_with_cache, discovery_roots, load,
};
pub use parse::{ALLOWED_FIELDS, COMPATIBILITY_MAX, DESCRIPTION_MAX, NAME_MAX, parse};

/// Parsed `SKILL.md` frontmatter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillMeta {
    pub name: Option<String>,
    pub description: Option<String>,
    pub license: Option<String>,
    /// Space-separated list, per the spec. Kept split for display.
    pub allowed_tools: Vec<String>,
    pub compatibility: Option<String>,
    /// String→string map. Non-string scalars are stringified, matching the
    /// reference implementation's `strictyaml` behavior.
    pub metadata: BTreeMap<String, String>,
    /// Keys outside the spec, preserved so the inspector can show them and
    /// nothing is silently dropped.
    pub extra: BTreeMap<String, String>,
}

/// A discovered skill: a directory whose entry document is `SKILL.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    /// The skill directory.
    pub dir: PathBuf,
    /// Path to the entry document.
    pub entry: PathBuf,
    /// Discovery root this skill was found under, e.g. `.claude/skills`.
    pub root: PathBuf,
    /// Whether this came from the workspace or from a global harness directory.
    pub origin: Origin,
    /// Other paths reaching the same skill directory, typically because a
    /// harness directory is a symlink or junction into a canonical one.
    pub aliases: Vec<PathBuf>,
    /// Effective name: frontmatter `name`, else the directory name.
    pub name: String,
    pub meta: SkillMeta,
    /// Validation results. An `Error` here means the skill is non-conformant,
    /// not that it failed to load.
    pub diagnostics: Vec<Diagnostic>,
    /// Conventional supporting directories that actually exist.
    pub support_dirs: Vec<PathBuf>,
}

/// Where a skill was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    /// Under the open workspace — the skills this project ships.
    Workspace,
    /// Under a harness's global directory, so available in every project.
    Global,
}

impl Origin {
    pub fn label(self) -> &'static str {
        match self {
            Origin::Workspace => "workspace",
            Origin::Global => "global",
        }
    }

    /// The user-facing origin name used by artifact discovery surfaces.
    pub fn display_label(self) -> &'static str {
        match self {
            Origin::Workspace => "Project",
            Origin::Global => "User",
        }
    }
}

impl Skill {
    /// Whether validation found no errors.
    pub fn is_valid(&self) -> bool {
        !self
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    }

    /// Short description for list rows.
    pub fn summary(&self) -> &str {
        self.meta
            .description
            .as_deref()
            .unwrap_or("(no description)")
    }

    /// Whether the skill marks itself as internal.
    ///
    /// The spec's reference tooling hides these from ordinary discovery; see
    /// [`Discovery::include_internal`].
    pub fn is_internal(&self) -> bool {
        self.meta
            .metadata
            .get("internal")
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
    }
}
