//! Pinned Agent Skill root provenance (`SKILL.md` open, verification, and refresh).

use std::{
    fs::File,
    io::{Read, Seek},
    path::{Path, PathBuf},
    time::SystemTime,
};

use sha2::{Digest, Sha256};

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
use crate::fs_primitives::{O_CLOEXEC, O_DIRECTORY, O_NOFOLLOW, O_NONBLOCK, open_at};

use super::snapshot::{FileObjectId, FileSnapshot, FileStamp, SourceIdentity, file_object_id};

/// A filesystem identity captured when an editor opens a `SKILL.md` file.
///
/// The paths and identities are intentionally opaque to callers: only a
/// successful load or a verified save can create or refresh this binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillOrigin {
    lexical_entrypoint: PathBuf,
    lexical_root: PathBuf,
    canonical_root: PathBuf,
    root_identity: SkillObjectIdentity,
    entrypoint_identity: SkillObjectIdentity,
    entrypoint_stamp: FileStamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkillObjectIdentity {
    #[cfg(windows)]
    Windows(FileObjectId),
    #[cfg(unix)]
    Unix { device: u64, inode: u64 },
}

/// Root handle and component guards held while a Skill package is inspected.
///
/// Unix traversal uses `directory` as its descriptor-relative root. Windows
/// keeps every component handle open so the canonical route cannot be
/// renamed or replaced while path-based directory enumeration is in progress.
pub(crate) struct SkillOriginRoot {
    directory: File,
    canonical_root: PathBuf,
    _guards: Vec<File>,
}

impl SkillOriginRoot {
    pub(crate) fn directory(&self) -> &File {
        &self.directory
    }

    pub(crate) fn canonical_root(&self) -> &Path {
        &self.canonical_root
    }
}

impl SkillOrigin {
    /// The resolved root used by the frozen package and its navigation paths.
    pub fn canonical_root(&self) -> &Path {
        &self.canonical_root
    }

    pub(crate) fn lexical_root(&self) -> &Path {
        &self.lexical_root
    }

    pub(super) fn canonical_entrypoint_path(&self) -> PathBuf {
        self.canonical_root.join("SKILL.md")
    }

    pub(super) fn entrypoint_identity(&self) -> SkillObjectIdentity {
        self.entrypoint_identity
    }

    pub(super) fn entrypoint_stamp(&self) -> &FileStamp {
        &self.entrypoint_stamp
    }

    #[cfg(test)]
    pub(super) fn root_identity(&self) -> SkillObjectIdentity {
        self.root_identity
    }

    pub(crate) fn matches_source_path(&self, path: &Path) -> bool {
        absolute_lexical_path(path).is_ok_and(|path| {
            crate::workspace::long_path(&path)
                == crate::workspace::long_path(&self.lexical_entrypoint)
        })
    }

    pub(crate) fn matches_entrypoint(
        &self,
        identity: SkillObjectIdentity,
        byte_size: u64,
        digest: &[u8; 32],
        modified: Option<SystemTime>,
        object_id: Option<FileObjectId>,
    ) -> bool {
        self.entrypoint_identity == identity
            && self.entrypoint_stamp.len == byte_size
            && self.entrypoint_stamp.digest == *digest
            && self.entrypoint_stamp.modified == modified
            && self.entrypoint_stamp.object_id == object_id
    }

    pub(crate) fn open_root(&self) -> std::io::Result<SkillOriginRoot> {
        let mut opened = open_canonical_skill_directory(&self.canonical_root)?;
        if skill_object_identity(&opened.directory)? != self.root_identity {
            return Err(skill_source_changed_error());
        }
        let lexical_root = open_lexical_skill_directory(&self.lexical_root)?;
        if skill_object_identity(&lexical_root)? != self.root_identity {
            return Err(skill_source_changed_error());
        }
        opened.guards.push(lexical_root);
        Ok(SkillOriginRoot {
            directory: opened.directory,
            canonical_root: self.canonical_root.clone(),
            _guards: opened.guards,
        })
    }

    pub(super) fn open_root_for_save(&self) -> std::io::Result<SkillOriginRoot> {
        #[cfg(windows)]
        {
            let mut opened = open_canonical_skill_directory_for_save(&self.canonical_root)?;
            if skill_object_identity(&opened.directory)? != self.root_identity {
                return Err(skill_source_changed_error());
            }
            let lexical_root = open_lexical_skill_directory_for_save(&self.lexical_root)?;
            if skill_object_identity(&lexical_root)? != self.root_identity {
                return Err(skill_source_changed_error());
            }
            opened.guards.push(lexical_root);
            Ok(SkillOriginRoot {
                directory: opened.directory,
                canonical_root: self.canonical_root.clone(),
                _guards: opened.guards,
            })
        }
        #[cfg(not(windows))]
        {
            self.open_root()
        }
    }

    pub(super) fn refreshed_after_save(&self, path: &Path, expected: &FileStamp) -> Option<Self> {
        if !self.matches_source_path(path) {
            return None;
        }
        let refreshed = try_capture_skill_origin(path)?;
        (crate::workspace::long_path(&refreshed.lexical_entrypoint)
            == crate::workspace::long_path(&self.lexical_entrypoint)
            && refreshed.canonical_root == self.canonical_root
            && refreshed.root_identity == self.root_identity
            && refreshed.entrypoint_stamp == *expected)
            .then_some(refreshed)
    }
}

pub(super) struct OpenedSkillDirectory {
    #[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
    pub(super) directory: File,
    #[cfg(not(all(unix, any(target_os = "linux", target_os = "macos"))))]
    directory: File,
    guards: Vec<File>,
}

pub(super) fn is_skill_entrypoint(path: &Path) -> bool {
    path.file_name() == Some(std::ffi::OsStr::new("SKILL.md"))
}

fn absolute_lexical_path(path: &Path) -> std::io::Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

pub(super) fn try_capture_skill_origin(path: &Path) -> Option<SkillOrigin> {
    try_load_skill_source(path).map(|(_, _, origin)| origin)
}

/// Read `SKILL.md` through a pinned root. Failure to establish provenance is
/// deliberately distinct from failure to open the document: `load` falls back
/// to its ordinary editable-file path without granting Skill Review authority.
pub(super) fn try_load_skill_source(
    path: &Path,
) -> Option<(FileSnapshot, SourceIdentity, SkillOrigin)> {
    if !is_skill_entrypoint(path) {
        return None;
    }

    let lexical_entrypoint = absolute_lexical_path(path).ok()?;
    let lexical_root = lexical_entrypoint.parent()?.to_path_buf();
    let canonical_root = std::fs::canonicalize(&lexical_root).ok()?;
    let mut root = open_canonical_skill_directory(&canonical_root).ok()?;
    let root_identity = skill_object_identity(&root.directory).ok()?;
    let lexical_root_handle = open_lexical_skill_directory(&lexical_root).ok()?;
    if skill_object_identity(&lexical_root_handle).ok()? != root_identity {
        return None;
    }
    root.guards.push(lexical_root_handle);

    let mut entrypoint = open_skill_entrypoint(&root.directory, &canonical_root).ok()?;
    let before = entrypoint.metadata().ok()?;
    if !crate::fs_primitives::opened_metadata_is_regular_file(&before) {
        return None;
    }
    let entrypoint_identity = skill_object_identity(&entrypoint).ok()?;
    let object_id = file_object_id(&entrypoint).ok()?;
    let mut bytes = Vec::with_capacity(usize::try_from(before.len()).unwrap_or(0));
    entrypoint.read_to_end(&mut bytes).ok()?;
    #[cfg(test)]
    crate::test_faults::fire(&crate::test_faults::READ_RACE, ());
    let after = entrypoint.metadata().ok()?;
    if !crate::fs_primitives::opened_metadata_is_regular_file(&after)
        || before.len() != bytes.len() as u64
        || after.len() != bytes.len() as u64
        || before.modified().ok() != after.modified().ok()
        || skill_object_identity(&entrypoint).ok()? != entrypoint_identity
    {
        return None;
    }
    let stamp = FileStamp::from_bytes(&after, &bytes, object_id);

    // An in-place overwrite keeps the object, the length and the modification
    // time, so the digest of a second read through the same handle is what
    // tells a torn snapshot from a whole one.
    entrypoint.seek(std::io::SeekFrom::Start(0)).ok()?;
    let mut again = Vec::with_capacity(bytes.len());
    entrypoint.read_to_end(&mut again).ok()?;
    if Sha256::digest(&again).as_slice() != stamp.digest.as_slice() {
        return None;
    }
    #[cfg(test)]
    crate::test_faults::fire(&crate::test_faults::READ_REREAD, ());

    // Prove the directory entry still names the file read through this root,
    // after the last content read: a replacement during the second read would
    // otherwise pass it because this handle kept returning the old bytes.
    let reopened = open_skill_entrypoint(&root.directory, &canonical_root).ok()?;
    let reopened_metadata = reopened.metadata().ok()?;
    if !crate::fs_primitives::opened_metadata_is_regular_file(&reopened_metadata)
        || skill_object_identity(&reopened).ok()? != entrypoint_identity
        || reopened_metadata.len() != after.len()
        || reopened_metadata.modified().ok() != after.modified().ok()
    {
        return None;
    }

    let origin = SkillOrigin {
        lexical_entrypoint,
        lexical_root,
        canonical_root,
        root_identity,
        entrypoint_identity,
        entrypoint_stamp: stamp.clone(),
    };
    // Also ensure a symlinked ancestor still resolves to the pinned directory
    // after the entrypoint has been read.
    origin.open_root().ok()?;

    Some((
        FileSnapshot { bytes, stamp },
        SourceIdentity::Regular,
        origin,
    ))
}

pub(crate) fn skill_object_identity(file: &File) -> std::io::Result<SkillObjectIdentity> {
    #[cfg(windows)]
    {
        file_object_id(file)?
            .map(SkillObjectIdentity::Windows)
            .ok_or_else(|| std::io::Error::other("Windows file identity is unavailable"))
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let metadata = file.metadata()?;
        Ok(SkillObjectIdentity::Unix {
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = file;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "stable Skill file identity is unavailable on this target",
        ))
    }
}

pub(super) fn skill_source_changed_error() -> std::io::Error {
    std::io::Error::other("Agent Skill origin no longer names its loaded directory")
}

#[cfg(windows)]
fn open_skill_directory(path: &Path) -> std::io::Result<File> {
    use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
    // A read must not stop another editor from renaming an entry inside the
    // directory (its atomic save), so entries may be mutated while the route
    // is being read; the identity checks after every read are what keep the
    // route honest. A save keeps using the `_for_save` variant.
    open_skill_directory_with_share(path, (FILE_SHARE_READ | FILE_SHARE_WRITE).0)
}

#[cfg(windows)]
fn open_skill_directory_for_save(path: &Path) -> std::io::Result<File> {
    use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
    // Allow the sibling temp-file/replace sequence to mutate directory
    // entries while denying DELETE sharing keeps the authenticated route fixed.
    open_skill_directory_with_share(path, (FILE_SHARE_READ | FILE_SHARE_WRITE).0)
}

#[cfg(windows)]
fn open_skill_directory_with_share(path: &Path, share_mode: u32) -> std::io::Result<File> {
    let directory = crate::fs_primitives::open_directory_no_follow(path, share_mode)?;
    let metadata = directory.metadata()?;
    if !crate::fs_primitives::opened_metadata_is_regular_directory(&metadata) {
        return Err(skill_source_changed_error());
    }
    Ok(directory)
}

#[cfg(windows)]
fn open_lexical_skill_directory(path: &Path) -> std::io::Result<File> {
    open_skill_directory(path)
}

#[cfg(windows)]
fn open_lexical_skill_directory_for_save(path: &Path) -> std::io::Result<File> {
    open_skill_directory_for_save(path)
}

#[cfg(windows)]
fn open_canonical_skill_directory(path: &Path) -> std::io::Result<OpenedSkillDirectory> {
    open_canonical_skill_directory_with(path, open_skill_directory)
}

#[cfg(windows)]
fn open_canonical_skill_directory_for_save(path: &Path) -> std::io::Result<OpenedSkillDirectory> {
    open_canonical_skill_directory_with(path, open_skill_directory_for_save)
}

#[cfg(windows)]
fn open_canonical_skill_directory_with(
    path: &Path,
    open_directory: fn(&Path) -> std::io::Result<File>,
) -> std::io::Result<OpenedSkillDirectory> {
    if !path.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "canonical Agent Skill root must be absolute",
        ));
    }
    let mut ancestors = path.ancestors().map(Path::to_path_buf).collect::<Vec<_>>();
    ancestors.reverse();
    let mut guards = Vec::with_capacity(ancestors.len().saturating_sub(1));
    let mut directory = None;
    for ancestor in ancestors {
        let next = open_directory(&ancestor)?;
        if let Some(previous) = directory.replace(next) {
            guards.push(previous);
        }
    }
    Ok(OpenedSkillDirectory {
        directory: directory.ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "canonical Agent Skill root has no directory components",
            )
        })?,
        guards,
    })
}

#[cfg(windows)]
pub(super) fn open_skill_entrypoint(root: &File, canonical_root: &Path) -> std::io::Result<File> {
    use windows::Win32::Storage::FileSystem::{
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    let _ = root;
    // As [`super::snapshot::open_snapshot_file`]: sharing read only made an
    // external atomic save of `SKILL.md` fail while it was read; the entrypoint
    // identity and the directory-entry re-check in `try_load_skill_source`
    // still prove the bytes came from this package.
    crate::fs_primitives::open_entry_no_follow(
        &canonical_root.join("SKILL.md"),
        (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0,
    )
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
fn open_lexical_skill_directory(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt as _;

    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_DIRECTORY)
        .open(path)
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
pub(super) fn open_canonical_skill_directory(path: &Path) -> std::io::Result<OpenedSkillDirectory> {
    use std::os::unix::fs::OpenOptionsExt as _;

    if !path.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "canonical Agent Skill root must be absolute",
        ));
    }
    let mut directory = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_DIRECTORY)
        .open(Path::new("/"))?;
    let mut guards = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::RootDir | std::path::Component::CurDir => {}
            std::path::Component::Normal(name) => {
                let next = open_at(&directory, name, O_NOFOLLOW | O_DIRECTORY | O_CLOEXEC)?;
                if !next.metadata()?.is_dir() {
                    return Err(skill_source_changed_error());
                }
                guards.push(directory);
                directory = next;
            }
            std::path::Component::ParentDir | std::path::Component::Prefix(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "canonical Agent Skill root contains an invalid component",
                ));
            }
        }
    }
    Ok(OpenedSkillDirectory { directory, guards })
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
pub(super) fn open_skill_entrypoint(root: &File, _canonical_root: &Path) -> std::io::Result<File> {
    open_at(
        root,
        std::ffi::OsStr::new("SKILL.md"),
        O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC,
    )
}

#[cfg(not(any(windows, all(unix, any(target_os = "linux", target_os = "macos")))))]
fn open_lexical_skill_directory(_: &Path) -> std::io::Result<File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "no no-follow Agent Skill directory open is available on this target",
    ))
}

#[cfg(not(any(windows, all(unix, any(target_os = "linux", target_os = "macos")))))]
fn open_canonical_skill_directory(_: &Path) -> std::io::Result<OpenedSkillDirectory> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "no descriptor-root Agent Skill traversal is available on this target",
    ))
}

#[cfg(not(any(windows, all(unix, any(target_os = "linux", target_os = "macos")))))]
pub(super) fn open_skill_entrypoint(_: &File, _: &Path) -> std::io::Result<File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "no no-follow Agent Skill file open is available on this target",
    ))
}
