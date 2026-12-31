//! Shared walk policy: which directories to skip, and what counts as binary.
//!
//! Five walkers grew five ignore lists. They drifted — the folder search's had
//! ten names, the skill and instruction walkers five, and a comment in
//! `search.rs` claimed all three were the same list. A directory that is noise
//! to one walker is noise to all of them, so there is one list here and the
//! walkers spell out only what they legitimately differ on: how deep they go
//! and what they collect.
//!
//! This lives with the rest of the workspace filesystem policy in
//! `mt_core::workspace`. It is shared by the tree, search, and watcher without
//! introducing a dependency on the UI.

use std::path::Path;

/// Directory names never worth walking, watching, or showing.
///
/// The union of what the five callers separately maintained. Erring toward
/// the longer list is deliberate: every name here is machine-owned build
/// output or a package cache, so a walker that skips one it did not
/// previously skip loses nothing a person was looking for, while one that
/// descends into `node_modules` on a real repository loses the search.
///
/// Matched on the directory's own name, not its path, so a nested
/// `crates/x/target` is caught the same as a top-level one.
pub const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "__pycache__",
    ".venv",
    "venv",
    ".next",
    ".turbo",
    ".svelte-kit",
    ".parcel-cache",
    ".pytest_cache",
];

/// True when a directory of this name should never be descended into.
pub fn is_noise_dir(name: &str) -> bool {
    SKIP_DIRS.contains(&name)
}

/// True when any component of `path` below `root` is a skipped directory.
///
/// For callers handed a whole path rather than one entry at a time — the
/// filesystem watcher gets absolute paths from the OS and has no walk of its
/// own to prune. `root` is stripped first so a workspace that itself lives
/// under a directory named `build` is not filtered out entirely.
pub fn is_noise_path(path: &Path, root: &Path) -> bool {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .any(is_noise_dir)
}

/// One directory entry passed to a walker's own policy.
///
/// The name filter, the unreadable-entry skip and the symlink bit are shared;
/// how far to descend and what to collect are not. [`Entry::lists_as_directory`]
/// follows a linked directory for display; [`Entry::descends`] never follows
/// one — a junction pointing at an ancestor would otherwise be walked to the
/// depth cap on every branch.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    /// The entry's path as `read_dir` reported it.
    pub(crate) path: std::path::PathBuf,
    /// The entry's name, already known to be valid UTF-8.
    pub(crate) name: String,
    /// The type of the entry itself, without following a link.
    pub(crate) file_type: std::fs::FileType,
    /// True when the entry is a symlink or junction, whatever it points at.
    pub(crate) is_symlink: bool,
}

impl Entry {
    /// True when the file tree should show this entry as a directory. A
    /// symlink's own type says only that it is a link, so a linked directory
    /// is followed to answer what the tree must show; `read_dir_deep` still
    /// refuses to descend it through [`Entry::descends`].
    pub(crate) fn lists_as_directory(&self) -> bool {
        if self.is_symlink {
            self.path.is_dir()
        } else {
            self.file_type.is_dir()
        }
    }

    /// True when a recursive walk may descend into this entry. A symlink is
    /// never followed, so the shared rule and both walkers cannot drift again.
    pub(crate) fn descends(&self) -> bool {
        !self.is_symlink && self.file_type.is_dir()
    }
}

/// Every usable entry in `dir`, with the shared noise names removed.
///
/// Entries whose name is not UTF-8 and entries whose type cannot be read are
/// skipped: the rest of the workspace addresses entries by `str`, and one
/// unreadable entry is not a reason to hide its siblings. Classifying here —
/// once — is what keeps the tree and the folder search from growing two
/// answers to what a symlinked directory is.
pub(crate) fn entries(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if is_noise_dir(name) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        entries.push(Entry {
            is_symlink: file_type.is_symlink(),
            name: name.to_owned(),
            file_type,
            path,
        });
    }
    Ok(entries)
}

/// How much of a file is examined before deciding it is binary.
const SNIFF_BYTES: usize = 8 * 1024;

/// True when `bytes` contain a NUL within the sniff window.
///
/// The heuristic `git` uses, and it is one comparison rather than a table of
/// magic numbers. A NUL cannot appear in valid UTF-8 text that anyone edits,
/// and every common binary format emits one within its first few hundred
/// bytes.
///
/// Takes bytes rather than a path so a caller that has already read the file —
/// the folder search reads every candidate anyway — pays nothing for the
/// check. [`looks_binary`] is the variant for a caller holding only a path.
pub fn bytes_look_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(SNIFF_BYTES)].contains(&0)
}

/// True when the first 8 KB of `path` contain a NUL byte.
///
/// **This reads the file.** Call it when the user picks one thing, never while
/// listing a directory: over a flat 5,000-file folder the sniff measures 4.36s
/// against 4.0ms for the `read_dir` alone — ~1000x — and per-entry is exactly
/// how it was first written. A caller that already holds the bytes wants
/// [`bytes_look_binary`].
///
/// An unreadable file is reported as *not* binary: the open will fail again
/// when the user acts on it, and that failure carries its own message. Hiding
/// the entry here instead would make a permission problem look like a missing
/// file.
pub fn looks_binary(path: &Path) -> bool {
    use std::io::Read as _;

    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = [0u8; SNIFF_BYTES];
    let Ok(read) = file.read(&mut head) else {
        return false;
    };
    head[..read].contains(&0)
}

/// True when `path` is worth opening in an editor at all.
///
/// Two gates, cheapest first: [`crate::DocType`] is an allowlist, so `.png`,
/// `.zip` and every other extension nobody edits here are rejected on the name
/// alone, and the content sniff then settles what a name cannot — a NUL-filled
/// `.log` is on the text allowlist and is still not a document.
///
/// One answer for the whole codebase. The file tree, the drop handler and the
/// folder search each used to decide this for themselves, and the search's
/// answer was the extension alone, so a binary wearing a text extension became
/// a search result whose "matching line" was a run of raw bytes.
///
/// Reads the file; see [`looks_binary`] on where that is affordable.
pub fn is_openable(path: &Path) -> bool {
    crate::DocType::of(path).is_document() && !looks_binary(path)
}
