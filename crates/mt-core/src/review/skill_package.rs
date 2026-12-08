//! Deterministic, bounded Agent Skill package contracts and length-delimited
//! source framing.

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    MAX_SKILL_FILE_BYTES, MAX_SKILL_PACKAGE_BYTES, ReviewValidationError, non_empty,
    normalize_relative_path,
};

/// A regular file entry in an Agent Skill package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillPackageFile {
    pub path: String,
    pub byte_size: u64,
    pub inclusion_reason: String,
    pub payload: SkillFilePayload,
}

impl SkillPackageFile {
    pub fn text(
        path: impl AsRef<str>,
        content: impl Into<String>,
        inclusion_reason: impl Into<String>,
    ) -> Result<Self, SkillPackageError> {
        let content = content.into();
        let byte_size = content.len() as u64;
        Self::new(
            path,
            byte_size,
            inclusion_reason,
            SkillFilePayload::Utf8 { content },
        )
    }

    pub fn binary_metadata(
        path: impl AsRef<str>,
        byte_size: u64,
        sha256: impl Into<String>,
        inclusion_reason: impl Into<String>,
    ) -> Result<Self, SkillPackageError> {
        Self::new(
            path,
            byte_size,
            inclusion_reason,
            SkillFilePayload::Binary {
                sha256: sha256.into(),
            },
        )
    }

    pub fn binary_raw(
        path: impl AsRef<str>,
        bytes: impl Into<Vec<u8>>,
        sha256: impl Into<String>,
        inclusion_reason: impl Into<String>,
    ) -> Result<Self, SkillPackageError> {
        let bytes = bytes.into();
        let byte_size = bytes.len() as u64;
        Self::new(
            path,
            byte_size,
            inclusion_reason,
            SkillFilePayload::RawBinary {
                bytes,
                sha256: sha256.into(),
            },
        )
    }

    fn new(
        path: impl AsRef<str>,
        byte_size: u64,
        inclusion_reason: impl Into<String>,
        payload: SkillFilePayload,
    ) -> Result<Self, SkillPackageError> {
        let path = normalize_relative_path(path.as_ref()).map_err(SkillPackageError::Validation)?;
        let inclusion_reason = non_empty(inclusion_reason.into(), "inclusion reason")
            .map_err(SkillPackageError::Validation)?;
        if byte_size > MAX_SKILL_FILE_BYTES {
            return Err(SkillPackageError::FileTooLarge {
                path,
                byte_size,
                limit: MAX_SKILL_FILE_BYTES,
            });
        }
        match &payload {
            SkillFilePayload::Utf8 { content } if content.len() as u64 != byte_size => {
                return Err(SkillPackageError::PayloadSizeMismatch {
                    path,
                    declared: byte_size,
                    actual: content.len() as u64,
                });
            }
            SkillFilePayload::RawBinary { bytes, .. } if bytes.len() as u64 != byte_size => {
                return Err(SkillPackageError::PayloadSizeMismatch {
                    path,
                    declared: byte_size,
                    actual: bytes.len() as u64,
                });
            }
            SkillFilePayload::Binary { sha256 } if !valid_sha256(sha256) => {
                return Err(SkillPackageError::InvalidSha256);
            }
            SkillFilePayload::RawBinary { bytes, sha256 } if !sha256_matches(bytes, sha256) => {
                return Err(SkillPackageError::InvalidSha256);
            }
            _ => {}
        }
        Ok(Self {
            path,
            byte_size,
            inclusion_reason,
            payload,
        })
    }

    pub fn is_binary_metadata_only(&self) -> bool {
        matches!(self.payload, SkillFilePayload::Binary { .. })
    }

    pub fn raw_bytes(&self) -> Option<&[u8]> {
        match &self.payload {
            SkillFilePayload::Utf8 { content } => Some(content.as_bytes()),
            SkillFilePayload::RawBinary { bytes, .. } => Some(bytes),
            SkillFilePayload::Binary { .. } => None,
        }
    }

    /// Validate a value that came from serde rather than one of the
    /// constructors above. Decoding is deliberately not a bypass around the
    /// package size, path, or payload invariants.
    fn validate(&self) -> Result<(), SkillPackageError> {
        let normalized =
            normalize_relative_path(&self.path).map_err(SkillPackageError::Validation)?;
        if normalized != self.path {
            return Err(SkillPackageError::Validation(
                ReviewValidationError::AnchorPathNotNormalized,
            ));
        }
        if self.inclusion_reason.trim().is_empty() {
            return Err(SkillPackageError::Validation(
                ReviewValidationError::EmptyText("inclusion reason"),
            ));
        }
        if self.byte_size > MAX_SKILL_FILE_BYTES {
            return Err(SkillPackageError::FileTooLarge {
                path: self.path.clone(),
                byte_size: self.byte_size,
                limit: MAX_SKILL_FILE_BYTES,
            });
        }
        match &self.payload {
            SkillFilePayload::Utf8 { content } => {
                if content.len() as u64 != self.byte_size {
                    return Err(SkillPackageError::PayloadSizeMismatch {
                        path: self.path.clone(),
                        declared: self.byte_size,
                        actual: content.len() as u64,
                    });
                }
            }
            SkillFilePayload::Binary { sha256 } => {
                if !valid_sha256(sha256) {
                    return Err(SkillPackageError::InvalidSha256);
                }
            }
            SkillFilePayload::RawBinary { bytes, sha256 } => {
                if bytes.len() as u64 != self.byte_size {
                    return Err(SkillPackageError::PayloadSizeMismatch {
                        path: self.path.clone(),
                        declared: self.byte_size,
                        actual: bytes.len() as u64,
                    });
                }
                if !sha256_matches(bytes, sha256) {
                    return Err(SkillPackageError::InvalidSha256);
                }
            }
        }
        Ok(())
    }

    fn source_content(&self) -> Cow<'_, [u8]> {
        match &self.payload {
            SkillFilePayload::Utf8 { content } => Cow::Borrowed(content.as_bytes()),
            SkillFilePayload::RawBinary { bytes, .. } => Cow::Borrowed(bytes),
            SkillFilePayload::Binary { sha256 } => {
                let canonical = crate::hex::decode::<32>(sha256)
                    .map(|digest| crate::hex::encode(&digest))
                    .unwrap_or_else(|| sha256.clone());
                Cow::Owned(crate::model::metadata_only_source_content(
                    self.byte_size,
                    &canonical,
                ))
            }
        }
    }

    fn framed_frame(&self) -> Result<Vec<u8>, SkillPackageError> {
        use crate::model::AgentSkillInventoryError as InventoryError;
        crate::model::encode_length_delimited_frame(&self.path, &self.source_content()).map_err(
            |error| match error {
                InventoryError::InvalidRelativePath => SkillPackageError::InvalidRelativePath,
                InventoryError::ByteSizeOverflow => SkillPackageError::ByteSizeOverflow,
                InventoryError::FileTooLarge => SkillPackageError::FileTooLarge {
                    path: self.path.clone(),
                    byte_size: self.byte_size,
                    limit: MAX_SKILL_FILE_BYTES,
                },
                other => SkillPackageError::Validation(ReviewValidationError::InvalidSkillPackage(
                    other.to_string(),
                )),
            },
        )
    }
}

/// How a package entry is represented at the provider boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SkillFilePayload {
    Utf8 {
        content: String,
    },
    /// A binary or non-UTF-8 file whose raw bytes were not explicitly selected.
    Binary {
        sha256: String,
    },
    /// Raw binary bytes are allowed only after an explicit user selection.
    RawBinary {
        bytes: Vec<u8>,
        sha256: String,
    },
}

/// A normally in-scope file that was not sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillPackageOmission {
    pub path: String,
    pub reason: String,
    pub symlink: bool,
}

impl SkillPackageOmission {
    pub fn symlink(
        path: impl AsRef<str>,
        reason: impl Into<String>,
    ) -> Result<Self, SkillPackageError> {
        Self::new(path, reason, true)
    }

    pub fn new(
        path: impl AsRef<str>,
        reason: impl Into<String>,
        symlink: bool,
    ) -> Result<Self, SkillPackageError> {
        Ok(Self {
            path: normalize_relative_path(path.as_ref()).map_err(SkillPackageError::Validation)?,
            reason: non_empty(reason.into(), "omission reason")
                .map_err(SkillPackageError::Validation)?,
            symlink,
        })
    }

    fn validate(&self) -> Result<(), SkillPackageError> {
        let normalized =
            normalize_relative_path(&self.path).map_err(SkillPackageError::Validation)?;
        if normalized != self.path {
            return Err(SkillPackageError::Validation(
                ReviewValidationError::AnchorPathNotNormalized,
            ));
        }
        if self.reason.trim().is_empty() {
            return Err(SkillPackageError::Validation(
                ReviewValidationError::EmptyText("omission reason"),
            ));
        }
        Ok(())
    }
}

/// A deterministic, bounded Agent Skill package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkillPackage {
    pub files: Vec<SkillPackageFile>,
    #[serde(default)]
    pub omissions: Vec<SkillPackageOmission>,
}

impl<'de> Deserialize<'de> for SkillPackage {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct SkillPackageWire {
            files: Vec<SkillPackageFile>,
            #[serde(default)]
            omissions: Vec<SkillPackageOmission>,
        }

        let wire = SkillPackageWire::deserialize(deserializer)?;
        let package = Self {
            files: wire.files,
            omissions: wire.omissions,
        };
        package.validate().map_err(serde::de::Error::custom)?;
        Ok(package)
    }
}

impl SkillPackage {
    pub fn new(
        mut files: Vec<SkillPackageFile>,
        mut omissions: Vec<SkillPackageOmission>,
    ) -> Result<Self, SkillPackageError> {
        validate_skill_package_entries(&files, &omissions)?;
        files.sort_by(|left, right| left.path.as_bytes().cmp(right.path.as_bytes()));
        omissions.sort_by(|left, right| left.path.as_bytes().cmp(right.path.as_bytes()));
        Ok(Self { files, omissions })
    }

    pub fn validate(&self) -> Result<(), SkillPackageError> {
        validate_skill_package_entries(&self.files, &self.omissions)?;
        validate_skill_package_order(&self.files, &self.omissions)
    }

    pub fn total_byte_size(&self) -> u64 {
        self.files.iter().map(|file| file.byte_size).sum()
    }

    pub fn is_partial(&self) -> bool {
        !self.omissions.is_empty()
    }

    /// Every path is normalized and sorted in UTF-8 byte order.
    pub fn files(&self) -> &[SkillPackageFile] {
        &self.files
    }

    pub fn omissions(&self) -> &[SkillPackageOmission] {
        &self.omissions
    }

    /// Build the exact source frames a provider adapter may serialize.
    pub fn source_frames(&self) -> Vec<SkillSourceFrame> {
        self.files.iter().map(SkillSourceFrame::from_file).collect()
    }

    /// Encode each frame as path length, path bytes, content length, content
    /// bytes. Lengths are big-endian u64 values to make the framing
    /// unambiguous and independent of host architecture.
    pub fn framed_bytes(&self) -> Result<Vec<u8>, SkillPackageError> {
        let mut encoded = Vec::new();
        for file in &self.files {
            encoded.extend(file.framed_frame()?);
        }
        Ok(encoded)
    }
}

/// One deterministic source frame, kept separate from its byte encoding so
/// callers can disclose metadata without ever exposing omitted raw bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillSourceFrame {
    path: String,
    content: Vec<u8>,
    metadata_only: bool,
}

impl SkillSourceFrame {
    fn from_file(file: &SkillPackageFile) -> Self {
        Self {
            path: file.path.clone(),
            content: file.source_content().into_owned(),
            metadata_only: file.is_binary_metadata_only(),
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn path_bytes(&self) -> &[u8] {
        self.path.as_bytes()
    }

    pub fn content_bytes(&self) -> &[u8] {
        &self.content
    }

    pub fn metadata_only(&self) -> bool {
        self.metadata_only
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillPackageError {
    Validation(ReviewValidationError),
    InvalidRelativePath,
    EmptyInclusionReason,
    EmptyOmissionReason,
    DuplicatePath,
    ByteSizeOverflow,
    NonCanonicalOrder,
    FileTooLarge {
        path: String,
        byte_size: u64,
        limit: u64,
    },
    PackageTooLarge {
        byte_size: u64,
        limit: u64,
    },
    PayloadSizeMismatch {
        path: String,
        declared: u64,
        actual: u64,
    },
    InvalidSha256,
}

impl fmt::Display for SkillPackageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validation(error) => error.fmt(formatter),
            Self::InvalidRelativePath => {
                formatter.write_str("Agent Skill path must be relative and normalized")
            }
            Self::EmptyInclusionReason => {
                formatter.write_str("Agent Skill file inclusion reason is empty")
            }
            Self::EmptyOmissionReason => {
                formatter.write_str("Agent Skill omission reason is empty")
            }
            Self::DuplicatePath => formatter.write_str("Agent Skill package paths must be unique"),
            Self::ByteSizeOverflow => {
                formatter.write_str("Agent Skill package byte size overflowed")
            }
            Self::NonCanonicalOrder => {
                formatter.write_str("Agent Skill package paths must be sorted in UTF-8 byte order")
            }
            Self::FileTooLarge {
                path,
                byte_size,
                limit,
            } => {
                write!(
                    formatter,
                    "Agent Skill file {path} is {byte_size} bytes; limit is {limit}"
                )
            }
            Self::PackageTooLarge { byte_size, limit } => {
                write!(
                    formatter,
                    "Agent Skill package is {byte_size} bytes; limit is {limit}"
                )
            }
            Self::PayloadSizeMismatch {
                path,
                declared,
                actual,
            } => {
                write!(
                    formatter,
                    "payload for {path} declares {declared} bytes but contains {actual}"
                )
            }
            Self::InvalidSha256 => {
                formatter.write_str("binary metadata requires a 64-character SHA-256 hex digest")
            }
        }
    }
}

impl std::error::Error for SkillPackageError {}

fn valid_sha256(value: &str) -> bool {
    crate::hex::decode::<32>(value).is_some()
}

fn sha256_matches(bytes: &[u8], expected: &str) -> bool {
    let Some(expected) = crate::hex::decode::<32>(expected) else {
        return false;
    };
    Sha256::digest(bytes).as_slice() == expected.as_slice()
}

fn validate_skill_package_entries(
    files: &[SkillPackageFile],
    omissions: &[SkillPackageOmission],
) -> Result<(), SkillPackageError> {
    for file in files {
        file.validate()?;
    }
    for omission in omissions {
        omission.validate()?;
    }
    if has_duplicate_paths(files, omissions) {
        return Err(SkillPackageError::DuplicatePath);
    }
    let total_byte_size = files.iter().try_fold(0_u64, |total, file| {
        total
            .checked_add(file.byte_size)
            .ok_or(SkillPackageError::ByteSizeOverflow)
    })?;
    if total_byte_size > MAX_SKILL_PACKAGE_BYTES {
        return Err(SkillPackageError::PackageTooLarge {
            byte_size: total_byte_size,
            limit: MAX_SKILL_PACKAGE_BYTES,
        });
    }
    Ok(())
}

fn validate_skill_package_order(
    files: &[SkillPackageFile],
    omissions: &[SkillPackageOmission],
) -> Result<(), SkillPackageError> {
    let files_are_sorted = files
        .windows(2)
        .all(|pair| pair[0].path.as_bytes() <= pair[1].path.as_bytes());
    let omissions_are_sorted = omissions
        .windows(2)
        .all(|pair| pair[0].path.as_bytes() <= pair[1].path.as_bytes());
    if files_are_sorted && omissions_are_sorted {
        Ok(())
    } else {
        Err(SkillPackageError::NonCanonicalOrder)
    }
}

fn has_duplicate_paths(files: &[SkillPackageFile], omissions: &[SkillPackageOmission]) -> bool {
    let mut paths = Vec::with_capacity(files.len() + omissions.len());
    paths.extend(files.iter().map(|file| file.path.as_str()));
    paths.extend(omissions.iter().map(|omission| omission.path.as_str()));
    paths.sort_unstable();
    paths.windows(2).any(|pair| pair[0] == pair[1])
}

pub(super) fn validate_skill_package(package: &SkillPackage) -> Result<(), ReviewValidationError> {
    package
        .validate()
        .map_err(|error| ReviewValidationError::InvalidSkillPackage(error.to_string()))
}
