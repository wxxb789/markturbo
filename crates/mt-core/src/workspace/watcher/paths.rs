//! Path normalization, Win32 verbatim/8.3 resolution, and exact-case watch
//! identity matching.

use std::path::{Path, PathBuf};

/// The one spelling watches are registered and events are matched by.
///
/// `canonicalize` on Windows yields the verbatim form (`\\?\C:\notes`,
/// `\\?\UNC\server\share`), while the workspace and the event paths usually
/// use the plain form. A literal comparison of the two fails exactly where it
/// matters most — a removed path has no canonical spelling left — so the
/// verbatim prefix is stripped before anything is registered or matched. The
/// spelling's case is kept: a directory with the case-sensitivity attribute
/// turned on spells `Plan.md` and `plan.md` as two different files, and the
/// two must stay two watches, two tabs and two paths.
///
/// The prefix is stripped only when Win32 would resolve the plain spelling to
/// the same entry: an empty component (a doubled separator), a component
/// Win32 rewrites (a trailing dot or space, a reserved device name, `..`) or
/// a result at or past `MAX_PATH` keeps the verbatim form, because
/// `\\?\C:\Windows\\win.ini` and `C:\Windows\win.ini` name different
/// entries.
///
/// The result is a path: a caller registers or opens with it as it was given,
/// minus a Windows verbatim prefix.
pub fn normalize_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(plain) = plain_verbatim_path(path) {
            return plain;
        }
    }
    path.to_path_buf()
}

/// The Windows verbatim prefix removed without checking that the plain
/// spelling names the same entry. Matching compares in this spelling so a
/// path Win32 keeps verbatim (a long one) lines up with the same tree's
/// shorter spelling; nothing is opened with it.
pub(crate) fn comparison_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(plain) = verbatim_prefix_removed(path) {
            return plain;
        }
    }
    path.to_path_buf()
}

#[cfg(windows)]
fn verbatim_prefix_removed(path: &Path) -> Option<PathBuf> {
    let raw = path.as_os_str().to_str()?;
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        return Some(PathBuf::from(format!(r"\\{rest}")));
    }
    let rest = raw.strip_prefix(r"\\?\")?;
    let bytes = rest.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(PathBuf::from(rest))
    } else {
        None
    }
}

#[cfg(windows)]
fn plain_verbatim_path(path: &Path) -> Option<PathBuf> {
    let plain = verbatim_prefix_removed(path)?;
    // Win32 rewrites plain components, so only a spelling already naming
    // the same entry may lose the prefix.
    let raw = plain.as_os_str().to_str()?;
    let body = if let Some(rest) = raw.strip_prefix(r"\\") {
        let (server, remainder) = rest.split_once('\\')?;
        let (share, tail) = match remainder.split_once('\\') {
            Some((share, tail)) => (share, Some(tail)),
            None => (remainder, None),
        };
        if !plain_name_is_verbatim_safe(server) || !plain_name_is_verbatim_safe(share) {
            return None;
        }
        tail
    } else {
        let bytes = raw.as_bytes();
        if bytes.len() < 3
            || !bytes[0].is_ascii_alphabetic()
            || bytes[1] != b':'
            || bytes[2] != b'\\'
        {
            return None;
        }
        Some(&raw[3..])
    };
    if body.is_some_and(|body| !plain_verbatim_body_is_safe(body)) {
        return None;
    }
    (raw.encode_utf16().count() < 260).then_some(plain)
}

#[cfg(windows)]
fn plain_verbatim_body_is_safe(body: &str) -> bool {
    if body.is_empty() {
        return true;
    }
    let body = body.strip_suffix('\\').unwrap_or(body);
    body.split('\\').all(plain_name_is_verbatim_safe)
}

#[cfg(windows)]
fn plain_name_is_verbatim_safe(name: &str) -> bool {
    const RESERVED: [&str; 22] = [
        "AUX", "NUL", "PRN", "CON", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];

    if name.is_empty() || name.encode_utf16().count() > 255 {
        return false;
    }
    if name.bytes().any(|byte| {
        byte <= 0x1f
            || matches!(
                byte,
                b'<' | b'>' | b':' | b'"' | b'/' | b'\\' | b'|' | b'?' | b'*'
            )
    }) {
        return false;
    }
    if name.ends_with([' ', '.']) {
        return false;
    }
    let base = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    !RESERVED
        .iter()
        .any(|reserved| base.eq_ignore_ascii_case(reserved))
}

/// Windows: `path` in the file system's long spelling, so a path held in its
/// 8.3 short form names the same file the way `canonicalize` names a symbolic
/// link's target. The final component takes the case on disk; a directory
/// component keeps the caller's case, so a case-only directory spelling stays
/// a different spelling, and no junction or directory symbolic link is
/// resolved. The input path is returned elsewhere and when no component
/// exists; a plain path whose tail is missing keeps the spelled tail under
/// its long, existing parent, while a verbatim spelling Win32 cannot resolve
/// is returned unchanged.
pub fn long_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        long_path_from(&normalize_path(path))
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// `GetLongPathNameW` on one spelling, never re-normalizing an ancestor: a
/// verbatim spelling Win32 cannot resolve, and any spelling with a `..`
/// component, is returned unchanged rather than rebuilt from its parents.
#[cfg(windows)]
fn long_path_from(path: &Path) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
    use windows::{Win32::Storage::FileSystem::GetLongPathNameW, core::PCWSTR};

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut buffer = vec![0u16; wide.len()];
    loop {
        // SAFETY: `wide` is NUL-terminated and `buffer` is a live buffer
        // whose length is passed in.
        let written = unsafe { GetLongPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buffer)) };
        if written == 0 {
            if !plain_rebuild_is_safe(path) {
                return path.to_path_buf();
            }
            return match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) => long_path_from(parent).join(name),
                _ => path.to_path_buf(),
            };
        }
        if (written as usize) < buffer.len() {
            buffer.truncate(written as usize);
            return std::ffi::OsString::from_wide(&buffer).into();
        }
        buffer.resize(written as usize + 1, 0);
    }
}

#[cfg(windows)]
fn plain_rebuild_is_safe(path: &Path) -> bool {
    use std::path::{Component, Prefix};

    path.components().all(|component| match component {
        Component::Prefix(prefix) => matches!(prefix.kind(), Prefix::Disk(_) | Prefix::UNC(..)),
        Component::RootDir | Component::Normal(_) => true,
        Component::CurDir | Component::ParentDir => false,
    })
}

/// Whether two paths name the same entry: the same spelling after the
/// Windows verbatim prefix is stripped. `Plan.md` and `plan.md` stay two
/// paths even in a directory whose case-sensitivity attribute is on.
pub fn paths_match(left: &Path, right: &Path) -> bool {
    normalize_path(left) == normalize_path(right)
}

/// Whether `path` is `root` or below it, by the exact spelling after the
/// Windows verbatim prefix is stripped.
pub fn path_is_covered(path: &Path, root: &Path) -> bool {
    path.starts_with(root) || comparison_path(path).starts_with(comparison_path(root))
}

/// The key a document is matched by: the normalized spelling of its path
/// and, when it was opened through a symbolic link, the normalized spelling
/// of the resolved target.
///
/// The key keeps the spelling's case, and every match is by the exact
/// spelling, so a directory that keeps `Plan.md` and `plan.md` apart opens,
/// watches and reloads both.
///
/// A key is a path as the document was opened (minus a Windows verbatim
/// prefix), never a folded comparison value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchIdentity {
    path: PathBuf,
    target: Option<PathBuf>,
}

impl WatchIdentity {
    /// The identity of the document at `path`, opened through
    /// `resolved_target` when it is a symbolic link.
    pub fn of(path: &Path, resolved_target: Option<&Path>) -> Self {
        Self {
            path: normalize_path(path),
            target: resolved_target.map(normalize_path),
        }
    }

    /// The normalized spelling of the document's own path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The normalized spelling of the resolved target, when the document was
    /// opened through a symbolic link.
    pub fn target(&self) -> Option<&Path> {
        self.target.as_deref()
    }

    /// Whether `key` names the document's path or, for a symbolic link, its
    /// resolved target, with the exact spelling.
    pub fn reads_exactly(&self, key: &Path) -> bool {
        self.path == key || self.target.as_deref() == Some(key)
    }
}
