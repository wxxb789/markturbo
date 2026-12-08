//! Filesystem event classification and per-path deduplication.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use notify_debouncer_full::DebouncedEvent;

use super::super::walk::is_noise_path as is_noise;
use super::{Change, normalize_path, path_is_covered};

pub(super) fn classify(
    event: &DebouncedEvent,
    root: Option<&Path>,
    document_directories: &HashSet<PathBuf>,
    context_paths: &HashSet<PathBuf>,
) -> Vec<Change> {
    use notify::EventKind;

    event
        .paths
        .iter()
        .enumerate()
        .map(|(index, path)| (index, normalize_path(path)))
        .filter(|(_, path)| {
            if context_paths.contains(path.as_path()) {
                return true;
            }
            let covering = root
                .into_iter()
                .chain(document_directories.iter().map(PathBuf::as_path))
                .filter(|root| path_is_covered(path, root))
                .max_by_key(|root| root.components().count());
            match covering {
                Some(root) => !is_noise(path, root),
                // No watch of ours covers the path: it arrived from a watch
                // the caller removed between the event and this poll, and
                // there is no root to judge its components against.
                None => true,
            }
        })
        .filter_map(|(index, path)| {
            Some(match event.kind {
                EventKind::Create(_) => Change::Created(path),
                EventKind::Remove(_) => Change::Removed(path),
                EventKind::Modify(notify::event::ModifyKind::Name(rename)) => {
                    // A rename names its two halves; the platform says which
                    // is which. `Both` carries the pair in `[from, to]`
                    // order, so its per-path verdict is positional. Only a
                    // platform that cannot say needs the path probed.
                    match rename {
                        notify::event::RenameMode::To => Change::Created(path),
                        notify::event::RenameMode::From => Change::Removed(path),
                        notify::event::RenameMode::Both if index == 0 => Change::Removed(path),
                        notify::event::RenameMode::Both => Change::Created(path),
                        notify::event::RenameMode::Any | notify::event::RenameMode::Other => {
                            if path.exists() {
                                Change::Created(path)
                            } else {
                                Change::Removed(path)
                            }
                        }
                    }
                }
                EventKind::Modify(_) => Change::Modified(path),
                // Access events say nothing about content.
                _ => return None,
            })
        })
        .collect()
}

/// Collapse repeats, keeping the last verdict per path in first-seen order:
/// a save arrives as create+modify, while two Windows paths that differ only
/// in case are two files and each keeps its own verdict.
pub(super) fn dedup(changes: Vec<Change>) -> Vec<Change> {
    let mut index_by_path: HashMap<PathBuf, usize> = HashMap::with_capacity(changes.len());
    let mut seen: Vec<Change> = Vec::with_capacity(changes.len());
    for change in changes {
        if let Some(&slot) = index_by_path.get(change.path()) {
            seen[slot] = change;
        } else {
            index_by_path.insert(change.path().to_path_buf(), seen.len());
            seen.push(change);
        }
    }
    seen
}
