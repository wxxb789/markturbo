//! Race-checked document write commit protocol.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use super::skill_origin::skill_source_changed_error;
use super::{
    ConcurrentCommitOutcome, FileStamp, SaveError, SkillObjectIdentity, SkillOriginRoot,
    SourceIdentity, file_object_id, open_skill_entrypoint, skill_object_identity, source_identity,
};

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
mod skill_unix;
#[cfg(windows)]
mod windows_replace;

/// The caller's already-authorized state of the destination.
///
/// Save and Save As retain their distinct confirmation flows in `io`; this
/// capability only lets the shared commit protocol replace this exact version
/// or create an entry without clobbering anything that appeared meanwhile.
pub(super) enum DestinationAuthorization<'a> {
    ReplaceExpected(&'a FileStamp),
    CreateOnly,
}

pub(super) struct CommitRequest<'a> {
    pub(super) staged: tempfile::NamedTempFile,
    pub(super) source_path: &'a Path,
    pub(super) expected_source_identity: &'a SourceIdentity,
    pub(super) destination: &'a Path,
    pub(super) destination_authorization: DestinationAuthorization<'a>,
    pub(super) prepared_bytes: &'a [u8],
    pub(super) skill_root: Option<&'a SkillOriginRoot>,
    pub(super) expected_skill_entrypoint_identity: Option<SkillObjectIdentity>,
}

pub(super) struct CommitResult {
    pub(super) stamp: FileStamp,
    pub(super) source_identity: SourceIdentity,
}

pub(super) fn execute(request: CommitRequest<'_>) -> Result<CommitResult, SaveError> {
    let (expected_destination_stamp, recreates_missing) = match request.destination_authorization {
        DestinationAuthorization::ReplaceExpected(stamp) => (Some(stamp), false),
        DestinationAuthorization::CreateOnly => (None, true),
    };
    let (stamp, source_identity) = CommitPlan {
        source_path: request.source_path,
        expected_source_identity: request.expected_source_identity,
        destination: request.destination,
        expected_destination_stamp,
        recreates_missing,
        prepared_bytes: request.prepared_bytes,
        skill_root: request.skill_root,
        expected_skill_entrypoint_identity: request.expected_skill_entrypoint_identity,
    }
    .commit_staged(request.staged)?;
    Ok(CommitResult {
        stamp,
        source_identity,
    })
}

/// Immutable inputs for committing a fully staged document replacement.
///
/// Keeping every expected value together makes the two save entry points share
/// the same race-sensitive sequence without widening either write permission.
struct CommitPlan<'a> {
    source_path: &'a Path,
    expected_source_identity: &'a SourceIdentity,
    destination: &'a Path,
    expected_destination_stamp: Option<&'a FileStamp>,
    recreates_missing: bool,
    prepared_bytes: &'a [u8],
    skill_root: Option<&'a SkillOriginRoot>,
    expected_skill_entrypoint_identity: Option<SkillObjectIdentity>,
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
type SkillCommitPrecheck = skill_unix::SkillCommitPrecheck;

#[cfg(not(all(unix, any(target_os = "linux", target_os = "macos"))))]
type SkillCommitPrecheck = ();

impl CommitPlan<'_> {
    fn commit_staged(
        self,
        staged: tempfile::NamedTempFile,
    ) -> Result<(FileStamp, SourceIdentity), SaveError> {
        if let Some(root) = self.skill_root {
            #[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
            return self.commit_skill_unix(root, staged);
            #[cfg(windows)]
            return self.commit_skill_windows(root, staged);
            #[cfg(not(any(windows, all(unix, any(target_os = "linux", target_os = "macos")))))]
            {
                let _ = (root, staged);
                return Err(SaveError::SourceIdentityChanged);
            }
        }
        self.commit_unbound(staged)
    }

    #[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
    fn commit_skill_unix(
        self,
        root: &SkillOriginRoot,
        staged: tempfile::NamedTempFile,
    ) -> Result<(FileStamp, SourceIdentity), SaveError> {
        let (staged_file, kept_staged_path) = match staged.keep() {
            Ok(kept) => kept,
            Err(error) => {
                return Err(skill_unix::skill_commit_indeterminate_paths(
                    root,
                    error.file.path(),
                    None,
                ));
            }
        };
        if self.verify_preconditions().is_err() {
            return Err(skill_unix::skill_commit_indeterminate_paths(
                root,
                &kept_staged_path,
                None,
            ));
        }
        #[cfg(test)]
        crate::test_faults::fire(&crate::test_faults::SAVE_COMMIT, ());
        let _source_guard = guard_source_path(self.source_path, self.expected_source_identity)?;
        let precheck = match self.verify_preconditions()? {
            Some(precheck) => precheck,
            None => {
                return Err(skill_unix::skill_commit_indeterminate_paths(
                    root,
                    &kept_staged_path,
                    None,
                ));
            }
        };
        let (stamp, identity, pending) = skill_unix::commit_skill_staged_at_root(
            root,
            staged_file,
            kept_staged_path,
            precheck,
            self.recreates_missing,
            self.prepared_bytes,
        )?;
        #[cfg(test)]
        crate::test_faults::fire(&crate::test_faults::SAVE_POST_COMMIT, ());
        if verify_skill_committed_entry(root, &stamp, identity).is_err() {
            return Err(skill_unix::skill_commit_indeterminate(root, &pending));
        }
        skill_unix::finish_skill_commit(root, pending, &stamp, identity)?;
        Ok((stamp, SourceIdentity::Regular))
    }

    #[cfg(windows)]
    fn commit_skill_windows(
        self,
        root: &SkillOriginRoot,
        staged: tempfile::NamedTempFile,
    ) -> Result<(FileStamp, SourceIdentity), SaveError> {
        // This is the last pre-mutation check. `ReplaceFileW` does not provide
        // a compare-and-swap primitive, so Windows additionally proves what it
        // put in its backup after the replace and retains uncertain artifacts.
        self.verify_preconditions()?;
        #[cfg(test)]
        crate::test_faults::fire(&crate::test_faults::SAVE_COMMIT, ());
        // On Windows an open reparse point denies delete/retarget operations
        // on the link without holding the resolved target open across
        // ReplaceFileW. The guard remains live through final verification.
        let _source_guard = guard_source_path(self.source_path, self.expected_source_identity)?;
        // Test hooks model a writer acting after the user's decision. Re-check
        // every path after the hook so it cannot widen the approved write set.
        self.verify_preconditions()?;
        let stamp = commit(
            self.destination,
            staged,
            self.expected_destination_stamp,
            self.recreates_missing,
            self.prepared_bytes,
        )?;
        #[cfg(test)]
        crate::test_faults::fire(&crate::test_faults::SAVE_POST_COMMIT, ());
        let entrypoint = open_skill_entrypoint(root.directory(), root.canonical_root())
            .map_err(SaveError::Io)?;
        let identity = skill_object_identity(&entrypoint).map_err(SaveError::Io)?;
        if verify_skill_committed_entry(root, &stamp, identity).is_err() {
            return Err(SaveError::ConcurrentCommit {
                preserved_paths: vec![root.canonical_root().join("SKILL.md")],
                outcome: ConcurrentCommitOutcome::Indeterminate,
            });
        }
        Ok((stamp, SourceIdentity::Regular))
    }

    fn commit_unbound(
        self,
        staged: tempfile::NamedTempFile,
    ) -> Result<(FileStamp, SourceIdentity), SaveError> {
        self.verify_preconditions()?;
        #[cfg(test)]
        crate::test_faults::fire(&crate::test_faults::SAVE_COMMIT, ());
        let _source_guard = guard_source_path(self.source_path, self.expected_source_identity)?;
        self.verify_preconditions()?;
        let stamp = commit(
            self.destination,
            staged,
            self.expected_destination_stamp,
            self.recreates_missing,
            self.prepared_bytes,
        )?;
        #[cfg(test)]
        crate::test_faults::fire(&crate::test_faults::SAVE_POST_COMMIT, ());
        let source_identity = verify_committed_entry(
            self.source_path,
            self.expected_source_identity,
            self.destination,
            &stamp,
        )?;
        Ok((stamp, source_identity))
    }

    fn verify_preconditions(&self) -> Result<Option<SkillCommitPrecheck>, SaveError> {
        if let Some(root) = self.skill_root {
            verify_skill_path_preconditions(
                root,
                self.expected_destination_stamp,
                self.recreates_missing,
                self.expected_skill_entrypoint_identity,
            )
            .map(Some)
        } else {
            verify_path_preconditions(
                self.source_path,
                self.expected_source_identity,
                self.destination,
                self.expected_destination_stamp,
                self.recreates_missing,
            )?;
            Ok(None)
        }
    }
}

fn verify_path_preconditions(
    source_path: &Path,
    expected_source_identity: &SourceIdentity,
    destination: &Path,
    expected: Option<&FileStamp>,
    recreated_missing: bool,
) -> Result<(), SaveError> {
    if recreated_missing {
        return match source_identity(source_path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Ok(_) => Err(SaveError::Conflict),
            Err(error) => Err(SaveError::Io(error)),
        };
    }

    if source_identity(source_path).map_err(SaveError::Io)? != *expected_source_identity {
        return Err(SaveError::SourceIdentityChanged);
    }
    match FileStamp::of(destination) {
        Ok(current) if Some(&current) == expected => Ok(()),
        Ok(_) => Err(SaveError::Conflict),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(SaveError::Missing),
        Err(error) => Err(SaveError::Io(error)),
    }
}

/// Keeps a source symlink from being retargeted between the last check and
/// post-commit verification. The guard deliberately opens the reparse point,
/// never the resolved target: ReplaceFileW must remain free to replace that
/// target while the link stays stable.
struct SourcePathGuard {
    #[cfg(windows)]
    _reparse_point: Option<File>,
}

fn guard_source_path(
    source_path: &Path,
    expected_source_identity: &SourceIdentity,
) -> Result<SourcePathGuard, SaveError> {
    #[cfg(windows)]
    let reparse_point = match expected_source_identity {
        SourceIdentity::Regular => None,
        SourceIdentity::SymbolicLink { .. } => Some(
            super::snapshot::open_source_entry_guard(source_path).map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    SaveError::SourceIdentityChanged
                } else {
                    SaveError::Io(error)
                }
            })?,
        ),
    };

    if matches!(
        expected_source_identity,
        SourceIdentity::SymbolicLink { .. }
    ) {
        // For Windows this runs after the reparse-point handle is acquired.
        // On other platforms it is a conservative final identity check only;
        // it does not claim a portable compare-and-swap guarantee.
        if source_identity(source_path).map_err(SaveError::Io)? != *expected_source_identity {
            return Err(SaveError::SourceIdentityChanged);
        }
    }

    Ok(SourcePathGuard {
        #[cfg(windows)]
        _reparse_point: reparse_point,
    })
}

fn verify_committed_entry(
    source_path: &Path,
    expected_source_identity: &SourceIdentity,
    destination: &Path,
    committed_stamp: &FileStamp,
) -> Result<SourceIdentity, SaveError> {
    let current_source_identity =
        source_identity(source_path).map_err(|_| SaveError::ConcurrentCommit {
            preserved_paths: existing_paths([source_path, destination]),
            outcome: ConcurrentCommitOutcome::Indeterminate,
        })?;
    let source_stamp = FileStamp::of(source_path).map_err(|_| SaveError::ConcurrentCommit {
        preserved_paths: existing_paths([source_path, destination]),
        outcome: ConcurrentCommitOutcome::Indeterminate,
    })?;
    if current_source_identity == *expected_source_identity && source_stamp == *committed_stamp {
        Ok(current_source_identity)
    } else {
        Err(SaveError::ConcurrentCommit {
            preserved_paths: existing_paths([source_path, destination]),
            outcome: ConcurrentCommitOutcome::Indeterminate,
        })
    }
}

fn prepared_matches(stamp: &FileStamp, bytes: &[u8]) -> bool {
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    stamp.len == u64::try_from(bytes.len()).expect("buffer length fits u64")
        && stamp.digest == digest
}

fn fingerprint_open_file(file: &mut File) -> std::io::Result<FileStamp> {
    file.seek(SeekFrom::Start(0))?;
    let before = file.metadata()?;
    let object_id = file_object_id(file)?;
    let mut hasher = Sha256::new();
    let mut byte_size = 0_u64;
    let mut buffer = [0_u8; 8 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        byte_size = byte_size
            .checked_add(read as u64)
            .ok_or_else(|| std::io::Error::other("file size overflow"))?;
        hasher.update(&buffer[..read]);
    }
    let after = file.metadata()?;
    if before.len() != byte_size
        || after.len() != byte_size
        || before.modified().ok() != after.modified().ok()
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "file changed while being fingerprinted",
        ));
    }
    Ok(FileStamp {
        modified: after.modified().ok(),
        len: byte_size,
        digest: hasher.finalize().into(),
        object_id,
    })
}

fn skill_root_entrypoint_snapshot(
    root: &SkillOriginRoot,
) -> std::io::Result<(FileStamp, SkillObjectIdentity, File)> {
    let mut file = open_skill_entrypoint(root.directory(), root.canonical_root())?;
    if !crate::fs_primitives::opened_metadata_is_regular_file(&file.metadata()?) {
        return Err(skill_source_changed_error());
    }
    let identity = skill_object_identity(&file)?;
    let stamp = fingerprint_open_file(&mut file)?;
    if skill_object_identity(&file)? != identity {
        return Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "Agent Skill entrypoint changed while being fingerprinted",
        ));
    }
    Ok((stamp, identity, file))
}

fn verify_skill_path_preconditions(
    root: &SkillOriginRoot,
    expected: Option<&FileStamp>,
    recreated_missing: bool,
    expected_identity: Option<SkillObjectIdentity>,
) -> Result<SkillCommitPrecheck, SaveError> {
    match skill_root_entrypoint_snapshot(root) {
        Ok(_) if recreated_missing => Err(SaveError::Conflict),
        Ok((_, identity, _)) if expected_identity.is_some_and(|expected| expected != identity) => {
            Err(SaveError::SourceIdentityChanged)
        }
        Ok((current, identity, file)) if Some(&current) == expected => {
            #[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
            {
                Ok(skill_unix::SkillCommitPrecheck::existing(
                    current, identity, file,
                ))
            }
            #[cfg(not(all(unix, any(target_os = "linux", target_os = "macos"))))]
            {
                drop(file);
                let _ = identity;
                Ok(())
            }
        }
        Ok(_) => Err(SaveError::Conflict),
        Err(error) if recreated_missing && error.kind() == std::io::ErrorKind::NotFound => {
            #[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
            {
                Ok(skill_unix::SkillCommitPrecheck::missing())
            }
            #[cfg(not(all(unix, any(target_os = "linux", target_os = "macos"))))]
            {
                Ok(())
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(SaveError::Missing),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Err(SaveError::Conflict),
        Err(error) if error.kind() == std::io::ErrorKind::Other => {
            Err(SaveError::SourceIdentityChanged)
        }
        Err(error) => Err(SaveError::Io(error)),
    }
}

#[cfg(any(windows, all(unix, any(target_os = "linux", target_os = "macos"))))]
fn verify_skill_committed_entry(
    root: &SkillOriginRoot,
    committed_stamp: &FileStamp,
    committed_identity: SkillObjectIdentity,
) -> Result<(), SaveError> {
    let mut file = open_skill_entrypoint(root.directory(), root.canonical_root())
        .map_err(|_| SaveError::SourceIdentityChanged)?;
    if !crate::fs_primitives::opened_metadata_is_regular_file(
        &file
            .metadata()
            .map_err(|_| SaveError::SourceIdentityChanged)?,
    ) {
        return Err(SaveError::SourceIdentityChanged);
    }
    let identity = skill_object_identity(&file).map_err(|_| SaveError::SourceIdentityChanged)?;
    let stamp = fingerprint_open_file(&mut file).map_err(|_| SaveError::SourceIdentityChanged)?;
    if stamp == *committed_stamp && identity == committed_identity {
        Ok(())
    } else {
        Err(SaveError::SourceIdentityChanged)
    }
}

#[cfg(not(windows))]
fn commit(
    path: &Path,
    temp: tempfile::NamedTempFile,
    _expected: Option<&FileStamp>,
    recreated_missing: bool,
    bytes: &[u8],
) -> Result<FileStamp, SaveError> {
    if recreated_missing {
        temp.persist_noclobber(path).map_err(|error| {
            if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                SaveError::Conflict
            } else {
                SaveError::Io(error.error)
            }
        })?;
    } else {
        // The caller made the same preflight check immediately before this
        // atomic persist. POSIX does not offer a portable compare-and-swap.
        temp.persist(path)
            .map_err(|error| SaveError::Io(error.error))?;
    }

    verify_prepared_destination(path, bytes)
}

#[cfg(windows)]
use windows_replace::commit;

fn verify_prepared_destination(path: &Path, bytes: &[u8]) -> Result<FileStamp, SaveError> {
    let stamp = FileStamp::of(path).map_err(SaveError::Io)?;
    if prepared_matches(&stamp, bytes) {
        Ok(stamp)
    } else {
        Err(SaveError::ConcurrentCommit {
            preserved_paths: vec![path.to_path_buf()],
            outcome: ConcurrentCommitOutcome::Indeterminate,
        })
    }
}

fn existing_paths<const N: usize>(paths: [&Path; N]) -> Vec<PathBuf> {
    let mut existing = Vec::new();
    extend_existing_paths(&mut existing, paths);
    existing
}

fn extend_existing_paths<const N: usize>(existing: &mut Vec<PathBuf>, paths: [&Path; N]) {
    for path in paths.into_iter().filter(|path| path.exists()) {
        let path = path.to_path_buf();
        if !existing.contains(&path) {
            existing.push(path);
        }
    }
}
