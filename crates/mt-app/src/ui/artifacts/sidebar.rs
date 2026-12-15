//! The sidebar's instruction and skill section: origin groups, harness
//! attribution, and expandable skill supporting files.

use std::{collections::HashSet, path::PathBuf};

use mt_core::{
    Origin,
    agent_artifacts::inventory::{Artifact, ArtifactKind},
    settings::Language,
};
use nsh_core::{Color, prelude::*};

use crate::{
    state::AppState,
    ui::{
        motion, prims,
        tokens::{
            self, FONT_UI, HAIRLINE, SIDEBAR_CAPTION, SIDEBAR_ROW_H, SPACE_1, SPACE_2, SPACE_3,
            SPACE_5, TYPE_UI, TYPE_UI_LINE,
        },
    },
};

use super::copy::{S, origin_label, s};

#[derive(Clone, PartialEq)]
enum LineKind {
    Header(Origin),
    Instruction(Artifact),
    SkillEntry(Artifact),
    SkillFile(Artifact),
}

#[derive(Clone, PartialEq)]
struct Line {
    key: String,
    kind: LineKind,
}

pub(crate) fn sidebar_section(state: AppState, language: Language) -> impl IntoElement {
    let expanded = signal(HashSet::<PathBuf>::new());
    let rows = computed({
        let state = state.clone();
        move || flattened(&state.artifacts.get(), &expanded.get())
    });
    let visible = computed({
        let state = state.clone();
        move || !state.artifacts.with(Vec::is_empty)
    });
    when(
        move || visible.get(),
        move || {
            let row_state = state.clone();
            let label_state = state.clone();
            view()
                .test_id("sidebar-artifacts")
                .w_full()
                .flex_col()
                .gap(px(SPACE_1))
                .child(
                    text(move || {
                        let count = label_state.artifacts.with(|entries| {
                            entries
                                .iter()
                                .filter(|entry| entry.kind != ArtifactKind::SkillFile)
                                .count()
                        });
                        SharedString::from(format!("{} ({count})", s(S::Title, language)))
                    })
                    .px(px(SPACE_2))
                    .pb(px(SPACE_1))
                    .font_family(FONT_UI)
                    .text_size(px(TYPE_UI))
                    .line_height(px(TYPE_UI_LINE))
                    .text_color(move || tokens::palette().ink_caption),
                )
                .child(
                    list(
                        move || rows.with(Vec::len),
                        move |at: Position| {
                            line_row(row_state.clone(), language, rows, at, expanded)
                        },
                    )
                    .key_at(move |index| {
                        rows.with(|rows| rows.get(index).map(|line| line.key.clone()))
                    })
                    .estimated_item_size(px(SIDEBAR_ROW_H + TYPE_UI_LINE))
                    .row_gap(px(HAIRLINE))
                    .viewport(ListViewport::Parent),
                )
        },
    )
}

fn flattened(entries: &[Artifact], expanded: &HashSet<PathBuf>) -> Vec<Line> {
    let mut lines = Vec::new();
    for origin in [Origin::Workspace, Origin::Global] {
        let top: Vec<&Artifact> = entries
            .iter()
            .filter(|entry| entry.origin == origin && entry.kind != ArtifactKind::SkillFile)
            .collect();
        if top.is_empty() {
            continue;
        }
        lines.push(Line {
            key: format!("origin:{origin:?}"),
            kind: LineKind::Header(origin),
        });
        for artifact in top {
            let kind = match artifact.kind {
                ArtifactKind::Instruction => LineKind::Instruction(artifact.clone()),
                _ => LineKind::SkillEntry(artifact.clone()),
            };
            let skill_dir = artifact.skill_dir.clone();
            lines.push(Line {
                key: format!(
                    "entry:{}:{}",
                    artifact.origin.label(),
                    artifact.path.display()
                ),
                kind,
            });
            if artifact.kind == ArtifactKind::SkillEntry
                && let Some(dir) = skill_dir
                && expanded.contains(&dir)
            {
                for file in entries.iter().filter(|entry| {
                    entry.kind == ArtifactKind::SkillFile
                        && entry.skill_dir.as_deref() == Some(dir.as_path())
                }) {
                    lines.push(Line {
                        key: format!("file:{}", file.path.display()),
                        kind: LineKind::SkillFile(file.clone()),
                    });
                }
            }
        }
    }
    lines
}

fn line_row(
    state: AppState,
    language: Language,
    rows: Memo<Vec<Line>>,
    at: Position,
    expanded: Signal<HashSet<PathBuf>>,
) -> impl IntoElement {
    let line = computed(move || rows.with(|rows| rows.get(at.index()).cloned()));
    dynamic(move || match line.get() {
        Some(Line {
            kind: LineKind::Header(origin),
            ..
        }) => header_row(origin, language).into_element(),
        Some(Line {
            kind: LineKind::Instruction(artifact),
            ..
        }) => entry_row(state.clone(), language, artifact, None).into_element(),
        Some(Line {
            kind: LineKind::SkillEntry(artifact),
            ..
        }) => {
            let name = artifact.label.clone();
            let dir = artifact
                .skill_dir
                .clone()
                .unwrap_or_else(|| artifact.path.clone());
            entry_row_with_toggle(state.clone(), language, artifact, expanded, dir, name)
                .into_element()
        }
        Some(Line {
            kind: LineKind::SkillFile(artifact),
            ..
        }) => entry_row(state.clone(), language, artifact, Some(SPACE_3)).into_element(),
        None => view().into_element(),
    })
}

fn header_row(origin: Origin, language: Language) -> View {
    view()
        .test_id("artifact-origin")
        .w_full()
        .px(px(SPACE_2))
        .pt(px(SPACE_2))
        .child(prims::faint(origin_label(origin, language)))
}

fn entry_row(state: AppState, language: Language, artifact: Artifact, indent: Option<f32>) -> View {
    let left = indent.unwrap_or(SPACE_2);
    let path = artifact.path.clone();
    let origin = origin_label(artifact.origin, language);
    let harness = artifact.harness.clone();
    let caption = caption_for(&artifact, origin);
    let accessible = super::copy::open_label(&artifact.label, origin, &harness, language);
    let label = artifact.label.clone();
    let press_state = state.clone();
    let duration = prims::press_color_duration();
    let main = prims::press_feedback_with_duration(
        view()
            .test_id("artifact-row")
            .role(AccessibilityRole::Button)
            .optional_label(Some(SharedString::from(accessible)))
            .cursor_pointer()
            .flex_1()
            .min_w(px(0.0))
            .pl(px(left))
            .pr(px(SPACE_2))
            .py(px(SPACE_1))
            .flex_col()
            .group()
            .on_press(move |_: &PressEvent| {
                if press_state.palette_is_open() {
                    press_state.close_palette();
                }
                press_state.open_file(path.clone());
            }),
        duration,
    )
    .child(motion::ease_out(
        text(label)
            .font_family(FONT_UI)
            .text_size(px(TYPE_UI))
            .line_height(px(TYPE_UI_LINE))
            .text_color(move || tokens::palette().ink_rest)
            .transition_colors()
            .duration(move || duration.get())
            .group_hover(|s| s.text_color(|| tokens::palette().ink))
            .group_focus_visible(|s| s.text_color(|| tokens::palette().ink))
            .truncate(),
    ))
    .child(
        text(caption)
            .font_family(FONT_UI)
            .text_size(px(SIDEBAR_CAPTION))
            .line_height(px(TYPE_UI_LINE))
            .text_color(move || tokens::palette().ink_caption)
            .truncate(),
    );
    view().w_full().flex_row().items_center().child(main)
}

fn entry_row_with_toggle(
    state: AppState,
    language: Language,
    artifact: Artifact,
    expanded: Signal<HashSet<PathBuf>>,
    dir: PathBuf,
    name: String,
) -> View {
    let origin = origin_label(artifact.origin, language);
    let harness = artifact.harness.clone();
    let path = artifact.path.clone();
    let accessible = super::copy::open_label(&artifact.label, origin, &harness, language);
    let duration = prims::press_color_duration();
    let press_state = state.clone();
    let label = artifact.label.clone();
    let is_open = {
        let dir = dir.clone();
        move || expanded.with(|set| set.contains(&dir))
    };
    let main = prims::press_feedback_with_duration(
        view()
            .test_id("artifact-row")
            .role(AccessibilityRole::Button)
            .optional_label(Some(SharedString::from(accessible)))
            .cursor_pointer()
            .flex_1()
            .min_w(px(0.0))
            .pl(px(SPACE_5))
            .pr(px(SPACE_2))
            .py(px(SPACE_1))
            .flex_col()
            .group()
            .on_press(move |_: &PressEvent| {
                if press_state.palette_is_open() {
                    press_state.close_palette();
                }
                press_state.open_file(path.clone());
            }),
        duration,
    )
    .child(motion::ease_out(
        text(label)
            .font_family(FONT_UI)
            .text_size(px(TYPE_UI))
            .line_height(px(TYPE_UI_LINE))
            .text_color(move || tokens::palette().ink_rest)
            .transition_colors()
            .duration(move || duration.get())
            .group_hover(|s| s.text_color(|| tokens::palette().ink))
            .group_focus_visible(|s| s.text_color(|| tokens::palette().ink))
            .truncate(),
    ))
    .child(
        text(caption_for(&artifact, origin))
            .font_family(FONT_UI)
            .text_size(px(SIDEBAR_CAPTION))
            .line_height(px(TYPE_UI_LINE))
            .text_color(move || tokens::palette().ink_caption)
            .truncate(),
    );
    let toggle_name = name;
    let toggle_label = {
        let is_open = is_open.clone();
        let toggle_name = toggle_name.clone();
        move || {
            SharedString::from(super::copy::skill_toggle_label(
                is_open(),
                &toggle_name,
                language,
            ))
        }
    };
    let toggle = {
        move || {
            expanded.update(|set| {
                if !set.remove(&dir) {
                    set.insert(dir.clone());
                }
            });
        }
    };
    let expanded_state = is_open.clone();
    let toggle_control = prims::press_feedback_with_duration(
        view()
            .test_id("artifact-skill-toggle")
            .role(AccessibilityRole::Button)
            .optional_label(toggle_label)
            .accessibility_state(move || AccessibilityState {
                expanded: Some(expanded_state()),
                ..AccessibilityState::default()
            })
            .w(px(SPACE_3))
            .h(px(SPACE_3))
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(Color::TRANSPARENT)
            .on_press(move |_: &PressEvent| toggle()),
        duration,
    )
    .child(prims::faint(move || {
        SharedString::from(if is_open() { "\u{25be}" } else { "\u{25b8}" })
    }));
    view()
        .w_full()
        .flex_row()
        .items_center()
        .child(toggle_control)
        .child(main)
}

fn caption_for(artifact: &Artifact, origin: &str) -> String {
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
