//! Headless markturbo workflows and document engine.
//!
//! This crate has no GPUI dependency. Document editing and outbound-request
//! policy can run in headless tools or behind the desktop presentation layer.

pub mod agent_artifacts;
pub mod agent_edit;
mod atomic_file;
pub mod companion_font;
pub mod credentials;
pub mod diagnostic;
pub mod document;
pub mod editing;
mod fs_primitives;
pub mod hex;
pub mod model;
mod process_lock;
pub mod recovery;
pub mod rendering;
pub mod review;
pub mod runtime_paths;
pub mod settings;
#[cfg(test)]
mod test_faults;
#[cfg(any(test, feature = "test-support"))]
pub mod test_probe;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod text_diff;
pub mod translate;
pub mod usage;
pub mod workspace;

pub use agent_artifacts::harness::{GlobalRoot, Harness};
pub use agent_artifacts::instruction::Instruction;
pub use agent_artifacts::skill::{Discovery, Origin, Skill, SkillMeta};
pub use diagnostic::{Diagnostic, Severity};
pub use document::block::{Block, BlockKind, DiagramKind};
pub use document::doc::Document;
pub use document::doctype::{DocType, MARKDOWN_EXTENSIONS};
pub use document::outline::{Heading, Outline};
pub use review::{
    ArtifactLens, ByteRange, ClarificationPriority, ClarificationQuestion, Finding, FindingKind,
    MAX_CLARIFICATION_QUESTIONS, MAX_SKILL_FILE_BYTES, MAX_SKILL_PACKAGE_BYTES,
    REVIEW_SCHEMA_VERSION, ReviewDiagnostic, ReviewDiagnosticCode, ReviewModelOutput,
    ReviewRequest, ReviewResult, ReviewScope, ReviewScopeKind, ReviewSections, ReviewSource,
    ReviewStatus, SkillFilePayload, SkillPackage, SkillPackageError, SkillPackageFile,
    SkillPackageOmission, SkillSourceFrame, SourceAnchor, SourceLocation, SourceSnapshot,
    StructuredText,
};
