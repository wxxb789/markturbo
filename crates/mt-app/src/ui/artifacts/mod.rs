//! Instruction and skill artifacts: the order the sidebar lists them in and
//! the copy it shares with the command palette. `app/artifacts` draws them.

mod copy;

use std::path::PathBuf;

use mt_core::{
    Origin,
    agent_artifacts::inventory::{Artifact, ArtifactKind},
};

pub(crate) use copy::{S, open_label, origin_label, s, skill_toggle_label};

pub(crate) enum Line<'a> {
    Header(Origin),
    Entry(&'a Artifact),
    /// A skill's supporting file, shown while its skill is expanded.
    File(&'a Artifact, PathBuf),
}

/// Every line by origin, each skill's files after its entry.
pub(crate) fn lines(entries: &[Artifact]) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    for origin in [Origin::Workspace, Origin::Global] {
        let top: Vec<&Artifact> = entries
            .iter()
            .filter(|entry| entry.origin == origin && entry.kind != ArtifactKind::SkillFile)
            .collect();
        if top.is_empty() {
            continue;
        }
        lines.push(Line::Header(origin));
        for artifact in top {
            lines.push(Line::Entry(artifact));
            if artifact.kind == ArtifactKind::SkillEntry
                && let Some(dir) = artifact.skill_dir.as_deref()
            {
                lines.extend(
                    entries
                        .iter()
                        .filter(|entry| {
                            entry.kind == ArtifactKind::SkillFile
                                && entry.skill_dir.as_deref() == Some(dir)
                        })
                        .map(|file| Line::File(file, dir.to_path_buf())),
                );
            }
        }
    }
    lines
}

pub(crate) fn artifact_caption(artifact: &Artifact, origin: &str) -> String {
    match artifact.kind {
        ArtifactKind::SkillEntry => {
            format!("SKILL.md \u{b7} {origin} \u{b7} {}", artifact.harness)
        }
        ArtifactKind::SkillFile => {
            let skill = artifact.skill_name.as_deref().unwrap_or_default();
            format!("{skill} \u{b7} {origin} \u{b7} {}", artifact.harness)
        }
        ArtifactKind::Instruction => format!("{origin} \u{b7} {}", artifact.harness),
    }
}
