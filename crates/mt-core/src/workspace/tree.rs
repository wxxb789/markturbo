//! Workspace directory tree.
//!
//! The filesystem is the source of truth. This module never caches file
//! contents — it caches only the tree shape, and re-reads on open.

use std::path::{Path, PathBuf};

use crate::DocType;

use super::walk;

/// A node in the workspace file tree.
#[derive(Debug, Clone)]
pub struct FileNode {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    /// Populated for directories. Empty until the node is expanded.
    pub children: Vec<FileNode>,
    /// `None` for directories.
    pub doc_type: Option<DocType>,
    /// True when the entry is a symlink or junction, whatever it points at.
    ///
    /// Recorded during the read because [`read_dir`] already holds the
    /// [`std::fs::FileType`]; deriving it later would cost a
    /// `symlink_metadata` per directory, which is the per-entry syscall this
    /// module is built to avoid. [`read_dir_deep`] is what consults it.
    pub is_symlink: bool,
}

impl FileNode {
    /// True when opening this file in the document view makes sense.
    ///
    /// **This reads the file** — see [`is_openable`] on where
    /// that is affordable. Never call it while listing a directory.
    pub fn is_openable(&self) -> bool {
        !self.is_dir && is_openable(&self.path)
    }
}

/// Re-exported so the workspace tree and its consumers share the same gate as
/// folder search and file opening.
pub use super::walk::is_openable;

/// Read one directory level.
///
/// Deliberately shallow: a workspace can be a monorepo, and eagerly walking it
/// would block startup. The tree fills in as the user expands.
pub fn read_dir(path: &Path) -> std::io::Result<Vec<FileNode>> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();

    for entry in walk::entries(path)? {
        let is_dir = entry.lists_as_directory();
        let doc_type = (!is_dir).then(|| DocType::of(&entry.path));
        let node = FileNode {
            name: entry.name,
            is_dir,
            is_symlink: entry.is_symlink,
            doc_type,
            children: Vec::new(),
            path: entry.path,
        };
        if is_dir {
            dirs.push(node)
        } else {
            files.push(node)
        }
    }

    // Directories first, then files, each case-insensitively by name — the
    // ordering every file explorer uses, and stable across platforms whose
    // `read_dir` order differs.
    let by_name = |a: &FileNode, b: &FileNode| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    };
    dirs.sort_by(by_name);
    files.sort_by(by_name);
    dirs.append(&mut files);
    Ok(dirs)
}

/// Read a directory recursively up to `depth` levels.
///
/// Used for the initial tree so the first screen is not empty, and for
/// expanding a node.
///
/// Symlinked directories are listed but never descended into, which is what
/// [`crate::workspace::search::document_paths`] already does and this did not.
/// A junction pointing at an ancestor — such as `node_modules/.bin` on Windows
/// or `latest -> .` in a build tree — otherwise makes every branch below it
/// `depth` levels deep again, and the read the explorer runs on a background
/// task never returns.
/// `depth` alone bounds the *recursion*, not the *work*: a cycle at depth 1 of
/// a depth-3 walk still multiplies out.
pub fn read_dir_deep(path: &Path, depth: usize) -> std::io::Result<Vec<FileNode>> {
    let mut nodes = read_dir(path)?;
    if depth > 0 {
        for node in nodes.iter_mut().filter(|n| n.is_dir && !n.is_symlink) {
            node.children = read_dir_deep(&node.path, depth - 1).unwrap_or_default();
        }
    }
    Ok(nodes)
}

/// Display path of `path` relative to the workspace root, with forward slashes
/// so the UI reads the same on every platform.
pub fn display_relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/")
}
