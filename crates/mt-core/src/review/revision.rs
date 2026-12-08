//! Locally validated, user-approved revisions.
//!
//! Provider edits are only input data.  This module validates their expected
//! source bytes, assigns local change identities, computes immutable hunks,
//! and composes a preview from explicitly approved changes.

use std::{collections::HashMap, fmt};

use super::{ByteRange, SourceSnapshot};

/// A local identity for one inseparable provider change.
///
/// Provider-supplied identifiers are deliberately not retained as the UI
/// identity.  IDs are allocated in validated input order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChangeId(pub u32);

/// Bounds applied while validating one revision proposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevisionLimits {
    pub max_source_bytes: usize,
    pub max_output_bytes: usize,
    pub max_replacement_bytes: usize,
    pub max_rationale_bytes: usize,
    pub max_changes: usize,
    pub max_hunks: usize,
}

impl Default for RevisionLimits {
    fn default() -> Self {
        Self {
            max_source_bytes: 4 * 1024 * 1024,
            max_output_bytes: 4 * 1024 * 1024,
            max_replacement_bytes: 4 * 1024 * 1024,
            max_rationale_bytes: 16 * 1024,
            max_changes: 128,
            max_hunks: 512,
        }
    }
}

/// One provider-supplied edit.  Its range is untrusted until a proposal is
/// validated against the exact reviewed source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionEdit {
    range: ByteRange,
    expected_source: String,
    replacement: String,
}

impl RevisionEdit {
    pub fn new(
        range: ByteRange,
        expected_source: impl Into<String>,
        replacement: impl Into<String>,
    ) -> Self {
        Self {
            range,
            expected_source: expected_source.into(),
            replacement: replacement.into(),
        }
    }

    pub const fn range(&self) -> ByteRange {
        self.range
    }

    pub fn expected_source(&self) -> &str {
        &self.expected_source
    }

    pub fn replacement(&self) -> &str {
        &self.replacement
    }
}

/// A rationale-bearing group of edits that must be accepted or rejected as a
/// unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionChange {
    rationale: String,
    edits: Vec<RevisionEdit>,
}

impl RevisionChange {
    pub fn new(rationale: impl Into<String>, edits: Vec<RevisionEdit>) -> Self {
        Self {
            rationale: rationale.into(),
            edits,
        }
    }

    pub fn rationale(&self) -> &str {
        &self.rationale
    }

    pub fn edits(&self) -> &[RevisionEdit] {
        &self.edits
    }
}

/// A locally computed hunk.  Its source range and change ID are owned by this
/// module rather than copied from provider metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionHunk {
    change_id: ChangeId,
    source: ByteRange,
    expected_source: String,
    replacement: String,
    rationale: String,
}

impl RevisionHunk {
    pub fn change_id(&self) -> ChangeId {
        self.change_id
    }

    pub const fn source(&self) -> ByteRange {
        self.source
    }

    pub fn expected_source(&self) -> &str {
        &self.expected_source
    }

    pub fn replacement(&self) -> &str {
        &self.replacement
    }

    pub fn rationale(&self) -> &str {
        &self.rationale
    }
}

/// A fully validated revision proposal bound to one reviewed source snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionProposal {
    snapshot: SourceSnapshot,
    source: String,
    hunks: Vec<RevisionHunk>,
    change_ids: Vec<ChangeId>,
    limits: RevisionLimits,
}

impl RevisionProposal {
    /// Validate provider edits and compute local, source-ordered hunks.
    pub fn validate(
        source: &str,
        snapshot: SourceSnapshot,
        changes: Vec<RevisionChange>,
        limits: RevisionLimits,
    ) -> Result<Self, RevisionError> {
        if source.len() > limits.max_source_bytes {
            return Err(RevisionError::SourceTooLarge {
                byte_size: source.len(),
                limit: limits.max_source_bytes,
            });
        }
        if changes.len() > limits.max_changes {
            return Err(RevisionError::TooManyChanges {
                count: changes.len(),
                limit: limits.max_changes,
            });
        }

        let source_len = source.len() as u64;
        let mut change_ids = Vec::with_capacity(changes.len());
        let mut candidates = Vec::new();
        let mut change_totals = Vec::with_capacity(changes.len());
        let mut hunk_count = 0_usize;

        for (index, change) in changes.into_iter().enumerate() {
            let value = u32::try_from(index).map_err(|_| RevisionError::ChangeIdOverflow)?;
            let change_id = ChangeId(value);
            change_ids.push(change_id);

            let RevisionChange { rationale, edits } = change;

            if rationale.trim().is_empty() {
                return Err(RevisionError::EmptyRationale { change_id });
            }
            if rationale.len() > limits.max_rationale_bytes {
                return Err(RevisionError::RationaleTooLarge {
                    byte_size: rationale.len(),
                    limit: limits.max_rationale_bytes,
                    change_id,
                });
            }
            if edits.is_empty() {
                return Err(RevisionError::EmptyChange { change_id });
            }
            change_totals.push((0_usize, 0_usize));

            hunk_count =
                hunk_count
                    .checked_add(edits.len())
                    .ok_or(RevisionError::TooManyHunks {
                        count: usize::MAX,
                        limit: limits.max_hunks,
                    })?;
            if hunk_count > limits.max_hunks {
                return Err(RevisionError::TooManyHunks {
                    count: hunk_count,
                    limit: limits.max_hunks,
                });
            }

            for edit in edits {
                let range = edit.range;
                if range.start > range.end {
                    return Err(RevisionError::InvalidRange {
                        start: range.start,
                        end: range.end,
                    });
                }
                if range.end > source_len {
                    return Err(RevisionError::RangeOutsideSource {
                        start: range.start,
                        end: range.end,
                        source_len,
                    });
                }

                let start = usize::try_from(range.start).map_err(|_| {
                    RevisionError::RangeOutsideSource {
                        start: range.start,
                        end: range.end,
                        source_len,
                    }
                })?;
                let end =
                    usize::try_from(range.end).map_err(|_| RevisionError::RangeOutsideSource {
                        start: range.start,
                        end: range.end,
                        source_len,
                    })?;
                if !source.is_char_boundary(start) || !source.is_char_boundary(end) {
                    return Err(RevisionError::RangeNotUtf8Boundary {
                        start: range.start,
                        end: range.end,
                    });
                }

                let actual = &source[start..end];
                if actual != edit.expected_source {
                    return Err(RevisionError::ExpectedSourceMismatch {
                        start: range.start,
                        end: range.end,
                    });
                }
                if actual == edit.replacement {
                    return Err(RevisionError::NoOpEdit {
                        change_id,
                        start: range.start,
                        end: range.end,
                    });
                }
                if edit.replacement.len() > limits.max_replacement_bytes {
                    return Err(RevisionError::ReplacementTooLarge {
                        byte_size: edit.replacement.len(),
                        limit: limits.max_replacement_bytes,
                        change_id,
                    });
                }

                let totals = &mut change_totals[index];
                totals.0 = totals
                    .0
                    .checked_add(range.len() as usize)
                    .ok_or(RevisionError::OutputSizeOverflow)?;
                totals.1 = totals
                    .1
                    .checked_add(edit.replacement.len())
                    .ok_or(RevisionError::OutputSizeOverflow)?;

                candidates.push(RevisionHunk {
                    change_id,
                    source: range,
                    expected_source: edit.expected_source,
                    replacement: edit.replacement,
                    rationale: rationale.clone(),
                });
            }
        }

        candidates.sort_by(|left, right| {
            left.source
                .start
                .cmp(&right.source.start)
                .then_with(|| left.source.end.cmp(&right.source.end))
                .then_with(|| left.change_id.cmp(&right.change_id))
        });

        for pair in candidates.windows(2) {
            let previous = &pair[0];
            let current = &pair[1];
            if current.source.start < previous.source.end
                || current.source.start == previous.source.start
            {
                return Err(RevisionError::OverlappingEdits {
                    previous_start: previous.source.start,
                    previous_end: previous.source.end,
                    start: current.source.start,
                    end: current.source.end,
                });
            }
        }

        let output_size = checked_output_size(source.len(), &candidates)?;
        let maximum_subset_size = checked_maximum_subset_size(source.len(), &change_totals)?;
        if output_size > limits.max_output_bytes {
            return Err(RevisionError::OutputTooLarge {
                byte_size: output_size,
                limit: limits.max_output_bytes,
            });
        }
        if maximum_subset_size > limits.max_output_bytes {
            return Err(RevisionError::SubsetOutputTooLarge {
                byte_size: maximum_subset_size,
                limit: limits.max_output_bytes,
            });
        }

        Ok(Self {
            snapshot,
            source: source.to_owned(),
            hunks: candidates,
            change_ids,
            limits,
        })
    }

    pub fn snapshot(&self) -> SourceSnapshot {
        self.snapshot
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn hunks(&self) -> &[RevisionHunk] {
        &self.hunks
    }

    pub fn compose(&self, decisions: &[(ChangeId, bool)]) -> Result<String, RevisionError> {
        let decisions = self.decision_map(decisions)?;
        let mut output = String::with_capacity(self.source.len());
        let mut cursor = 0_usize;

        for hunk in &self.hunks {
            let start = hunk.source.start as usize;
            let end = hunk.source.end as usize;
            output.push_str(&self.source[cursor..start]);
            if decisions.get(&hunk.change_id).copied().unwrap_or(false) {
                output.push_str(&hunk.replacement);
            } else {
                output.push_str(&self.source[start..end]);
            }
            cursor = end;
        }
        output.push_str(&self.source[cursor..]);

        if output.len() > self.limits.max_output_bytes {
            return Err(RevisionError::OutputTooLarge {
                byte_size: output.len(),
                limit: self.limits.max_output_bytes,
            });
        }
        Ok(output)
    }

    pub fn compose_against(
        &self,
        current_text: &str,
        current_snapshot: SourceSnapshot,
        decisions: &[(ChangeId, bool)],
    ) -> Result<String, RevisionError> {
        if !self.snapshot.matches(current_snapshot) {
            return Err(RevisionError::StaleSnapshot {
                expected: self.snapshot,
                actual: current_snapshot,
            });
        }
        if current_text != self.source {
            return Err(RevisionError::SourceMismatch);
        }
        self.compose(decisions)
    }

    pub fn accept_all(&self) -> String {
        let decisions: Vec<_> = self
            .change_ids
            .iter()
            .copied()
            .map(|change_id| (change_id, true))
            .collect();
        self.compose(&decisions)
            .expect("validated proposal must accept all local changes")
    }

    pub fn reject_all(&self) -> String {
        self.source.clone()
    }

    fn decision_map(
        &self,
        decisions: &[(ChangeId, bool)],
    ) -> Result<HashMap<ChangeId, bool>, RevisionError> {
        if decisions.len() > self.change_ids.len() || decisions.len() > self.limits.max_changes {
            return Err(RevisionError::TooManyDecisions {
                count: decisions.len(),
                limit: self.change_ids.len().min(self.limits.max_changes),
            });
        }
        let mut result = HashMap::with_capacity(decisions.len());
        for &(change_id, accepted) in decisions {
            if !self.change_ids.contains(&change_id) {
                return Err(RevisionError::UnknownChangeId(change_id));
            }
            if result.insert(change_id, accepted).is_some() {
                return Err(RevisionError::DuplicateDecision(change_id));
            }
        }
        Ok(result)
    }
}

fn checked_output_size(source_len: usize, hunks: &[RevisionHunk]) -> Result<usize, RevisionError> {
    let mut output_size = source_len;
    for hunk in hunks {
        output_size = output_size
            .checked_sub(hunk.source.len() as usize)
            .and_then(|value| value.checked_add(hunk.replacement.len()))
            .ok_or(RevisionError::OutputSizeOverflow)?;
    }
    Ok(output_size)
}

fn checked_maximum_subset_size(
    source_len: usize,
    change_totals: &[(usize, usize)],
) -> Result<usize, RevisionError> {
    let mut maximum = source_len;
    for &(removed, replacement) in change_totals {
        if replacement > removed {
            maximum = maximum
                .checked_add(replacement - removed)
                .ok_or(RevisionError::OutputSizeOverflow)?;
        }
    }
    Ok(maximum)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevisionError {
    SourceTooLarge {
        byte_size: usize,
        limit: usize,
    },
    TooManyChanges {
        count: usize,
        limit: usize,
    },
    TooManyHunks {
        count: usize,
        limit: usize,
    },
    EmptyRationale {
        change_id: ChangeId,
    },
    RationaleTooLarge {
        byte_size: usize,
        limit: usize,
        change_id: ChangeId,
    },
    EmptyChange {
        change_id: ChangeId,
    },
    NoOpEdit {
        change_id: ChangeId,
        start: u64,
        end: u64,
    },
    ChangeIdOverflow,
    InvalidRange {
        start: u64,
        end: u64,
    },
    RangeOutsideSource {
        start: u64,
        end: u64,
        source_len: u64,
    },
    RangeNotUtf8Boundary {
        start: u64,
        end: u64,
    },
    ExpectedSourceMismatch {
        start: u64,
        end: u64,
    },
    ReplacementTooLarge {
        byte_size: usize,
        limit: usize,
        change_id: ChangeId,
    },
    OverlappingEdits {
        previous_start: u64,
        previous_end: u64,
        start: u64,
        end: u64,
    },
    OutputSizeOverflow,
    OutputTooLarge {
        byte_size: usize,
        limit: usize,
    },
    SubsetOutputTooLarge {
        byte_size: usize,
        limit: usize,
    },
    TooManyDecisions {
        count: usize,
        limit: usize,
    },
    UnknownChangeId(ChangeId),
    DuplicateDecision(ChangeId),
    StaleSnapshot {
        expected: SourceSnapshot,
        actual: SourceSnapshot,
    },
    SourceMismatch,
}

impl fmt::Display for RevisionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SourceTooLarge { byte_size, limit } => {
                write!(formatter, "source is {byte_size} bytes; maximum is {limit}")
            }
            Self::TooManyChanges { count, limit } => {
                write!(
                    formatter,
                    "proposal has {count} changes; maximum is {limit}"
                )
            }
            Self::TooManyHunks { count, limit } => {
                write!(formatter, "proposal has {count} hunks; maximum is {limit}")
            }
            Self::EmptyRationale { change_id } => {
                write!(formatter, "change {change_id:?} has an empty rationale")
            }
            Self::RationaleTooLarge {
                byte_size,
                limit,
                change_id,
            } => write!(
                formatter,
                "rationale for {change_id:?} is {byte_size} bytes; maximum is {limit}"
            ),
            Self::EmptyChange { change_id } => {
                write!(formatter, "change {change_id:?} has no edits")
            }
            Self::NoOpEdit {
                change_id,
                start,
                end,
            } => write!(
                formatter,
                "change {change_id:?} contains a no-op edit at {start}..{end}"
            ),
            Self::ChangeIdOverflow => formatter.write_str("change ID space is exhausted"),
            Self::InvalidRange { start, end } => {
                write!(formatter, "invalid source range {start}..{end}")
            }
            Self::RangeOutsideSource {
                start,
                end,
                source_len,
            } => write!(
                formatter,
                "source range {start}..{end} exceeds source length {source_len}"
            ),
            Self::RangeNotUtf8Boundary { start, end } => {
                write!(
                    formatter,
                    "source range {start}..{end} is not on UTF-8 boundaries"
                )
            }
            Self::ExpectedSourceMismatch { start, end } => write!(
                formatter,
                "expected source does not match reviewed bytes at {start}..{end}"
            ),
            Self::ReplacementTooLarge {
                byte_size,
                limit,
                change_id,
            } => write!(
                formatter,
                "replacement for {change_id:?} is {byte_size} bytes; maximum is {limit}"
            ),
            Self::OverlappingEdits {
                previous_start,
                previous_end,
                start,
                end,
            } => write!(
                formatter,
                "source edits {previous_start}..{previous_end} and {start}..{end} overlap"
            ),
            Self::OutputSizeOverflow => formatter.write_str("composed output size overflowed"),
            Self::OutputTooLarge { byte_size, limit } => write!(
                formatter,
                "composed output is {byte_size} bytes; maximum is {limit}"
            ),
            Self::SubsetOutputTooLarge { byte_size, limit } => write!(
                formatter,
                "a change subset could produce {byte_size} bytes; maximum is {limit}"
            ),
            Self::TooManyDecisions { count, limit } => write!(
                formatter,
                "decision list has {count} entries; maximum is {limit}"
            ),
            Self::UnknownChangeId(change_id) => {
                write!(formatter, "unknown local change ID {change_id:?}")
            }
            Self::DuplicateDecision(change_id) => {
                write!(formatter, "change {change_id:?} has duplicate decisions")
            }
            Self::StaleSnapshot { expected, actual } => write!(
                formatter,
                "proposal snapshot {expected:?} does not match current snapshot {actual:?}"
            ),
            Self::SourceMismatch => {
                formatter.write_str("current source differs from reviewed source")
            }
        }
    }
}

impl std::error::Error for RevisionError {}

#[cfg(test)]
mod tests;
