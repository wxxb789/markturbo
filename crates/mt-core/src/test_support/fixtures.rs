//! Context and Agent Skill fixtures shared by the model tests.

use std::env;
use std::path::PathBuf;

use crate::agent_artifacts::context::{
    CODEX_PROFILE_ID, ContextContent, ContextInput, ContextProfile, InclusionRule, ProjectTrust,
    ResolutionStatus, ResolvedContext, SelectedContext, SourceOccurrence,
};
use crate::agent_artifacts::skill::Origin;
use crate::review::{
    ReviewRequest, SkillPackage, SkillPackageFile, SkillPackageOmission, SourceSnapshot,
};

fn base() -> PathBuf {
    env::current_dir().expect("the test process has a working directory")
}

/// A two-source `AGENTS.md` context: a global `selected-context-sentinel`
/// source and a workspace `unselected-context-sentinel` source.
///
/// `indices` chooses the selected sources, exactly as
/// [`ResolvedContext::select_sources`] does.
pub fn two_source_context(indices: &[usize]) -> SelectedContext {
    let workspace = base().join("context-provider-workspace");
    let codex_home = base().join("context-provider-home");
    let context = ResolvedContext {
        input: ContextInput {
            workspace: workspace.clone(),
            target: workspace.join("plan.md"),
            cwd: workspace.clone(),
            profile_id: CODEX_PROFILE_ID.to_owned(),
            codex_home: codex_home.clone(),
            codex_home_override: false,
            fallback_filenames: Vec::new(),
            project_doc_max_bytes: 32_768,
            project_root_markers: vec![".git".to_owned()],
            project_trust: ProjectTrust::Trusted,
        },
        profile: Some(ContextProfile::codex()),
        project_root: Some(workspace.clone()),
        status: ResolutionStatus::Resolved,
        assumptions: Vec::new(),
        discovery_digest: Some([1; 32]),
        sources: vec![
            SourceOccurrence {
                path: codex_home.join("AGENTS.md"),
                physical_path: None,
                origin: Origin::Global,
                scope: codex_home,
                rule: InclusionRule::GlobalAgents,
                raw_bytes: "selected-context-sentinel".len(),
                included_bytes: "selected-context-sentinel".len(),
                project_bytes_before: 0,
                content_index: Some(0),
            },
            SourceOccurrence {
                path: workspace.join("AGENTS.md"),
                physical_path: None,
                origin: Origin::Workspace,
                scope: workspace,
                rule: InclusionRule::ProjectAgents,
                raw_bytes: "unselected-context-sentinel".len(),
                included_bytes: "unselected-context-sentinel".len(),
                project_bytes_before: 0,
                content_index: Some(1),
            },
        ],
        contents: vec![
            ContextContent {
                text: "selected-context-sentinel".to_owned(),
            },
            ContextContent {
                text: "unselected-context-sentinel".to_owned(),
            },
        ],
        diagnostics: Vec::new(),
        available_skills: Vec::new(),
    };
    context
        .select_sources(indices)
        .expect("the fixture indices select existing sources")
}

/// The canonical Agent Skill package: `SKILL.md`, one supporting file, one
/// explicit raw binary, one metadata-only binary and one symlink omission.
pub fn skill_package(supporting_text: &str) -> SkillPackage {
    let raw = vec![0xff, 0x00, 0x80];
    SkillPackage::new(
        vec![
            SkillPackageFile::text("SKILL.md", "entrypoint old", "entrypoint").unwrap(),
            SkillPackageFile::text(
                "references/support.md",
                supporting_text,
                "supporting context",
            )
            .unwrap(),
            SkillPackageFile::binary_raw(
                "assets/raw.bin",
                raw.clone(),
                crate::hex::sha256(&raw),
                "explicit raw selection",
            )
            .unwrap(),
            SkillPackageFile::binary_metadata(
                "assets/default.bin",
                7,
                "11".repeat(32),
                "binary metadata only",
            )
            .unwrap(),
        ],
        vec![
            SkillPackageOmission::symlink("links/outside.md", "outside authenticated root")
                .unwrap(),
        ],
    )
    .unwrap()
}

/// [`skill_package`] frozen into a `ReviewRequest` with `snapshot`, bound to
/// `context` when one is supplied.
pub fn skill_request(
    supporting_text: &str,
    snapshot: SourceSnapshot,
    context: Option<SelectedContext>,
) -> ReviewRequest {
    let request = ReviewRequest::agent_skill(skill_package(supporting_text), snapshot).unwrap();
    match context {
        Some(context) => request.with_effective_agent_context(context).unwrap(),
        None => request,
    }
}
