use std::path::Path;

use crate::document::io::{self as document_io, SkillOrigin, SkillOriginRoot};
use crate::review::{ArtifactLens, SourceSnapshot};

use super::{
    FrozenSkillPackage, ReviewRequestBuildError, ReviewRequestBuildRequest,
    ReviewRequestBuildResult, ReviewTarget, build_review_request,
};

mod anchors_and_requests;
mod inventory_and_limits;
mod security_and_aliasing;

pub(super) fn build_skill_request(
    root: &Path,
    source_text: &str,
    entrypoint_is_dirty: bool,
) -> Result<ReviewRequestBuildResult, ReviewRequestBuildError> {
    let skill_path = root.join("SKILL.md");
    let loaded = document_io::load(&skill_path).unwrap();
    build_skill_request_with_origin(
        &skill_path,
        source_text,
        entrypoint_is_dirty,
        loaded.skill_origin(),
    )
}

pub(super) fn build_skill_request_with_origin(
    skill_path: &Path,
    source_text: &str,
    entrypoint_is_dirty: bool,
    origin: Option<&SkillOrigin>,
) -> Result<ReviewRequestBuildResult, ReviewRequestBuildError> {
    build_review_request(
        ReviewRequestBuildRequest::new(
            ReviewTarget::Document,
            ArtifactLens::AgentSkill,
            Some(skill_path),
            source_text,
            None,
            SourceSnapshot::default(),
            entrypoint_is_dirty,
        )
        .with_skill_origin(origin),
    )
}

pub(super) fn frozen_skill_package(
    root: &Path,
    source_text: &str,
    entrypoint_is_dirty: bool,
) -> Result<FrozenSkillPackage, ReviewRequestBuildError> {
    let (_, package) = build_skill_request(root, source_text, entrypoint_is_dirty)?.into_parts();
    Ok(package.expect("Agent Skill request owns its frozen package"))
}

pub(super) fn opened_test_skill_root(root: &Path) -> SkillOriginRoot {
    let loaded = document_io::load(&root.join("SKILL.md")).unwrap();
    loaded.skill_origin().unwrap().open_root().unwrap()
}
