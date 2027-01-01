use mt_core::{agent_artifacts::inventory::ArtifactKind, settings::Language};
use nsh_core::prelude::*;

use super::view_model;
use crate::{
    state::AppState,
    ui::artifacts::{
        Line, S, artifact_caption, lines, open_label, origin_label, s, skill_toggle_label,
    },
};

pub(super) fn register(registry: &mut Registry) {
    registry.module::<Artifacts>();
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ArtifactLine {
    pub key: String,
    /// `header`, `instruction`, `skill` or `file`.
    pub kind: String,
    pub label: String,
    pub caption: String,
    pub name: String,
    pub path: String,
    /// The skill directory a `skill` unfolds and its `file`s belong to.
    pub dir: String,
    pub expand: String,
    pub collapse: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ArtifactsModel {
    pub heading: Option<String>,
    pub lines: Vec<ArtifactLine>,
}

#[module]
pub struct Artifacts;

#[module]
impl Artifacts {
    pub fn model(_cx: &mut ModuleCx) -> Memo<ArtifactsModel> {
        let state = crate::host::state();
        view_model(move || model(&state))
    }

    pub fn open(path: String, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        let found = state.artifacts.with(|entries| {
            entries
                .iter()
                .find(|entry| entry.path.to_string_lossy() == path)
                .map(|entry| entry.path.clone())
        });
        if let Some(path) = found {
            if state.palette_is_open() {
                state.close_palette();
            }
            state.open_file(path);
        }
    }
}

fn model(state: &AppState) -> ArtifactsModel {
    let language = state.settings.get().language;
    state.artifacts.with(|entries| {
        let count = entries
            .iter()
            .filter(|entry| entry.kind != ArtifactKind::SkillFile)
            .count();
        ArtifactsModel {
            heading: (!entries.is_empty()).then(|| format!("{} ({count})", s(S::Title, language))),
            lines: lines(entries)
                .into_iter()
                .map(|value| line(value, language))
                .collect(),
        }
    })
}

fn line(line: Line<'_>, language: Language) -> ArtifactLine {
    let empty = String::new;
    let (artifact, kind, dir) = match line {
        Line::Header(origin) => {
            return ArtifactLine {
                key: format!("origin:{origin:?}"),
                kind: "header".to_owned(),
                label: origin_label(origin, language).to_owned(),
                caption: empty(),
                name: empty(),
                path: empty(),
                dir: empty(),
                expand: empty(),
                collapse: empty(),
            };
        }
        Line::Entry(artifact) if artifact.kind == ArtifactKind::Instruction => {
            (artifact, "instruction", None)
        }
        Line::Entry(artifact) => (
            artifact,
            "skill",
            Some(
                artifact
                    .skill_dir
                    .as_ref()
                    .unwrap_or(&artifact.path)
                    .clone(),
            ),
        ),
        Line::File(artifact, dir) => (artifact, "file", Some(dir)),
    };
    let origin = origin_label(artifact.origin, language);
    let path = artifact.path.to_string_lossy().into_owned();
    ArtifactLine {
        key: match kind {
            "file" => format!("file:{}", artifact.path.display()),
            _ => format!(
                "entry:{}:{}",
                artifact.origin.label(),
                artifact.path.display()
            ),
        },
        kind: kind.to_owned(),
        label: artifact.label.clone(),
        caption: artifact_caption(artifact, origin),
        name: open_label(&artifact.label, origin, &artifact.harness, language),
        path,
        dir: dir
            .map(|dir| dir.to_string_lossy().into_owned())
            .unwrap_or_default(),
        expand: skill_toggle_label(false, &artifact.label, language),
        collapse: skill_toggle_label(true, &artifact.label, language),
    }
}
