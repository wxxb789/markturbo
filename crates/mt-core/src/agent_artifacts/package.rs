//! Frozen Agent Skill package snapshots and headless Review request building.
//!
//! The snapshot owns the exact inventory and bytes disclosed to Review. Reads
//! fail closed for symbolic links and revalidate against the same file identity
//! before a result may be used for navigation or another operation.

use std::ffi::OsStr;
use std::fmt;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::document::io::{self as document_io, SkillOrigin};
use crate::review::{
    ArtifactLens, ByteRange, MAX_SKILL_FILE_BYTES, MAX_SKILL_PACKAGE_BYTES,
    ReviewRequest as DocumentReviewRequest, ReviewValidationError, SkillFilePayload, SkillPackage,
    SkillPackageError, SkillPackageFile, SkillPackageOmission, SourceAnchor, SourceLocation,
    SourceSnapshot,
};

mod references;
mod source;
#[cfg(test)]
mod tests;

/// Whether Review covers one whole source or an explicit editor selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewTarget {
    Document,
    Selection,
}

/// Inputs for building an immutable Review request.
///
/// `source_text` is the current editor text. For a clean Agent Skill entrypoint
/// the package is read from disk; when it is dirty, this text is the exact
/// entrypoint payload frozen into the package. The request borrows all source
/// data only for the duration of [`build_review_request`].
pub struct ReviewRequestBuildRequest<'a> {
    target: ReviewTarget,
    lens: ArtifactLens,
    source_path: Option<&'a Path>,
    source_text: &'a str,
    selection: Option<&'a Range<usize>>,
    snapshot: SourceSnapshot,
    skill_entrypoint_is_dirty: bool,
    skill_origin: Option<&'a SkillOrigin>,
}

impl<'a> ReviewRequestBuildRequest<'a> {
    pub fn new(
        target: ReviewTarget,
        lens: ArtifactLens,
        source_path: Option<&'a Path>,
        source_text: &'a str,
        selection: Option<&'a Range<usize>>,
        snapshot: SourceSnapshot,
        skill_entrypoint_is_dirty: bool,
    ) -> Self {
        Self {
            target,
            lens,
            source_path,
            source_text,
            selection,
            snapshot,
            skill_entrypoint_is_dirty,
            skill_origin: None,
        }
    }

    /// Attach the origin captured by `document::io::load`. Agent Skill Review
    /// rejects a missing origin instead of deriving provenance from a path.
    pub fn with_skill_origin(mut self, origin: Option<&'a SkillOrigin>) -> Self {
        self.skill_origin = origin;
        self
    }
}

/// A validated Review request and, for Agent Skills, its frozen source identity.
pub struct ReviewRequestBuildResult {
    request: DocumentReviewRequest,
    skill_package: Option<FrozenSkillPackage>,
}

impl ReviewRequestBuildResult {
    pub fn into_parts(self) -> (DocumentReviewRequest, Option<FrozenSkillPackage>) {
        (self.request, self.skill_package)
    }
}

/// Why a headless Review request or frozen Agent Skill package could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewRequestBuildError {
    AgentSkillRootUnavailable,
    AgentSkillEntrypointUnavailable,
    AgentSkillSourceUnavailable,
    AgentSkillSelectionUnsupported,
    AgentSkillPathIsNotUtf8,
    AgentSkillReadFailed,
    AgentSkillSourceChanged,
    AgentSkillFileTooLarge { byte_size: u64 },
    AgentSkillPackageTooLarge { byte_size: u64 },
    InvalidAgentSkillPackage(SkillPackageError),
    InvalidSelection,
    InvalidRequest(ReviewValidationError),
}

impl fmt::Display for ReviewRequestBuildError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AgentSkillRootUnavailable => {
                formatter.write_str("Agent Skill directory is unavailable")
            }
            Self::AgentSkillEntrypointUnavailable => {
                formatter.write_str("Agent Skill entrypoint is unavailable")
            }
            Self::AgentSkillSourceUnavailable => {
                formatter.write_str("Agent Skill source has no verified load-time origin")
            }
            Self::AgentSkillSelectionUnsupported => {
                formatter.write_str("Agent Skill Review cannot use a selection")
            }
            Self::AgentSkillPathIsNotUtf8 => {
                formatter.write_str("Agent Skill path is not valid UTF-8")
            }
            Self::AgentSkillReadFailed => {
                formatter.write_str("Agent Skill source could not be read")
            }
            Self::AgentSkillSourceChanged => {
                formatter.write_str("Agent Skill source changed while preparing Review")
            }
            Self::AgentSkillFileTooLarge { byte_size } => write!(
                formatter,
                "Agent Skill file is {byte_size} bytes, above the {MAX_SKILL_FILE_BYTES}-byte source limit"
            ),
            Self::AgentSkillPackageTooLarge { byte_size } => write!(
                formatter,
                "Agent Skill package is {byte_size} bytes, above the {MAX_SKILL_PACKAGE_BYTES}-byte source limit"
            ),
            Self::InvalidAgentSkillPackage(error) => error.fmt(formatter),
            Self::InvalidSelection => formatter.write_str("selection is outside the frozen source"),
            Self::InvalidRequest(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for ReviewRequestBuildError {}

/// Build a provider-independent Review request from frozen source inputs.
///
/// Agent Skill requests require the whole `SKILL.md` entrypoint and freeze the
/// complete disclosed inventory. A selection over that entrypoint is rejected;
/// ordinary document and selection requests keep their canonical source
/// coordinates.
pub fn build_review_request(
    request: ReviewRequestBuildRequest<'_>,
) -> Result<ReviewRequestBuildResult, ReviewRequestBuildError> {
    let ReviewRequestBuildRequest {
        target,
        lens,
        source_path,
        source_text,
        selection,
        snapshot,
        skill_entrypoint_is_dirty,
        skill_origin,
    } = request;

    match target {
        ReviewTarget::Selection
            if lens == ArtifactLens::AgentSkill && source_path.is_some_and(is_skill_entrypoint) =>
        {
            Err(ReviewRequestBuildError::AgentSkillSelectionUnsupported)
        }
        ReviewTarget::Document
            if lens == ArtifactLens::AgentSkill && source_path.is_some_and(is_skill_entrypoint) =>
        {
            let source_path =
                source_path.ok_or(ReviewRequestBuildError::AgentSkillEntrypointUnavailable)?;
            let origin =
                skill_origin.ok_or(ReviewRequestBuildError::AgentSkillSourceUnavailable)?;
            if !origin.matches_source_path(source_path) {
                return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
            }
            let entrypoint = if skill_entrypoint_is_dirty {
                RequestedEntrypoint::EditorText(source_text)
            } else {
                RequestedEntrypoint::Disk
            };
            let skill_package = build_frozen_agent_skill_package(origin, entrypoint)?;
            let request =
                DocumentReviewRequest::agent_skill(skill_package.package().clone(), snapshot)
                    .map_err(ReviewRequestBuildError::InvalidRequest)?;
            Ok(ReviewRequestBuildResult {
                request,
                skill_package: Some(skill_package),
            })
        }
        _ if lens == ArtifactLens::AgentSkill => {
            Err(ReviewRequestBuildError::AgentSkillEntrypointUnavailable)
        }
        ReviewTarget::Document => {
            let request = DocumentReviewRequest::document(lens, source_text, snapshot)
                .map_err(ReviewRequestBuildError::InvalidRequest)?;
            Ok(ReviewRequestBuildResult {
                request,
                skill_package: None,
            })
        }
        ReviewTarget::Selection => {
            let range = selection.ok_or(ReviewRequestBuildError::InvalidSelection)?;
            if range.is_empty() || source_text.get(range.clone()).is_none() {
                return Err(ReviewRequestBuildError::InvalidSelection);
            }
            let absolute_range = ByteRange::new(range.start as u64, range.end as u64)
                .map_err(ReviewRequestBuildError::InvalidRequest)?;
            let request =
                DocumentReviewRequest::selection(lens, source_text, absolute_range, snapshot)
                    .map_err(ReviewRequestBuildError::InvalidRequest)?;
            Ok(ReviewRequestBuildResult {
                request,
                skill_package: None,
            })
        }
    }
}

fn is_skill_entrypoint(path: &Path) -> bool {
    path.file_name() == Some(OsStr::new("SKILL.md"))
}

#[derive(Clone, Copy)]
enum RequestedEntrypoint<'a> {
    Disk,
    EditorText(&'a str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntrypointSource {
    Disk,
    EditorText,
}

/// One immutable Agent Skill snapshot. All fields stay private so callers can
/// neither broaden the disclosed package nor replace the identities it owns.
#[derive(Clone)]
pub struct FrozenSkillPackage {
    inner: Arc<FrozenSkillPackageInner>,
}

struct FrozenSkillPackageInner {
    origin: SkillOrigin,
    entrypoint_source: EntrypointSource,
    entrypoint_identity: Option<source::SkillSourceIdentity>,
    package: SkillPackage,
    supporting_files: Vec<source::SkillSourceIdentity>,
}

impl FrozenSkillPackage {
    /// The exact package payload disclosed to the provider request.
    pub fn package(&self) -> &SkillPackage {
        &self.inner.package
    }

    /// The filesystem root whose contents were inventoried.
    pub fn root(&self) -> &Path {
        self.inner.origin.canonical_root()
    }

    /// Whether a filesystem change path is the package root or beneath either
    /// the loaded lexical root or its authenticated canonical root.
    ///
    /// This accepts paths that no longer exist, as watcher events commonly
    /// describe removed files. Equivalent spellings are resolved through the
    /// existing path identity check only when the literal component paths do
    /// not already establish containment.
    pub fn path_affects_root(&self, candidate: &Path) -> bool {
        let origin = &self.inner.origin;
        skill_path_is_root_or_below(origin.lexical_root(), candidate)
            || skill_path_is_root_or_below(origin.canonical_root(), candidate)
    }

    /// Whether this frozen package uses editor text rather than a disk-backed
    /// SKILL.md entrypoint. Such an entrypoint has no disk identity for
    /// navigation; callers must resolve it against the matching editor source.
    pub fn entrypoint_is_editor_text(&self) -> bool {
        self.inner.entrypoint_source == EntrypointSource::EditorText
    }

    pub fn revalidate(&self) -> Result<(), ReviewRequestBuildError> {
        let requested_entrypoint = match self.inner.entrypoint_source {
            EntrypointSource::Disk => RequestedEntrypoint::Disk,
            EntrypointSource::EditorText => {
                let Some(file) = self
                    .inner
                    .package
                    .files()
                    .iter()
                    .find(|file| file.path == "SKILL.md")
                else {
                    return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
                };
                let SkillFilePayload::Utf8 { content } = &file.payload else {
                    return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
                };
                RequestedEntrypoint::EditorText(content)
            }
        };
        let current = build_frozen_agent_skill_package(&self.inner.origin, requested_entrypoint)?;
        if current.inner.package == self.inner.package
            && current.inner.entrypoint_identity == self.inner.entrypoint_identity
            && current.inner.supporting_files == self.inner.supporting_files
        {
            Ok(())
        } else {
            Err(ReviewRequestBuildError::AgentSkillSourceChanged)
        }
    }

    /// Whether an open editor path names one of this snapshot's supporting files.
    pub fn contains_supporting_path(&self, candidate: &Path) -> bool {
        self.inner.supporting_files.iter().any(|file| {
            source::package_path(self.inner.origin.canonical_root(), &file.path)
                .is_ok_and(|path| document_io::paths_match(&path, candidate))
        })
    }

    /// Read a disk-backed package file through the authenticated root,
    /// refusing links and returning bytes only when they match the frozen
    /// identity and digest. Editor-only SKILL.md content returns `None`.
    pub fn read_frozen_path(&self, candidate: &Path) -> Option<Vec<u8>> {
        source::read_frozen_source(
            &self.inner.origin,
            candidate,
            self.inner.entrypoint_identity.as_ref(),
            &self.inner.supporting_files,
        )
        .map(|source| source.bytes)
    }

    /// Build an editable source document for a frozen supporting file without
    /// reopening its path. The returned file has no Skill entrypoint origin.
    pub fn load_frozen_supporting_file(
        &self,
        candidate: &Path,
    ) -> Option<crate::document::io::LoadedFile> {
        let source = source::read_frozen_source(
            &self.inner.origin,
            candidate,
            None,
            &self.inner.supporting_files,
        )?;
        let canonical_path =
            source::package_path(self.inner.origin.canonical_root(), &source.relative_path).ok()?;
        document_io::loaded_file_from_frozen_snapshot(&canonical_path, source.bytes, source.stamp)
            .ok()
    }

    /// Resolve only an anchor already validated against this exact package.
    /// The model supplies a relative name, never an executable path or action.
    pub fn resolve_anchor(&self, anchor: &SourceAnchor) -> Option<(PathBuf, usize)> {
        let SourceAnchor::AgentSkillFile { path, location } = anchor else {
            return None;
        };
        let file = self
            .inner
            .package
            .files()
            .iter()
            .find(|file| file.path == path.as_str())?;
        let offset = match &file.payload {
            SkillFilePayload::Utf8 { content } => {
                let raw_offset = review_location_offset(*location, content)?;
                let transform = if file.path == "SKILL.md"
                    && self.inner.entrypoint_source == EntrypointSource::EditorText
                {
                    source::SkillEditorTextTransform::IDENTITY
                } else if file.path == "SKILL.md" {
                    self.inner.entrypoint_identity.as_ref()?.editor_transform?
                } else {
                    self.inner
                        .supporting_files
                        .iter()
                        .find(|source| source.path == file.path)?
                        .editor_transform?
                };
                skill_editor_offset(content, raw_offset, transform)?
            }
            SkillFilePayload::RawBinary { .. } => {
                let SourceLocation::ByteRange { start, .. } = location else {
                    return None;
                };
                usize::try_from(*start).ok()?
            }
            SkillFilePayload::Binary { .. } => return None,
        };
        source::navigation_path(&self.inner.origin, path)
            .ok()
            .map(|path| (path, offset))
    }
}

/// Resolve a document-scoped finding to its source byte offset.
///
/// Agent Skill file anchors are resolved against a [`FrozenSkillPackage`]
/// instead, because they must be limited to its disclosed inventory.
pub fn resolve_document_anchor_offset(anchor: &SourceAnchor, source: &str) -> Option<usize> {
    match anchor {
        SourceAnchor::Document { location } => review_location_offset(*location, source),
        SourceAnchor::DocumentWide => Some(0),
        SourceAnchor::AgentSkillFile { .. } => None,
    }
}

fn build_frozen_agent_skill_package(
    origin: &SkillOrigin,
    requested_entrypoint: RequestedEntrypoint<'_>,
) -> Result<FrozenSkillPackage, ReviewRequestBuildError> {
    let allow_dirty_entrypoint = matches!(requested_entrypoint, RequestedEntrypoint::EditorText(_));
    let dirty_entrypoint_byte_size = match requested_entrypoint {
        RequestedEntrypoint::Disk => None,
        RequestedEntrypoint::EditorText(text) => Some(text.len() as u64),
    };
    let inventory = source::acquire_skill_inventory(origin, dirty_entrypoint_byte_size)?;
    let frozen_origin = inventory.origin;
    let mut omissions = inventory
        .omissions
        .into_iter()
        .map(|omission| match omission.kind {
            source::SkillOmissionKind::Symlink => {
                SkillPackageOmission::symlink(omission.path, "symbolic link omitted")
                    .map_err(ReviewRequestBuildError::InvalidAgentSkillPackage)
            }
            source::SkillOmissionKind::NonRegular => {
                SkillPackageOmission::new(omission.path, "non-regular file omitted", false)
                    .map_err(ReviewRequestBuildError::InvalidAgentSkillPackage)
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    omissions.sort_by(|left, right| left.path.as_bytes().cmp(right.path.as_bytes()));

    let mut files = Vec::with_capacity(inventory.files.len().saturating_add(1));
    let mut supporting_files = Vec::with_capacity(inventory.files.len().saturating_sub(1));
    let mut entrypoint_identity = None;
    for source in inventory.files {
        let relative_path = source.identity.path.as_str();
        let is_entrypoint = relative_path == "SKILL.md";

        let file = skill_package_file_from_disk_bytes(
            relative_path,
            &source.bytes,
            if is_entrypoint {
                "skill entrypoint"
            } else {
                "supporting file"
            },
        )?;
        files.push(file);
        if is_entrypoint {
            entrypoint_identity = Some(source.identity);
        } else {
            supporting_files.push(source.identity);
        }
    }

    if allow_dirty_entrypoint {
        // The editor snapshot remains authoritative even if the root entrypoint
        // is missing, a link, unreadable, or too large on disk.
        omissions.retain(|omission| omission.path != "SKILL.md");
        if files.len().saturating_add(omissions.len()) >= source::MAX_AGENT_SKILL_INVENTORY_ENTRIES
        {
            return Err(ReviewRequestBuildError::AgentSkillPackageTooLarge {
                byte_size: u64::MAX,
            });
        }
        let RequestedEntrypoint::EditorText(text) = requested_entrypoint else {
            unreachable!("dirty Agent Skill source must use editor text");
        };
        let file = SkillPackageFile::text("SKILL.md", text, "skill entrypoint")
            .map_err(ReviewRequestBuildError::InvalidAgentSkillPackage)?;
        files.push(file);
    }

    references::disclose_missing_references(&files, &mut omissions);

    let entrypoint_source = match requested_entrypoint {
        RequestedEntrypoint::Disk => EntrypointSource::Disk,
        RequestedEntrypoint::EditorText(_) => EntrypointSource::EditorText,
    };
    let package = SkillPackage::new(files, omissions)
        .map_err(ReviewRequestBuildError::InvalidAgentSkillPackage)?;
    origin
        .open_root()
        .map_err(|_| ReviewRequestBuildError::AgentSkillSourceChanged)?;
    Ok(FrozenSkillPackage {
        inner: Arc::new(FrozenSkillPackageInner {
            origin: frozen_origin,
            entrypoint_source,
            entrypoint_identity,
            package,
            supporting_files,
        }),
    })
}

fn skill_package_file_from_disk_bytes(
    relative_path: &str,
    bytes: &[u8],
    inclusion_reason: &str,
) -> Result<SkillPackageFile, ReviewRequestBuildError> {
    let byte_size = bytes.len() as u64;
    let file = if crate::workspace::walk::bytes_look_binary(bytes) {
        SkillPackageFile::binary_metadata(
            relative_path,
            byte_size,
            crate::hex::sha256(bytes),
            inclusion_reason,
        )
    } else if let Ok(text) = std::str::from_utf8(bytes) {
        SkillPackageFile::text(relative_path, text, inclusion_reason)
    } else {
        SkillPackageFile::binary_metadata(
            relative_path,
            byte_size,
            crate::hex::sha256(bytes),
            inclusion_reason,
        )
    };
    file.map_err(ReviewRequestBuildError::InvalidAgentSkillPackage)
}

fn skill_path_is_root_or_below(root: &Path, candidate: &Path) -> bool {
    fn safely_below(root: &Path, candidate: &Path) -> bool {
        candidate.strip_prefix(root).is_ok_and(|relative| {
            relative
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
        })
    }

    if safely_below(root, candidate) {
        return true;
    }

    // Watchers may spell an existing root with a different path identity (in
    // particular, with or without Windows' verbatim prefix). Walk the event's
    // ancestors so deleted leaves still match through an existing parent.
    // The component check rejects paths that only reach the root through `..`.
    let mut ancestor = candidate;
    loop {
        if document_io::paths_match(root, ancestor) && safely_below(ancestor, candidate) {
            return true;
        }
        let Some(parent) = ancestor.parent() else {
            return false;
        };
        if parent == ancestor {
            return false;
        }
        ancestor = parent;
    }
}

fn review_location_offset(location: SourceLocation, source: &str) -> Option<usize> {
    match location {
        SourceLocation::ByteRange { start, .. } => usize::try_from(start).ok(),
        SourceLocation::LineRange { start, .. } => {
            let line = usize::try_from(start).ok()?;
            if line == 0 {
                return None;
            }
            if line == 1 {
                return Some(0);
            }
            source
                .match_indices('\n')
                .nth(line - 2)
                .map(|(offset, _)| offset + 1)
        }
    }
}

/// `document::io::load` removes a UTF-8 BOM and normalizes CRLF to LF. Map a
/// frozen source anchor to the corresponding editor-buffer offset.
fn skill_editor_offset(
    source: &str,
    raw_offset: usize,
    transform: source::SkillEditorTextTransform,
) -> Option<usize> {
    let bytes = source.as_bytes();
    if raw_offset > bytes.len() || !source.is_char_boundary(raw_offset) {
        return None;
    }
    let bom_length =
        if transform.strip_utf8_bom && bytes.starts_with(&[0xef, 0xbb, 0xbf]) && raw_offset >= 3 {
            3
        } else {
            0
        };
    let removed_cr = if transform.normalize_crlf {
        bytes
            .iter()
            .enumerate()
            .take(raw_offset)
            .filter(|(index, byte)| **byte == b'\r' && bytes.get(index + 1) == Some(&b'\n'))
            .count()
    } else {
        0
    };
    raw_offset.checked_sub(bom_length + removed_cr)
}
