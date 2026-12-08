//! Minimal watch-path and non-recursive watch-directory derivation for a
//! resolved effective-context chain.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::super::{ContextInput, InclusionRule, ProjectTrust, ResolutionStatus, ResolvedContext};
use super::fs_guard::{local_canonicalize, local_metadata, local_path};
use super::project_instruction_candidates;
use crate::agent_artifacts::skill::Origin;

fn project_marker_candidates(input: &ContextInput) -> Vec<(&Path, PathBuf)> {
    let mut candidates = Vec::new();
    if !input.project_root_markers.is_empty() {
        for directory in input.cwd.ancestors() {
            for marker in &input.project_root_markers {
                let path = directory.join(marker);
                let exists = local_metadata(&path).is_ok();
                candidates.push((directory, path));
                if exists {
                    return candidates;
                }
            }
        }
    }
    candidates
}

fn push_watch_path(paths: &mut Vec<PathBuf>, path: &Path) {
    paths.push(path.to_path_buf());
    if let Ok(physical) = local_canonicalize(path) {
        paths.push(physical);
    } else if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Ok(physical_parent) = local_canonicalize(parent)
    {
        paths.push(physical_parent.join(name));
    }
}

fn push_candidate_and_intermediate_watch_paths(
    paths: &mut Vec<PathBuf>,
    directory: &Path,
    candidate: &Path,
) {
    push_watch_path(paths, candidate);
    for parent in candidate
        .ancestors()
        .skip(1)
        .take_while(|parent| parent.starts_with(directory))
    {
        push_watch_path(paths, parent);
    }
}

fn nearest_existing_dir(path: &Path) -> Option<&Path> {
    path.ancestors()
        .find(|candidate| local_metadata(candidate).is_ok_and(|metadata| metadata.is_dir()))
}

fn push_candidate_parent_dir(paths: &mut Vec<PathBuf>, directory: &Path, candidate: &Path) {
    let parent = if candidate == directory {
        Some(directory)
    } else {
        candidate.parent()
    };
    if let Some(existing) = parent.and_then(nearest_existing_dir) {
        paths.push(existing.to_path_buf());
    }
}

fn record_directory_watch<'a>(
    paths: &mut Vec<PathBuf>,
    checked: &mut HashSet<&'a Path>,
    directory: &'a Path,
) {
    paths.push(directory.to_path_buf());
    if !checked.insert(directory) {
        return;
    }
    if let Ok(physical) = local_canonicalize(directory) {
        paths.push(physical);
    }
    if local_path(directory)
        .and_then(|()| fs::read_link(directory))
        .is_ok()
        && let Some(parent) = directory.parent()
    {
        paths.push(parent.to_path_buf());
    }
}

impl ResolvedContext {
    /// Exact paths that may change this resolution, including missing candidates.
    /// Pair with `watch_directories` for non-recursive subscriptions. Marker
    /// opt-ins name the marker itself, never all of its descendants. This only
    /// probes metadata; shadowed instruction bodies are not read or watched.
    pub fn watch_paths(&self) -> Vec<PathBuf> {
        if !matches!(
            self.status,
            ResolutionStatus::Resolved | ResolutionStatus::Partial
        ) {
            return Vec::new();
        }
        let mut paths = Vec::new();
        for path in [
            &self.input.workspace,
            &self.input.cwd,
            &self.input.target,
            &self.input.codex_home,
        ] {
            push_watch_path(&mut paths, path);
        }
        let global_rule = self
            .sources
            .iter()
            .find(|source| source.origin == Origin::Global)
            .map(|source| source.rule);
        for (name, rule) in [
            ("AGENTS.override.md", InclusionRule::GlobalOverride),
            ("AGENTS.md", InclusionRule::GlobalAgents),
        ] {
            push_watch_path(&mut paths, &self.input.codex_home.join(name));
            if global_rule == Some(rule) {
                break;
            }
        }
        let names = project_instruction_candidates(&self.input.fallback_filenames);
        for (directory, path) in project_marker_candidates(&self.input) {
            push_watch_path(&mut paths, directory);
            push_candidate_and_intermediate_watch_paths(&mut paths, directory, &path);
        }
        let root = self.project_root.as_deref().unwrap_or(&self.input.cwd);
        for directory in self
            .input
            .cwd
            .ancestors()
            .take_while(|directory| directory.starts_with(root))
        {
            push_watch_path(&mut paths, directory);
            if self.input.project_trust != ProjectTrust::Untrusted
                && self.input.project_doc_max_bytes > 0
            {
                for (name, _) in &names {
                    let path = directory.join(name);
                    push_candidate_and_intermediate_watch_paths(&mut paths, directory, &path);
                    match local_metadata(&path) {
                        Ok(metadata) if metadata.is_file() => break,
                        Err(error) if error.kind() != io::ErrorKind::NotFound => break,
                        Ok(_) | Err(_) => {}
                    }
                }
            }
        }
        for source in &self.sources {
            push_watch_path(&mut paths, &source.path);
            if let Some(physical) = &source.physical_path {
                paths.push(physical.clone());
            }
        }
        paths.sort();
        paths.dedup();
        paths
    }

    /// Non-recursive directory watches for candidate changes in the current chain.
    /// Instructions stop at the project root; markers cover their search frontier.
    /// Includes global discovery and alias parents.
    /// Consent revalidation rescans markers if the current root is removed.
    pub fn watch_directories(&self) -> Vec<PathBuf> {
        if !matches!(
            self.status,
            ResolutionStatus::Resolved | ResolutionStatus::Partial
        ) {
            return Vec::new();
        }
        let mut paths = Vec::new();
        let mut checked_directories = HashSet::new();
        if let Some(parent) = self.input.target.parent() {
            paths.push(parent.to_path_buf());
        }
        let root = self.project_root.as_deref().unwrap_or(&self.input.cwd);
        let global = nearest_existing_dir(&self.input.codex_home);
        for directory in self
            .input
            .cwd
            .ancestors()
            .take_while(|directory| directory.starts_with(root))
            .chain(global)
        {
            record_directory_watch(&mut paths, &mut checked_directories, directory);
            // A watcher must be attachable even before a nested fallback
            // directory exists. Its nearest existing ancestor observes creation.
            for name in self
                .input
                .fallback_filenames
                .iter()
                .map(|name| name.trim())
                .filter(|name| !name.is_empty())
            {
                let candidate = directory.join(name);
                push_candidate_parent_dir(&mut paths, directory, &candidate);
            }
        }
        for (directory, candidate) in project_marker_candidates(&self.input) {
            record_directory_watch(&mut paths, &mut checked_directories, directory);
            push_candidate_parent_dir(&mut paths, directory, &candidate);
        }
        for source in &self.sources {
            for path in std::iter::once(&source.path).chain(source.physical_path.iter()) {
                if let Some(parent) = path.parent() {
                    paths.push(parent.to_path_buf());
                }
            }
        }
        paths.sort();
        paths.dedup();
        paths
    }
}
