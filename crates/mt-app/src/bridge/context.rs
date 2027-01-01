use mt_core::{Severity, agent_artifacts::context::ResolutionStatus, settings::Language};
use nsh_core::{Color, prelude::*};

use super::view_model;
use crate::{
    i18n::{self, Key},
    state::{AppState, flow_copy},
    ui::{
        context::{
            S, diagnostic_rows, hide_text_label, instruction_rows, open_label, s, show_text_label,
            skill_rows, source_rows,
        },
        motion,
        tokens::{self, Palette},
    },
};

pub(super) fn register(registry: &mut Registry) {
    registry.module::<AgentContext>();
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ContextSource {
    pub key: String,
    pub index: u32,
    pub number: String,
    pub path: String,
    pub path_label: String,
    pub detail: String,
    pub count: String,
    pub includable: bool,
    pub included: bool,
    pub preview: Option<String>,
    pub show_label: String,
    pub hide_label: String,
    pub open_label: String,
    pub include_label: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ContextItem {
    pub key: String,
    pub index: u32,
    pub label: String,
    pub origin: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ContextDiagnostic {
    pub key: String,
    pub message: String,
    /// `error`, `warning` or `info`.
    pub severity: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ContextModel {
    pub source_count: u32,
    pub busy: bool,
    pub error: Option<String>,
    pub status: Option<String>,
    pub diagnostics: Vec<ContextDiagnostic>,
    pub no_sources: bool,
    pub sources: Vec<ContextSource>,
    pub instructions: Vec<ContextItem>,
    pub skills: Vec<ContextItem>,
    pub assumptions: Vec<String>,
    pub project_root: Option<String>,
    pub review_label: String,
    pub review_disabled: bool,
    pub review_waiting: bool,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ContextStrings {
    pub title: String,
    pub order_caption: String,
    pub later_overrides: String,
    pub resolving: String,
    pub no_sources: String,
    pub not_applied: String,
    pub skills: String,
    pub profile_rules: String,
    pub include: String,
    pub open: String,
    pub review_waiting: String,
    pub refresh: String,
    pub close: String,
}

/// The two ends of the outbound light in both themes, and its timing.
#[derive(Clone, PartialEq, JsObject)]
pub struct ContextLight {
    pub light_ink: String,
    pub light_ink_rest: String,
    pub light_leaving: String,
    pub dark_ink: String,
    pub dark_ink_rest: String,
    pub dark_leaving: String,
    pub ignite_ms: f32,
    pub decay_ms: f32,
    pub type_source: f32,
    pub type_source_line: f32,
}

#[module]
pub struct AgentContext;

#[module]
impl AgentContext {
    pub fn model(_cx: &mut ModuleCx) -> Memo<ContextModel> {
        let state = crate::host::state();
        view_model(move || model(&state))
    }

    pub fn strings(_cx: &mut ModuleCx) -> Memo<ContextStrings> {
        let state = crate::host::state();
        view_model(move || strings(state.settings.get().language))
    }

    pub fn light() -> ContextLight {
        let hex = |pick: fn(&Palette) -> Color| {
            [&tokens::LIGHT, &tokens::DARK].map(|palette| {
                let (r, g, b, a) = pick(palette).to_f64();
                let byte = |channel: f64| (channel * 255.0).round() as u8;
                format!(
                    "#{:02x}{:02x}{:02x}{:02x}",
                    byte(r),
                    byte(g),
                    byte(b),
                    byte(a)
                )
            })
        };
        let [light_ink, dark_ink] = hex(|palette| palette.ink);
        let [light_ink_rest, dark_ink_rest] = hex(|palette| palette.ink_rest);
        let [light_leaving, dark_leaving] = hex(|palette| palette.leaving);
        ContextLight {
            light_ink,
            light_ink_rest,
            light_leaving,
            dark_ink,
            dark_ink_rest,
            dark_leaving,
            ignite_ms: motion::IGNITE_MS,
            decay_ms: motion::OUTBOUND_DECAY_MS,
            type_source: tokens::TYPE_SOURCE,
            type_source_line: tokens::TYPE_SOURCE_LINE,
        }
    }

    pub fn open_source(index: u32, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        let path = state.context_resolved.with(|resolved| {
            let source = resolved.as_ref()?.sources.get(index as usize)?;
            Some(source.path.clone())
        });
        if let Some(path) = path {
            state.open_file(path);
        }
    }

    pub fn open_instruction(index: u32, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        if let Some(row) = instruction_rows(&state).into_iter().nth(index as usize) {
            state.open_file(row.path);
        }
    }

    pub fn open_skill(index: u32, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        if let Some(row) = skill_rows(&state).into_iter().nth(index as usize) {
            state.open_file(row.path);
        }
    }

    pub fn include(index: u32, included: bool, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        let index = index as usize;
        if included != state.context_selected.get().contains(&index) {
            state.toggle_context_source(index);
        }
    }

    pub fn review(_cx: &mut ModuleCx) {
        crate::host::state().review_with_context();
    }

    pub fn refresh(_cx: &mut ModuleCx) {
        crate::host::state().refresh_context();
    }

    pub fn close(_cx: &mut ModuleCx) {
        let state = crate::host::state();
        state.close_context();
        state.focus_editor();
    }
}

fn model(state: &AppState) -> ContextModel {
    let language = state.settings.get().language;
    let selected = state.context_selected.get();
    let busy = state.context_busy();
    let error = state.context_error.get().map(|error| error.to_string());
    let (source_count, status, no_sources, assumptions, project_root) =
        state.context_resolved.with(|resolved| {
            let Some(resolved) = resolved.as_ref() else {
                return (0, None, false, Vec::new(), None);
            };
            let status = match resolved.status {
                ResolutionStatus::Resolved => None,
                ResolutionStatus::Partial => Some(S::StatusPartial),
                ResolutionStatus::InvalidInput => Some(S::StatusInvalid),
                ResolutionStatus::InventoryOnly => Some(S::StatusInventory),
            };
            let no_sources = matches!(
                resolved.status,
                ResolutionStatus::Resolved | ResolutionStatus::Partial
            ) && resolved.sources.is_empty();
            (
                resolved.sources.len() as u32,
                status.map(|status| s(status, language).to_owned()),
                no_sources,
                resolved
                    .assumptions
                    .iter()
                    .map(|assumption| {
                        format!("{}: {assumption}", i18n::t(language, Key::Assumption))
                    })
                    .collect(),
                resolved.project_root.as_ref().map(|root| {
                    format!(
                        "{} \u{b7} {}",
                        s(S::ProjectRoot, language),
                        root.display().to_string().replace('\\', "/")
                    )
                }),
            )
        });
    let instructions = instruction_rows(state)
        .into_iter()
        .enumerate()
        .map(|(index, row)| ContextItem {
            key: row.key.to_string(),
            index: index as u32,
            label: row.label.to_string(),
            origin: row.origin.to_string(),
        })
        .collect();
    let skills = skill_rows(state)
        .into_iter()
        .enumerate()
        .map(|(index, row)| ContextItem {
            key: row.key.to_string(),
            index: index as u32,
            label: row.label.to_string(),
            origin: row.origin.to_string(),
        })
        .collect();
    ContextModel {
        source_count,
        no_sources: !busy && error.is_none() && no_sources,
        busy,
        error,
        status,
        diagnostics: diagnostic_rows(state, language)
            .into_iter()
            .map(|row| ContextDiagnostic {
                key: row.key.to_string(),
                message: row.message.to_string(),
                severity: match row.severity {
                    Severity::Error => "error",
                    Severity::Warning => "warning",
                    Severity::Info => "info",
                }
                .to_owned(),
            })
            .collect(),
        sources: source_rows(state, language)
            .into_iter()
            .map(|row| {
                let included = selected.contains(&row.index);
                ContextSource {
                    key: row.key.to_string(),
                    index: row.index as u32,
                    number: row.number.to_string(),
                    path: row.path.to_string_lossy().into_owned(),
                    show_label: show_text_label(language, &row.path_label),
                    hide_label: hide_text_label(language, &row.path_label),
                    open_label: open_label(language, &row.path_label),
                    include_label: i18n::effective_context_choice_label(language, included)
                        .to_owned(),
                    path_label: row.path_label.to_string(),
                    detail: row.detail.to_string(),
                    count: row.count.map(|count| count.to_string()).unwrap_or_default(),
                    includable: row.includable,
                    included,
                    preview: row.preview.map(|preview| preview.to_string()),
                }
            })
            .collect(),
        instructions,
        skills,
        assumptions,
        project_root,
        review_label: i18n::t(
            language,
            if selected.is_empty() {
                Key::Review
            } else {
                Key::ReviewWithContext
            },
        )
        .to_owned(),
        review_disabled: state.active.get().is_none() || state.review_busy_elsewhere(),
        review_waiting: state.review_busy_elsewhere(),
    }
}

fn strings(language: Language) -> ContextStrings {
    let local = |key| s(key, language).to_owned();
    let t = |key| i18n::t(language, key).to_owned();
    ContextStrings {
        title: local(S::Context),
        order_caption: local(S::OrderCaption),
        later_overrides: local(S::LaterOverrides),
        resolving: t(Key::ResolvingInstructions),
        no_sources: local(S::NoSources),
        not_applied: local(S::NotAppliedByCodex),
        skills: t(Key::SectionSkills),
        profile_rules: local(S::ProfileRules),
        include: local(S::IncludeInReview),
        open: t(Key::Open),
        review_waiting: flow_copy::S::ReviewWaitingElsewhere
            .text(language)
            .to_owned(),
        refresh: t(Key::Refresh),
        close: t(Key::Close),
    }
}
