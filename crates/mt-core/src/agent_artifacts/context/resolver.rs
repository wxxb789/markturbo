//! Offline filesystem interpretation of the checked-in Codex profile.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use super::{
    CODEX_PROFILE_ID, CODEX_SOURCE_REVISION, ContextContent, ContextInput, ContextProfile,
    InclusionRule, ProjectTrust, ResolutionStatus, ResolvedContext, SelectedContext,
    SourceOccurrence,
};
use crate::agent_artifacts::skill::{Origin, Skill};
use crate::diagnostic::Diagnostic;

mod fs_guard;
mod watch;

use fs_guard::{
    CandidateData, discovery_error, hash, hash_error_kind, local_canonicalize, local_metadata,
    probe_candidate, read_selected, validate_input,
};

const SNAPSHOT: &[u8] =
    include_bytes!("../../../assets/context-profiles/codex-agents-md-2026-08-29.json");
const GLOBAL_SEPARATOR: &str = "\n\n--- project-doc ---\n\n";
const PROJECT_SEPARATOR: &str = "\n\n";

#[derive(Deserialize)]
struct Snapshot {
    profile_id: String,
    upstream_revision: String,
    assumptions: Vec<String>,
    rules: Vec<SnapshotRule>,
}

#[derive(Deserialize)]
struct SnapshotRule {
    id: String,
}

fn load_codex_snapshot() -> Option<Snapshot> {
    const REQUIRED_RULES: &[&str] = &[
        "project-cwd",
        "global-first-readable",
        "project-first-existing",
        "project-order",
        "root-marker",
        "fallback-normalization",
        "raw-byte-truncation",
        "separators",
        "symlink-read",
        "untrusted-project",
        "opaque-text",
        "skills-on-demand",
        "codex-home-env",
        "project-budget-excludes-global",
    ];
    let snapshot = serde_json::from_slice::<Snapshot>(SNAPSHOT).ok()?;
    let matches_profile = snapshot.profile_id == CODEX_PROFILE_ID
        && snapshot.upstream_revision == CODEX_SOURCE_REVISION
        && REQUIRED_RULES
            .iter()
            .all(|id| snapshot.rules.iter().any(|rule| rule.id == *id));
    matches_profile.then_some(snapshot)
}

/// Resolve one explicit local configuration without environment or network reads.
///
/// `target` is validated against the workspace, but only `cwd` drives discovery.
/// Failures retain diagnostics and source navigation; no instruction is executed.
pub fn resolve(input: &ContextInput, skills: &[Skill]) -> ResolvedContext {
    let mut result = ResolvedContext {
        input: input.clone(),
        profile: None,
        project_root: None,
        status: ResolutionStatus::InvalidInput,
        assumptions: Vec::new(),
        discovery_digest: None,
        sources: Vec::new(),
        contents: Vec::new(),
        diagnostics: Vec::new(),
        available_skills: skills.to_vec(),
    };
    if input.profile_id != CODEX_PROFILE_ID {
        result.status = ResolutionStatus::InventoryOnly;
        result.diagnostics.push(Diagnostic::warning(
            "context.unsupported-profile",
            "Only the frozen Codex profile supports effective-context resolution.",
        ));
        return result;
    }
    let Some(snapshot) = load_codex_snapshot() else {
        result.diagnostics.push(Diagnostic::error(
            "context.profile-snapshot",
            "The embedded profile does not establish the frozen resolver rules.",
        ));
        return result;
    };
    result.profile = Some(ContextProfile::codex());
    result.assumptions = snapshot.assumptions;
    let mut state = Sha256::new();
    if let Err(diagnostic) = validate_input(input, &mut state) {
        result.diagnostics.push(diagnostic);
        return result;
    }
    result.status = ResolutionStatus::Resolved;
    resolve_global_instruction(input, &mut state, &mut result);

    let root = project_root(input, &mut state, &mut result);
    result.project_root = Some(root.clone());
    resolve_project_instructions(input, &root, &mut state, &mut result);

    if result.contents.is_empty() {
        result.diagnostics.push(Diagnostic::info(
            "context.no-instructions",
            "No effective automatic instructions were found for this configuration.",
        ));
    }
    result.discovery_digest = Some(state.finalize().into());
    duplicate_lines(&mut result);
    result
}

fn resolve_global_instruction(
    input: &ContextInput,
    state: &mut Sha256,
    result: &mut ResolvedContext,
) {
    for (name, rule) in [
        ("AGENTS.override.md", InclusionRule::GlobalOverride),
        ("AGENTS.md", InclusionRule::GlobalAgents),
    ] {
        let candidate = probe_candidate(&input.codex_home.join(name), state);
        match &candidate.data {
            CandidateData::File => match read_selected(&candidate.path, state) {
                Ok(bytes) => {
                    let decoded = String::from_utf8_lossy(&bytes);
                    let trimmed_start = decoded.trim_start();
                    let trimmed = trimmed_start.trim_end();
                    let included_bytes = bytes.len()
                        - (decoded.len() - trimmed_start.len())
                        - (trimmed_start.len() - trimmed.len());
                    if !trimmed.is_empty() {
                        let raw_bytes = bytes.len();
                        let content_index = content(result, &candidate.path, trimmed);
                        diagnose_opaque(result, &candidate.path, trimmed);
                        result.sources.push(SourceOccurrence {
                            path: candidate.path,
                            physical_path: candidate.physical_path,
                            origin: Origin::Global,
                            scope: input.codex_home.clone(),
                            rule,
                            raw_bytes,
                            included_bytes,
                            project_bytes_before: 0,
                            content_index: Some(content_index),
                        });
                        break;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => result.diagnostics.push(discovery_error(
                    "context.global-read",
                    &candidate.path,
                    &error,
                    false,
                )),
            },
            CandidateData::Failure(error) => result.diagnostics.push(discovery_error(
                "context.global-read",
                &candidate.path,
                error,
                false,
            )),
            CandidateData::Missing | CandidateData::NotFile => {}
        }
    }
}

fn resolve_project_instructions(
    input: &ContextInput,
    root: &Path,
    state: &mut Sha256,
    result: &mut ResolvedContext,
) {
    let global_contents = result.contents.len();
    let mut project_failed = false;
    let mut directories: Vec<_> = input
        .cwd
        .ancestors()
        .take_while(|directory| directory.starts_with(root))
        .collect();
    directories.reverse();
    let names = project_instruction_candidates(&input.fallback_filenames);
    let mut selected = Vec::new();
    if input.project_trust != ProjectTrust::Untrusted && input.project_doc_max_bytes > 0 {
        for directory in directories {
            for (name, rule) in &names {
                let candidate = probe_candidate(&directory.join(name), state);
                match &candidate.data {
                    CandidateData::Failure(error) => {
                        project_failed = true;
                        result.diagnostics.push(discovery_error(
                            "context.project-read",
                            &candidate.path,
                            error,
                            true,
                        ));
                        break;
                    }
                    CandidateData::File => {
                        selected.push((candidate, *rule, directory.to_path_buf()));
                        break;
                    }
                    CandidateData::Missing | CandidateData::NotFile => {}
                }
            }
        }
    }
    let mut used = 0;
    if !project_failed {
        for (candidate, rule, scope) in selected {
            if used >= input.project_doc_max_bytes {
                break;
            }
            let bytes = match read_selected(&candidate.path, state) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => {
                    result.diagnostics.push(discovery_error(
                        "context.project-read",
                        &candidate.path,
                        &error,
                        true,
                    ));
                    project_failed = true;
                    break;
                }
            };
            let raw_bytes = bytes.len();
            let mut occurrence = SourceOccurrence {
                path: candidate.path,
                physical_path: candidate.physical_path,
                origin: Origin::Workspace,
                scope,
                rule,
                raw_bytes,
                included_bytes: 0,
                project_bytes_before: used,
                content_index: None,
            };
            let end = bytes.len().min(input.project_doc_max_bytes - used);
            let text = String::from_utf8_lossy(&bytes[..end]);
            if !text.trim().is_empty() {
                occurrence.included_bytes = end;
                occurrence.content_index = Some(content(result, &occurrence.path, &text));
                diagnose_opaque(result, &occurrence.path, &text);
                used += end;
                if end < bytes.len() {
                    result.diagnostics.push(Diagnostic::info(
                        "context.project-truncated",
                        format!(
                            "{}: {end}/{raw_bytes} raw bytes included",
                            occurrence.path.display()
                        ),
                    ));
                }
            }
            result.sources.push(occurrence);
        }
    }
    if project_failed {
        result.status = ResolutionStatus::Partial;
        // Codex's project read is one fallible operation. Never present an
        // accidentally successful prefix as the effective project chain.
        result.contents.truncate(global_contents);
        for source in &mut result.sources {
            if source.origin == Origin::Workspace {
                source.content_index = None;
                source.included_bytes = 0;
            }
        }
        result.diagnostics.push(Diagnostic::error(
            "context.project-unavailable",
            "Project discovery or reading failed; all project instruction content is unavailable.",
        ));
    }
}

pub(super) fn project_instruction_candidates(
    fallback_filenames: &[String],
) -> Vec<(String, InclusionRule)> {
    let mut names = vec![
        (
            "AGENTS.override.md".to_string(),
            InclusionRule::ProjectOverride,
        ),
        ("AGENTS.md".to_string(), InclusionRule::ProjectAgents),
    ];
    for name in fallback_filenames.iter().map(|name| name.trim()) {
        if !name.is_empty() && !names.iter().any(|(existing, _)| existing == name) {
            names.push((name.to_string(), InclusionRule::ProjectFallback));
        }
    }
    names
}

fn project_root(input: &ContextInput, state: &mut Sha256, result: &mut ResolvedContext) -> PathBuf {
    if input.project_root_markers.is_empty() {
        return input.cwd.clone();
    }
    // Only probe through the nearest marker. More distant markers cannot
    // affect this chain until that root disappears; revalidation then rescans.
    for directory in input.cwd.ancestors() {
        hash(state, directory.as_os_str().as_encoded_bytes());
        for marker in &input.project_root_markers {
            let path = directory.join(marker);
            hash(state, path.as_os_str().as_encoded_bytes());
            match local_metadata(&path) {
                Ok(metadata) => {
                    hash(
                        state,
                        if metadata.is_dir() {
                            b"directory"
                        } else {
                            b"entry"
                        },
                    );
                    if let Ok(physical) = local_canonicalize(&path) {
                        hash(state, physical.as_os_str().as_encoded_bytes());
                    }
                    return directory.to_path_buf();
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => hash(state, b"missing"),
                Err(error) => {
                    hash_error_kind(state, &error);
                    result.diagnostics.push(discovery_error(
                        "context.project-marker",
                        &path,
                        &error,
                        false,
                    ));
                }
            }
        }
    }
    input.cwd.clone()
}

fn content(result: &mut ResolvedContext, path: &Path, text: &str) -> usize {
    if let Some(index) = result
        .contents
        .iter()
        .position(|content| content.text == text)
    {
        if let Some(previous) = result
            .sources
            .iter()
            .find(|source| source.content_index == Some(index))
        {
            result.diagnostics.push(Diagnostic::info(
                "context.duplicate-source",
                format!("{} duplicates {}", path.display(), previous.path.display()),
            ));
        }
        index
    } else {
        result.contents.push(ContextContent {
            text: text.to_string(),
        });
        result.contents.len() - 1
    }
}

fn diagnose_opaque(result: &mut ResolvedContext, path: &Path, text: &str) {
    let mut frontmatter = false;
    let mut closed = false;
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if index == 0 && trimmed == "---" {
            frontmatter = true;
            result.diagnostics.push(
                Diagnostic::warning(
                    "context.unsupported-metadata",
                    format!(
                        "{}: metadata is opaque instruction text, not a Codex applicability rule",
                        path.display()
                    ),
                )
                .at_line(index + 1),
            );
        } else if frontmatter && trimmed == "---" {
            closed = true;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("@import")
            || lower.starts_with("import:")
            || lower.starts_with("imports:")
        {
            result.diagnostics.push(
                Diagnostic::warning(
                    "context.unsupported-import",
                    format!("{}: import-like text is not followed", path.display()),
                )
                .at_line(index + 1),
            );
        }
        if lower.starts_with("scope:")
            || lower.starts_with("paths:")
            || lower.starts_with("applyto:")
            || lower.starts_with("globs:")
        {
            result.diagnostics.push(
                Diagnostic::warning(
                    "context.unsupported-scope",
                    format!(
                        "{}: scope-like text does not alter Codex discovery applicability",
                        path.display()
                    ),
                )
                .at_line(index + 1),
            );
        }
    }
    if frontmatter && !closed {
        result.diagnostics.push(
            Diagnostic::warning(
                "context.malformed-metadata",
                format!(
                    "{}: unterminated metadata-like block remains opaque instruction text",
                    path.display()
                ),
            )
            .at_line(1),
        );
    }
}

fn duplicate_lines(result: &mut ResolvedContext) {
    let mut seen: HashMap<&str, (&Path, usize)> = HashMap::new();
    let mut diagnostics = Vec::new();
    for source in &result.sources {
        let Some(text) = source
            .content_index
            .and_then(|index| result.contents.get(index))
        else {
            continue;
        };
        for (index, line) in text.text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            if let Some(&(previous, previous_line)) = seen.get(line) {
                diagnostics.push(
                    Diagnostic::info(
                        "context.duplicate-directive",
                        format!(
                            "{}:{} duplicates {}:{}",
                            source.path.display(),
                            index + 1,
                            previous.display(),
                            previous_line
                        ),
                    )
                    .at_line(index + 1),
                );
            } else {
                seen.insert(line, (source.path.as_path(), index + 1));
            }
        }
    }
    result.diagnostics.extend(diagnostics);
}

impl ResolvedContext {
    /// Upstream automatic text, including repeated occurrences and raw ordering.
    /// Display and Review projections may use `contents` to deduplicate instead.
    pub fn automatic_text(&self) -> String {
        let mut text = String::new();
        let mut last_origin = None;
        for source in &self.sources {
            let Some(content) = source
                .content_index
                .and_then(|index| self.contents.get(index))
            else {
                continue;
            };
            if !text.is_empty() {
                text.push_str(if last_origin == Some(Origin::Global) {
                    GLOBAL_SEPARATOR
                } else {
                    PROJECT_SEPARATOR
                });
            }
            text.push_str(&content.text);
            last_origin = Some(source.origin);
        }
        text
    }
}

/// A previously disclosed projection no longer matches its discovery context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextRevalidationError;

impl fmt::Display for ContextRevalidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .write_str("effective context changed; resolve and confirm its named sources again")
    }
}

impl std::error::Error for ContextRevalidationError {}

impl SelectedContext {
    /// Reopen the same frozen input and every discovery candidate before consent use.
    /// Inventory Skill bodies are deliberately not an input to this comparison.
    pub fn revalidate(&self) -> Result<(), ContextRevalidationError> {
        if self.discovery_digest().is_none() {
            return Err(ContextRevalidationError);
        }
        let current = resolve(self.input(), &[]);
        let indices: Vec<_> = self
            .sources()
            .iter()
            .map(|source| source.source_index())
            .collect();
        let selected = current
            .select_sources(&indices)
            .map_err(|_| ContextRevalidationError)?;
        if selected == *self {
            Ok(())
        } else {
            Err(ContextRevalidationError)
        }
    }
}
