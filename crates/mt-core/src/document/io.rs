//! Reading and writing workspace files safely.
//!
//! Three invariants:
//!
//! * A save never clobbers a change made outside the app. We record the
//!   modification time and size seen when the file was loaded, and refuse to
//!   write if the file on disk no longer matches.
//! * Files stay ordinary files. No proprietary format, no reformatting, no
//!   forced newline conversion — a document written back unchanged is
//!   byte-identical to what was read.
//! * A file this app cannot decode is never silently rewritten as something
//!   else. Text is decoded through its detected encoding and re-encoded in the
//!   same one on save, so a GBK document opened and saved untouched stays GBK.

use std::path::{Path, PathBuf};

use encoding_rs::{Encoding, UTF_8};

mod commit;
mod encoding;
mod skill_origin;
mod snapshot;

pub use encoding::Newline;
pub use skill_origin::SkillOrigin;
pub(crate) use skill_origin::{SkillObjectIdentity, SkillOriginRoot, skill_object_identity};
pub use snapshot::{
    FileObjectId, FileStamp, SourceIdentity, file_object_id, paths_match, readable_regular_file,
    recovery_source_matches,
};

use encoding::{encode, sniff_encoding};
use skill_origin::{
    is_skill_entrypoint, open_skill_entrypoint, try_capture_skill_origin, try_load_skill_source,
};
use snapshot::{FileSnapshot, read_snapshot, source_identity};

/// A file loaded into the editor.
#[derive(Debug, Clone)]
pub struct LoadedFile {
    pub path: PathBuf,
    pub text: String,
    pub stamp: FileStamp,
    /// Original Skill package binding, present only when captured securely at
    /// load time (or refreshed by a verified Save As).
    pub skill_origin: Option<SkillOrigin>,
    /// The newline convention found in the file, so saving preserves it.
    pub newline: Newline,
    /// True when the file began with a UTF-8 BOM, which must be written back.
    pub had_bom: bool,
    /// The encoding the bytes were decoded from, so a save re-encodes in it.
    ///
    /// Almost always UTF-8. The exception is what this field exists for: a
    /// legacy GBK or Shift-JIS document decoded as UTF-8 becomes a wall of
    /// U+FFFD, and saving that back destroys the file. Carrying the encoding
    /// makes the round trip lossless instead.
    pub encoding: &'static Encoding,
    /// The decoder had to synthesize U+FFFD for bytes it could not represent.
    /// Saving to the original path is refused until the user explicitly
    /// chooses a UTF-8 conversion or Save As.
    pub decode_had_errors: bool,
    /// Whether the source path was a regular file or a symbolic link.
    pub source_identity: SourceIdentity,
}

impl LoadedFile {
    /// The origin captured when this `SKILL.md` was opened, if it could be
    /// bound to a stable root and opened source identity.
    pub fn skill_origin(&self) -> Option<&SkillOrigin> {
        self.skill_origin.as_ref()
    }

    /// The resolved target path, when the document was opened through a
    /// symbolic link.
    pub fn resolved_target(&self) -> Option<&Path> {
        match &self.source_identity {
            SourceIdentity::SymbolicLink {
                resolved_target, ..
            } => Some(resolved_target),
            SourceIdentity::Regular => None,
        }
    }
}

/// Read a file for editing.
///
/// Line endings are normalized to `\n` in memory — the editor and every parser
/// want one convention — and restored on save. Undecodable bytes are replaced
/// rather than rejected so a file with one bad byte still opens. The path is
/// expanded to its Windows long spelling first, so an opened 8.3 path meets
/// the long form `canonicalize` gives its resolved targets.
pub fn load(path: &Path) -> std::io::Result<LoadedFile> {
    let path = crate::workspace::long_path(path);
    let path = path.as_path();
    if is_skill_entrypoint(path)
        && let Some((snapshot, source_identity, skill_origin)) = try_load_skill_source(path)
    {
        return loaded_file_from_snapshot(path, snapshot, source_identity, Some(skill_origin));
    }

    const MAX_ATTEMPTS: usize = 3;

    let mut stable = None;
    for _ in 0..MAX_ATTEMPTS {
        let before = source_identity(path)?;
        let snapshot = read_snapshot(path)?;
        let after = source_identity(path)?;
        if before == after {
            stable = Some((snapshot, after));
            break;
        }
    }
    let (snapshot, source_identity) = stable.ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "file changed while being read",
        )
    })?;

    loaded_file_from_snapshot(path, snapshot, source_identity, None)
}

fn loaded_file_from_snapshot(
    path: &Path,
    snapshot: FileSnapshot,
    source_identity: SourceIdentity,
    skill_origin: Option<SkillOrigin>,
) -> std::io::Result<LoadedFile> {
    let (encoding, body, had_bom) = sniff_encoding(&snapshot.bytes);
    let (raw, decode_had_errors) = encoding.decode_without_bom_handling(body);
    let raw = raw.into_owned();

    let newline = Newline::detect(&raw);
    let text = if newline == Newline::Crlf {
        raw.replace("\r\n", "\n")
    } else {
        raw
    };

    Ok(LoadedFile {
        path: path.to_path_buf(),
        text,
        stamp: snapshot.stamp,
        skill_origin,
        newline,
        had_bom,
        encoding,
        decode_had_errors,
        source_identity,
    })
}

pub(crate) fn loaded_file_from_frozen_snapshot(
    path: &Path,
    bytes: Vec<u8>,
    stamp: FileStamp,
) -> std::io::Result<LoadedFile> {
    loaded_file_from_snapshot(
        path,
        FileSnapshot { bytes, stamp },
        SourceIdentity::Regular,
        None,
    )
}

/// Why a save did not happen.
#[derive(Debug)]
pub enum SaveError {
    /// The file changed on disk since it was loaded. The caller must resolve
    /// this with the user before overwriting.
    Conflict,
    /// Save As names an existing filesystem entry. Replacing it requires a
    /// separate, explicit overwrite decision.
    DestinationExists,
    /// The path no longer exists. Recreating it is a separate user decision.
    Missing,
    /// The path changed between regular-file and symbolic-link identity, or a
    /// link now points somewhere else.
    SourceIdentityChanged,
    /// Original bytes could not be decoded exactly.
    DecodeLoss,
    /// The editor contains text the original encoding cannot represent.
    Unrepresentable {
        encoding: &'static str,
    },
    /// A replacement may have raced an external writer. Listed paths are only
    /// locations whose current entries could be identity-checked; the list may
    /// be empty when a pinned root no longer has a trustworthy pathname. The
    /// editor buffer remains authoritative until the user resolves the result.
    ConcurrentCommit {
        preserved_paths: Vec<PathBuf>,
        outcome: ConcurrentCommitOutcome,
    },
    Io(std::io::Error),
}

/// What we could prove after a concurrent Windows replace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConcurrentCommitOutcome {
    /// The external bytes were put back at the original save destination and our prepared
    /// bytes were retained at one of `SaveError::ConcurrentCommit`'s paths.
    ExternalVersionRestored,
    /// The filesystem did not provide enough evidence to state which version
    /// is at the destination. `preserved_paths` lists only entries whose
    /// identities were still verifiable; it may be empty.
    Indeterminate,
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::Conflict => {
                f.write_str("the file changed on disk since it was opened; reload or save a copy")
            }
            SaveError::DestinationExists => {
                f.write_str("the save destination already exists; choose whether to replace it")
            }
            SaveError::Missing => {
                f.write_str("the source path no longer exists; recreate it or save a copy")
            }
            SaveError::SourceIdentityChanged => {
                f.write_str("the source path or symbolic-link target changed; save a copy")
            }
            SaveError::DecodeLoss => f.write_str(
                "the original bytes could not be decoded exactly; convert to UTF-8 or save a copy",
            ),
            SaveError::Unrepresentable { encoding } => write!(
                f,
                "the editor text cannot be represented as {encoding}; convert to UTF-8 or save a copy"
            ),
            SaveError::ConcurrentCommit {
                outcome: ConcurrentCommitOutcome::ExternalVersionRestored,
                ..
            } => f.write_str(
                "a concurrent write was restored to the original save destination; inspect the retained copy and save a copy",
            ),
            SaveError::ConcurrentCommit {
                outcome: ConcurrentCommitOutcome::Indeterminate,
                ..
            } => f.write_str(
                "a concurrent write made the save outcome indeterminate; inspect retained files and save a copy",
            ),
            SaveError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SaveError {}

/// Write `text` back to `file.path`, refusing if the file changed externally.
///
/// Returns the new stamp on success. `force` permits overwriting only the
/// fresh fingerprint observed for the user's explicit decision.
pub fn save(file: &LoadedFile, text: &str, force: bool) -> Result<FileStamp, SaveError> {
    let authorization = if force {
        SaveAuthorization::normal().authorize_current_overwrite(file)?
    } else {
        SaveAuthorization::normal()
    };
    save_with(file, text, &authorization).map(|saved| saved.stamp)
}

/// Explicit, composable permissions for one save attempt.
///
/// The source permission retains the exact object state observed when the user
/// made a destructive choice. Adding UTF-8 conversion never broadens that
/// source permission to a later external writer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveAuthorization {
    source: SourceSaveAuthorization,
    convert_to_utf8: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SourceSaveAuthorization {
    Normal,
    Overwrite { stamp: FileStamp },
    RecreateMissing,
}

impl SaveAuthorization {
    pub fn normal() -> Self {
        Self {
            source: SourceSaveAuthorization::Normal,
            convert_to_utf8: false,
        }
    }

    /// Record the exact current version the user chose to overwrite.
    pub fn authorize_current_overwrite(&self, file: &LoadedFile) -> Result<Self, SaveError> {
        let destination = current_save_destination(file)?;
        let mut authorization = self.clone();
        authorization.source = SourceSaveAuthorization::Overwrite {
            stamp: FileStamp::of(&destination).map_err(SaveError::Io)?,
        };
        Ok(authorization)
    }

    /// Record the exact disk version the user was shown when making the
    /// destructive choice, so a later change stays outside that decision.
    pub fn authorize_overwrite_of(&self, expected: FileStamp) -> Self {
        let mut authorization = self.clone();
        authorization.source = SourceSaveAuthorization::Overwrite { stamp: expected };
        authorization
    }

    /// Record that the user chose to recreate this currently missing regular
    /// source. A path that reappears before commit remains a conflict.
    pub fn authorize_missing_recreation(&self, file: &LoadedFile) -> Result<Self, SaveError> {
        if file.source_identity != SourceIdentity::Regular {
            return Err(SaveError::SourceIdentityChanged);
        }
        match source_identity(&file.path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let mut authorization = self.clone();
                authorization.source = SourceSaveAuthorization::RecreateMissing;
                Ok(authorization)
            }
            Ok(SourceIdentity::Regular) => Err(SaveError::Conflict),
            Ok(SourceIdentity::SymbolicLink { .. }) => Err(SaveError::SourceIdentityChanged),
            Err(error) => Err(SaveError::Io(error)),
        }
    }

    /// Add the user's explicit permission to replace the source encoding.
    pub fn enable_utf8_conversion(mut self) -> Self {
        self.convert_to_utf8 = true;
        self
    }
}

impl Default for SaveAuthorization {
    fn default() -> Self {
        Self::normal()
    }
}

/// Metadata produced by a successful save.
#[derive(Debug, Clone)]
pub struct SaveOutcome {
    pub stamp: FileStamp,
    pub encoding: &'static Encoding,
    pub had_bom: bool,
    pub source_identity: SourceIdentity,
    /// Refreshed only when this save began with a verified Skill origin and
    /// the original root still denotes the same directory after commit.
    pub skill_origin: Option<SkillOrigin>,
}

pub fn save_with(
    file: &LoadedFile,
    text: &str,
    authorization: &SaveAuthorization,
) -> Result<SaveOutcome, SaveError> {
    let skill_root = open_loaded_skill_root(file)?;
    let (destination, recreated_missing, expected) =
        save_destination(file, authorization, skill_root.as_ref())?;

    if file.decode_had_errors && !authorization.convert_to_utf8 {
        return Err(SaveError::DecodeLoss);
    }

    let encoding = if authorization.convert_to_utf8 {
        UTF_8
    } else {
        file.encoding
    };
    let had_bom = if authorization.convert_to_utf8 {
        false
    } else {
        file.had_bom
    };
    let bytes = encode(text, file.newline, had_bom, encoding)?;
    let staged = stage(&destination, &bytes)?;
    let canonical_source = file
        .skill_origin
        .as_ref()
        .map(SkillOrigin::canonical_entrypoint_path);
    let source_path = canonical_source.as_deref().unwrap_or(&file.path);
    let regular_source_identity = SourceIdentity::Regular;
    let expected_source_identity = if file.skill_origin.is_some() {
        &regular_source_identity
    } else {
        &file.source_identity
    };
    let expected_skill_entrypoint_identity =
        if matches!(&authorization.source, SourceSaveAuthorization::Normal) {
            file.skill_origin
                .as_ref()
                .map(SkillOrigin::entrypoint_identity)
        } else {
            None
        };
    let destination_authorization = match (recreated_missing, expected.as_ref()) {
        (true, None) => commit::DestinationAuthorization::CreateOnly,
        (false, Some(stamp)) => commit::DestinationAuthorization::ReplaceExpected(stamp),
        _ => return Err(SaveError::Conflict),
    };
    let committed = commit::execute(commit::CommitRequest {
        staged,
        source_path,
        expected_source_identity,
        destination: &destination,
        destination_authorization,
        prepared_bytes: &bytes,
        skill_root: skill_root.as_ref(),
        expected_skill_entrypoint_identity,
    })?;
    let stamp = committed.stamp;
    let source_identity = committed.source_identity;
    let skill_origin = file
        .skill_origin
        .as_ref()
        .and_then(|origin| origin.refreshed_after_save(&file.path, &stamp));

    Ok(SaveOutcome {
        stamp,
        encoding,
        had_bom,
        source_identity,
        skill_origin,
    })
}

fn save_destination(
    file: &LoadedFile,
    authorization: &SaveAuthorization,
    skill_root: Option<&SkillOriginRoot>,
) -> Result<(PathBuf, bool, Option<FileStamp>), SaveError> {
    if matches!(
        authorization.source,
        SourceSaveAuthorization::RecreateMissing
    ) {
        if file.source_identity != SourceIdentity::Regular {
            return Err(SaveError::SourceIdentityChanged);
        }
        let source_path = file
            .skill_origin
            .as_ref()
            .map(SkillOrigin::canonical_entrypoint_path)
            .unwrap_or_else(|| file.path.clone());
        return match source_identity(&source_path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok((source_path, true, None))
            }
            Ok(SourceIdentity::Regular) => Err(SaveError::Conflict),
            Ok(SourceIdentity::SymbolicLink { .. }) => Err(SaveError::SourceIdentityChanged),
            Err(error) => Err(SaveError::Io(error)),
        };
    }

    let destination = current_save_destination_with_root(
        file,
        skill_root,
        matches!(&authorization.source, SourceSaveAuthorization::Normal),
    )?;
    let current = FileStamp::of(&destination).map_err(SaveError::Io)?;
    let expected = match &authorization.source {
        SourceSaveAuthorization::Normal => {
            if current != file.stamp {
                return Err(SaveError::Conflict);
            }
            file.stamp.clone()
        }
        SourceSaveAuthorization::Overwrite { stamp } => {
            if current != *stamp {
                return Err(SaveError::Conflict);
            }
            stamp.clone()
        }
        SourceSaveAuthorization::RecreateMissing => unreachable!("handled above"),
    };
    Ok((destination, false, Some(expected)))
}

fn current_save_destination(file: &LoadedFile) -> Result<PathBuf, SaveError> {
    let skill_root = open_loaded_skill_root(file)?;
    current_save_destination_with_root(file, skill_root.as_ref(), false)
}

fn open_loaded_skill_root(file: &LoadedFile) -> Result<Option<SkillOriginRoot>, SaveError> {
    let Some(origin) = file.skill_origin.as_ref() else {
        return Ok(None);
    };
    if file.source_identity != SourceIdentity::Regular || !origin.matches_source_path(&file.path) {
        return Err(SaveError::SourceIdentityChanged);
    }
    origin
        .open_root_for_save()
        .map(Some)
        .map_err(|_| SaveError::SourceIdentityChanged)
}

fn current_save_destination_with_root(
    file: &LoadedFile,
    skill_root: Option<&SkillOriginRoot>,
    require_loaded_entrypoint_identity: bool,
) -> Result<PathBuf, SaveError> {
    if let Some(origin) = file.skill_origin.as_ref() {
        let root = skill_root.ok_or(SaveError::SourceIdentityChanged)?;
        let entrypoint = open_skill_entrypoint(root.directory(), root.canonical_root())
            .map_err(|_| SaveError::SourceIdentityChanged)?;
        let metadata = entrypoint
            .metadata()
            .map_err(|_| SaveError::SourceIdentityChanged)?;
        if !crate::fs_primitives::opened_metadata_is_regular_file(&metadata)
            || (require_loaded_entrypoint_identity
                && skill_object_identity(&entrypoint)
                    .map_err(|_| SaveError::SourceIdentityChanged)?
                    != origin.entrypoint_identity())
        {
            return Err(SaveError::SourceIdentityChanged);
        }
        return Ok(origin.canonical_entrypoint_path());
    }

    let current = match source_identity(&file.path) {
        Ok(identity) => identity,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(if file.source_identity == SourceIdentity::Regular {
                SaveError::Missing
            } else {
                SaveError::SourceIdentityChanged
            });
        }
        Err(err) => return Err(SaveError::Io(err)),
    };

    if current != file.source_identity {
        return Err(SaveError::SourceIdentityChanged);
    }

    let destination = match current {
        SourceIdentity::Regular => file.path.clone(),
        SourceIdentity::SymbolicLink {
            resolved_target, ..
        } => resolved_target,
    };
    if !destination.exists() {
        return Err(if file.source_identity == SourceIdentity::Regular {
            SaveError::Missing
        } else {
            SaveError::SourceIdentityChanged
        });
    }
    Ok(destination)
}

/// Write to a new path (Save As) and return the verified file identity.
///
/// Save As creates a new entry only. The caller must obtain a separate user
/// decision and call [`overwrite_as`] before replacing an existing entry.
pub fn save_as(
    path: &Path,
    text: &str,
    newline: Newline,
    had_bom: bool,
) -> Result<LoadedFile, SaveError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Err(SaveError::DestinationExists),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => save_as_with_snapshot(
            path,
            text,
            newline,
            had_bom,
            SaveAsTarget {
                source_identity: SourceIdentity::Regular,
                destination: path.to_path_buf(),
                expected: None,
                recreates_missing: true,
            },
        ),
        Err(error) => Err(SaveError::Io(error)),
    }
}

/// Immutable permission to replace a Save As destination.
///
/// This is captured while the confirmation is shown, not when its Replace
/// button is later pressed. Reusing it keeps a changed, removed, or retargeted
/// destination outside the user's original destructive decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveAsOverwriteAuthorization {
    source_path: PathBuf,
    source_identity: SourceIdentity,
    destination: PathBuf,
    expected: FileStamp,
}

impl SaveAsOverwriteAuthorization {
    /// Capture the exact existing entry the user may choose to replace.
    pub fn capture(path: &Path) -> Result<Self, SaveError> {
        let source_identity = match source_identity(path) {
            Ok(identity) => identity,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(SaveError::Missing);
            }
            Err(error) => return Err(SaveError::Io(error)),
        };
        let destination = match &source_identity {
            SourceIdentity::Regular => path.to_path_buf(),
            SourceIdentity::SymbolicLink {
                resolved_target, ..
            } => resolved_target.clone(),
        };
        let expected = FileStamp::of(&destination).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                SaveError::Missing
            } else {
                SaveError::Io(error)
            }
        })?;

        Ok(Self {
            source_path: path.to_path_buf(),
            source_identity,
            destination,
            expected,
        })
    }

    /// Refuse a later change before the document layer starts its write.
    pub fn verify(&self) -> Result<(), SaveError> {
        match source_identity(&self.source_path) {
            Ok(identity) if identity == self.source_identity => {}
            Ok(_) => return Err(SaveError::Conflict),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(SaveError::Conflict);
            }
            Err(error) => return Err(SaveError::Io(error)),
        }
        match FileStamp::of(&self.destination) {
            Ok(stamp) if stamp == self.expected => Ok(()),
            Ok(_) => Err(SaveError::Conflict),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(SaveError::Conflict),
            Err(error) => Err(SaveError::Io(error)),
        }
    }
}

/// Replace an existing Save As destination after an explicit user decision.
///
/// Prefer [`overwrite_as_authorized`] when the confirmation was asynchronous,
/// so the final commit uses the snapshot observed before the prompt appeared.
pub fn overwrite_as(
    path: &Path,
    text: &str,
    newline: Newline,
    had_bom: bool,
) -> Result<LoadedFile, SaveError> {
    let authorization = SaveAsOverwriteAuthorization::capture(path)?;
    overwrite_as_authorized(&authorization, text, newline, had_bom)
}

/// Replace a Save As destination using an earlier explicit authorization.
pub fn overwrite_as_authorized(
    authorization: &SaveAsOverwriteAuthorization,
    text: &str,
    newline: Newline,
    had_bom: bool,
) -> Result<LoadedFile, SaveError> {
    authorization.verify()?;
    save_as_with_snapshot(
        &authorization.source_path,
        text,
        newline,
        had_bom,
        SaveAsTarget {
            source_identity: authorization.source_identity.clone(),
            destination: authorization.destination.clone(),
            expected: Some(authorization.expected.clone()),
            recreates_missing: false,
        },
    )
}

struct SaveAsTarget {
    source_identity: SourceIdentity,
    destination: PathBuf,
    expected: Option<FileStamp>,
    recreates_missing: bool,
}

fn save_as_with_snapshot(
    path: &Path,
    text: &str,
    newline: Newline,
    had_bom: bool,
    target: SaveAsTarget,
) -> Result<LoadedFile, SaveError> {
    let path = crate::workspace::long_path(path);
    let path = path.as_path();
    let bytes = encode(text, newline, had_bom, UTF_8)?;
    let staged = stage(&target.destination, &bytes)?;
    let destination_authorization = match (target.recreates_missing, target.expected.as_ref()) {
        (true, None) => commit::DestinationAuthorization::CreateOnly,
        (false, Some(stamp)) => commit::DestinationAuthorization::ReplaceExpected(stamp),
        _ => return Err(SaveError::Conflict),
    };
    let committed = commit::execute(commit::CommitRequest {
        staged,
        source_path: path,
        expected_source_identity: &target.source_identity,
        destination: &target.destination,
        destination_authorization,
        prepared_bytes: &bytes,
        skill_root: None,
        expected_skill_entrypoint_identity: None,
    })?;
    let stamp = committed.stamp;
    let source_identity = committed.source_identity;
    let skill_origin =
        try_capture_skill_origin(path).filter(|origin| origin.entrypoint_stamp() == &stamp);

    Ok(LoadedFile {
        path: path.to_path_buf(),
        text: text.to_string(),
        stamp,
        skill_origin,
        newline,
        had_bom,
        encoding: UTF_8,
        decode_had_errors: false,
        source_identity,
    })
}

fn stage(path: &Path, bytes: &[u8]) -> Result<tempfile::NamedTempFile, SaveError> {
    // A sibling temporary file keeps the eventual rename/replace atomic. The
    // randomized name avoids collisions between concurrent saves.
    let parent = path.parent().unwrap_or(Path::new("."));
    let mut staged = crate::atomic_file::StagedFile::create_in(parent, ".markturbo-", "")
        .map_err(SaveError::Io)?;
    staged.write_all(bytes).map_err(SaveError::Io)?;
    staged.sync_all().map_err(SaveError::Io)?;
    Ok(staged.into_tempfile())
}

#[cfg(test)]
mod tests;
