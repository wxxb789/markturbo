//! Authenticated Agent Skill inventory acquisition and frozen-source
//! revalidation against load-time file identities.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::SystemTime;

use sha2::{Digest as _, Sha256};

#[cfg(test)]
use crate::document::io::SkillOriginRoot;
use crate::document::io::{self as document_io, FileObjectId, SkillObjectIdentity, SkillOrigin};
use crate::review::{MAX_SKILL_FILE_BYTES, MAX_SKILL_PACKAGE_BYTES};

use super::ReviewRequestBuildError;

mod paths;
mod platform;

pub(super) use paths::{navigation_path, package_path};
use paths::{normalized_skill_origin_path, validate_skill_relative_path};
use platform::{
    OpenedSkillEntry, SkillDirectoryEntry, open_and_classify_entry, open_skill_file,
    visit_skill_directory_entries,
};

pub(super) const MAX_AGENT_SKILL_INVENTORY_ENTRIES: usize = 1_024;
pub(super) const MAX_AGENT_SKILL_DIRECTORY_DEPTH: usize = 32;

/// Identity captured while securely opening and reading one source file.
#[derive(PartialEq, Eq)]
pub(super) struct SkillSourceIdentity {
    pub(super) path: String,
    pub(super) byte_size: u64,
    pub(super) digest: [u8; 32],
    pub(super) modified: Option<SystemTime>,
    pub(super) object_identity: SkillObjectIdentity,
    pub(super) object_id: Option<FileObjectId>,
    pub(super) editor_transform: Option<SkillEditorTextTransform>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SkillEditorTextTransform {
    pub(super) strip_utf8_bom: bool,
    pub(super) normalize_crlf: bool,
}

impl SkillEditorTextTransform {
    pub(super) const IDENTITY: Self = Self {
        strip_utf8_bom: false,
        normalize_crlf: false,
    };
}

/// A source file read through the authenticated Skill root.
pub(super) struct SkillSourceFile {
    pub(super) bytes: Vec<u8>,
    pub(super) identity: SkillSourceIdentity,
}

#[derive(Clone, Copy)]
pub(super) enum SkillOmissionKind {
    Symlink,
    NonRegular,
}

/// An inventory omission before package-specific labels are assigned.
pub(super) struct SkillSourceOmission {
    pub(super) path: String,
    pub(super) kind: SkillOmissionKind,
}

/// Successfully read bytes and inventory, still bound to the load-time origin.
pub(super) struct AcquiredSkillInventory {
    pub(super) origin: SkillOrigin,
    pub(super) files: Vec<SkillSourceFile>,
    pub(super) omissions: Vec<SkillSourceOmission>,
}

/// Verified bytes and file stamp for a file in a frozen source inventory.
pub(super) struct VerifiedFrozenSource {
    pub(super) relative_path: String,
    pub(super) bytes: Vec<u8>,
    pub(super) stamp: document_io::FileStamp,
}

struct InventoriedSkillFile {
    relative_path: String,
    file: File,
}

struct InventoryWalk {
    files: Vec<InventoriedSkillFile>,
    omissions: Vec<SkillSourceOmission>,
    held_directories: Vec<File>,
    visited_directories: usize,
    allow_dirty_entrypoint: bool,
}

impl InventoryWalk {
    fn new(allow_dirty_entrypoint: bool) -> Self {
        Self {
            files: Vec::new(),
            omissions: Vec::new(),
            held_directories: Vec::new(),
            visited_directories: 1,
            allow_dirty_entrypoint,
        }
    }

    fn push_omission(
        &mut self,
        path: String,
        kind: SkillOmissionKind,
    ) -> Result<(), ReviewRequestBuildError> {
        ensure_skill_inventory_room(&self.files, &self.omissions, self.allow_dirty_entrypoint)?;
        self.omissions.push(SkillSourceOmission { path, kind });
        Ok(())
    }

    fn collect_directory(
        &mut self,
        directory: &File,
        directory_path: &Path,
        relative_directory: &str,
        depth: usize,
    ) -> Result<(), ReviewRequestBuildError> {
        if depth > MAX_AGENT_SKILL_DIRECTORY_DEPTH {
            return Err(ReviewRequestBuildError::AgentSkillPackageTooLarge {
                byte_size: u64::MAX,
            });
        }
        visit_skill_directory_entries(directory, directory_path, &mut |entry| {
            self.collect_entry(directory, directory_path, relative_directory, depth, entry)
        })
    }

    fn collect_entry(
        &mut self,
        directory: &File,
        directory_path: &Path,
        relative_directory: &str,
        depth: usize,
        entry: SkillDirectoryEntry,
    ) -> Result<(), ReviewRequestBuildError> {
        let file_name = entry
            .name
            .to_str()
            .ok_or(ReviewRequestBuildError::AgentSkillPathIsNotUtf8)?;
        let relative_path = if relative_directory.is_empty() {
            file_name.to_owned()
        } else {
            let mut path = String::with_capacity(relative_directory.len() + 1 + file_name.len());
            path.push_str(relative_directory);
            path.push('/');
            path.push_str(file_name);
            path
        };
        validate_skill_relative_path(&relative_path)?;
        let skip_dirty_entrypoint = self.allow_dirty_entrypoint && relative_path == "SKILL.md";
        let opened = {
            let files = &self.files;
            let omissions = &self.omissions;
            let allow_dirty_entrypoint = self.allow_dirty_entrypoint;
            let visited_directories = &mut self.visited_directories;
            open_and_classify_entry(
                directory,
                directory_path,
                entry,
                skip_dirty_entrypoint,
                || record_skill_directory(visited_directories),
                || ensure_skill_inventory_room(files, omissions, allow_dirty_entrypoint),
            )?
        };
        match opened {
            OpenedSkillEntry::SkipDirtyEntrypoint => {}
            OpenedSkillEntry::Directory { path, file } => {
                self.collect_directory(&file, &path, &relative_path, depth.saturating_add(1))?;
                self.held_directories.push(file);
            }
            OpenedSkillEntry::File(file) => {
                self.files.push(InventoriedSkillFile {
                    relative_path,
                    file,
                });
            }
            OpenedSkillEntry::Omission(kind) => {
                self.push_omission(relative_path, kind)?;
            }
        }
        Ok(())
    }
}

fn ensure_skill_inventory_room(
    files: &[InventoriedSkillFile],
    omissions: &[SkillSourceOmission],
    allow_dirty_entrypoint: bool,
) -> Result<(), ReviewRequestBuildError> {
    let omission_count = if allow_dirty_entrypoint {
        omissions
            .iter()
            .filter(|omission| omission.path != "SKILL.md")
            .count()
    } else {
        omissions.len()
    };
    if files.len().saturating_add(omission_count) >= MAX_AGENT_SKILL_INVENTORY_ENTRIES {
        Err(ReviewRequestBuildError::AgentSkillPackageTooLarge {
            byte_size: u64::MAX,
        })
    } else {
        Ok(())
    }
}

fn record_skill_directory(visited_directories: &mut usize) -> Result<(), ReviewRequestBuildError> {
    *visited_directories = visited_directories.checked_add(1).ok_or(
        ReviewRequestBuildError::AgentSkillPackageTooLarge {
            byte_size: u64::MAX,
        },
    )?;
    if *visited_directories > MAX_AGENT_SKILL_INVENTORY_ENTRIES {
        Err(ReviewRequestBuildError::AgentSkillPackageTooLarge {
            byte_size: u64::MAX,
        })
    } else {
        Ok(())
    }
}

/// Acquire every source through the exact origin captured when the entrypoint was loaded.
///
/// Directory handles remain alive until all inventoried files have been read,
/// and the returned origin is only produced after a second root-identity check.
pub(super) fn acquire_skill_inventory(
    origin: &SkillOrigin,
    dirty_entrypoint_byte_size: Option<u64>,
) -> Result<AcquiredSkillInventory, ReviewRequestBuildError> {
    let allow_dirty_entrypoint = dirty_entrypoint_byte_size.is_some();
    let root = origin
        .open_root()
        .map_err(|_| ReviewRequestBuildError::AgentSkillSourceChanged)?;
    #[cfg(test)]
    crate::test_faults::fire(&crate::test_faults::SKILL_ROOT_VALIDATED, ());

    if let Some(byte_size) = dirty_entrypoint_byte_size
        && byte_size > MAX_SKILL_FILE_BYTES
    {
        return Err(ReviewRequestBuildError::AgentSkillFileTooLarge { byte_size });
    }
    // Unsaved entrypoint text is disclosed too, so reserve its bytes before
    // reading any supporting files against the shared package limit.
    let mut total_byte_size = dirty_entrypoint_byte_size.unwrap_or_default();
    if total_byte_size > MAX_SKILL_PACKAGE_BYTES {
        return Err(ReviewRequestBuildError::AgentSkillPackageTooLarge {
            byte_size: total_byte_size,
        });
    }

    let mut walk = InventoryWalk::new(allow_dirty_entrypoint);
    walk.collect_directory(root.directory(), root.canonical_root(), "", 0)?;
    let _held_directories = walk.held_directories;
    let mut inventoried_files = walk.files;
    inventoried_files.sort_by(|left, right| {
        left.relative_path
            .as_bytes()
            .cmp(right.relative_path.as_bytes())
    });
    let mut files = Vec::with_capacity(inventoried_files.len());
    let mut found_entrypoint = false;
    for inventoried in inventoried_files {
        let relative_path = inventoried.relative_path;
        if allow_dirty_entrypoint && relative_path == "SKILL.md" {
            continue;
        }
        let source = read_opened_skill_supporting_file(inventoried.file, &relative_path)?;
        if relative_path == "SKILL.md" {
            if !origin.matches_entrypoint(
                source.identity.object_identity,
                source.identity.byte_size,
                &source.identity.digest,
                source.identity.modified,
                source.identity.object_id,
            ) {
                return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
            }
            found_entrypoint = true;
        }
        total_byte_size = total_byte_size
            .checked_add(source.identity.byte_size)
            .ok_or(ReviewRequestBuildError::AgentSkillPackageTooLarge {
                byte_size: u64::MAX,
            })?;
        if total_byte_size > MAX_SKILL_PACKAGE_BYTES {
            return Err(ReviewRequestBuildError::AgentSkillPackageTooLarge {
                byte_size: total_byte_size,
            });
        }
        files.push(source);
    }
    if !allow_dirty_entrypoint && !found_entrypoint {
        return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
    }

    // The canonical descriptor remained authoritative throughout traversal;
    // this second check rejects an ancestor alias changed during inventory.
    origin
        .open_root()
        .map_err(|_| ReviewRequestBuildError::AgentSkillSourceChanged)?;

    Ok(AcquiredSkillInventory {
        origin: origin.clone(),
        files,
        omissions: walk.omissions,
    })
}

#[cfg(test)]
pub(super) fn read_regular_skill_supporting_file(
    root: &SkillOriginRoot,
    relative_path: &str,
) -> Result<SkillSourceFile, ReviewRequestBuildError> {
    let file = open_skill_file(root, relative_path)
        .map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?;
    read_opened_skill_supporting_file(file, relative_path)
}

fn read_opened_skill_supporting_file(
    mut file: File,
    relative_path: &str,
) -> Result<SkillSourceFile, ReviewRequestBuildError> {
    let before = file
        .metadata()
        .map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?;
    if !crate::fs_primitives::opened_metadata_is_regular_file(&before) {
        return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
    }
    if before.len() > MAX_SKILL_FILE_BYTES {
        return Err(ReviewRequestBuildError::AgentSkillFileTooLarge {
            byte_size: before.len(),
        });
    }
    let object_id = document_io::file_object_id(&file)
        .map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?;
    let object_identity = document_io::skill_object_identity(&file)
        .map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?;
    let mut bytes = Vec::with_capacity(usize::try_from(before.len()).unwrap_or(0));
    file.by_ref()
        .take(MAX_SKILL_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?;
    if bytes.len() as u64 > MAX_SKILL_FILE_BYTES {
        return Err(ReviewRequestBuildError::AgentSkillFileTooLarge {
            byte_size: bytes.len() as u64,
        });
    }
    let after = file
        .metadata()
        .map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?;
    if !crate::fs_primitives::opened_metadata_is_regular_file(&after)
        || before.len() != bytes.len() as u64
        || after.len() != bytes.len() as u64
        || before.modified().ok() != after.modified().ok()
        || document_io::skill_object_identity(&file)
            .map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?
            != object_identity
    {
        return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
    }
    Ok(SkillSourceFile {
        identity: SkillSourceIdentity {
            path: relative_path.to_owned(),
            byte_size: after.len(),
            digest: Sha256::digest(&bytes).into(),
            modified: after.modified().ok(),
            object_identity,
            object_id,
            editor_transform: skill_editor_text_transform(&bytes),
        },
        bytes,
    })
}

pub(super) fn read_frozen_source(
    origin: &SkillOrigin,
    candidate: &Path,
    entrypoint: Option<&SkillSourceIdentity>,
    supporting_files: &[SkillSourceIdentity],
) -> Option<VerifiedFrozenSource> {
    let relative_path = normalized_skill_origin_path(origin, candidate).ok()?;
    let expected = if relative_path == "SKILL.md" {
        entrypoint
    } else {
        supporting_files
            .iter()
            .find(|source| source.path == relative_path)
    }?;
    let root = origin.open_root().ok()?;
    let file = open_skill_file(&root, &relative_path).ok()?;
    let (bytes, stamp) = read_opened_frozen_source(file, expected)?;
    origin.open_root().ok()?;
    Some(VerifiedFrozenSource {
        relative_path,
        bytes,
        stamp,
    })
}

fn read_opened_frozen_source(
    mut file: File,
    expected: &SkillSourceIdentity,
) -> Option<(Vec<u8>, document_io::FileStamp)> {
    let Ok(before) = file.metadata() else {
        return None;
    };
    if !crate::fs_primitives::opened_metadata_is_regular_file(&before)
        || before.len() != expected.byte_size
        || before.modified().ok() != expected.modified
    {
        return None;
    }
    let Ok(object_identity) = document_io::skill_object_identity(&file) else {
        return None;
    };
    let Ok(object_id) = document_io::file_object_id(&file) else {
        return None;
    };
    if object_identity != expected.object_identity || object_id != expected.object_id {
        return None;
    }

    let mut bytes = Vec::with_capacity(usize::try_from(expected.byte_size).ok()?);
    file.by_ref()
        .take(MAX_SKILL_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let byte_size = bytes.len() as u64;
    if byte_size > MAX_SKILL_FILE_BYTES {
        return None;
    }

    let Ok(after) = file.metadata() else {
        return None;
    };
    let digest: [u8; 32] = Sha256::digest(&bytes).into();
    if byte_size != expected.byte_size
        || !crate::fs_primitives::opened_metadata_is_regular_file(&after)
        || after.len() != byte_size
        || after.modified().ok() != expected.modified
        || document_io::skill_object_identity(&file).ok() != Some(expected.object_identity)
        || document_io::file_object_id(&file).ok() != Some(expected.object_id)
        || digest != expected.digest
    {
        return None;
    }
    let stamp = document_io::FileStamp::from_bytes(&after, &bytes, object_id);
    Some((bytes, stamp))
}

fn skill_editor_text_transform(bytes: &[u8]) -> Option<SkillEditorTextTransform> {
    let (body, strip_utf8_bom) = if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        (&bytes[3..], true)
    } else {
        (bytes, false)
    };
    let text = std::str::from_utf8(body).ok()?;
    Some(SkillEditorTextTransform {
        strip_utf8_bom,
        normalize_crlf: document_io::Newline::detect(text) == document_io::Newline::Crlf,
    })
}
