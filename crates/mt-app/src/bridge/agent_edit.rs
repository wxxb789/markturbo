use mt_core::{agent_edit::AgentEditAction, settings::Language};
use nsh_core::prelude::*;

use super::view_model;
use crate::{
    i18n::{self, Key},
    state::AppState,
    ui::{
        agent_edit::{self, AgentEditDiff, S},
        tokens,
    },
};

pub(super) fn register(registry: &mut Registry) {
    registry.module::<AgentEdit>();
    registry.register::<AgentEditDiff>();
}

#[derive(Clone, PartialEq, JsObject)]
pub struct AgentEditModel {
    pub status: Option<String>,
    pub status_error: bool,
    pub waiting: bool,
    pub bar: bool,
    pub proposal: bool,
    pub include_context: bool,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct AgentEditStrings {
    pub title: String,
    pub close: String,
    pub waiting: String,
    pub cancel: String,
    pub tighten: String,
    pub rewrite: String,
    pub translate: String,
    pub include_on: String,
    pub include_off: String,
    pub instruction: String,
    pub instruction_hint: String,
    pub run: String,
    pub scope_hint: String,
    pub accept: String,
    pub reject: String,
    pub accept_hint: String,
    pub reject_hint: String,
    pub dismiss_hint: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct AgentEditMetrics {
    pub space5: f32,
    pub font_input: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, PropEnum)]
pub enum AgentEditRun {
    #[default]
    Tighten,
    Rewrite,
    Translate,
    Custom,
}

#[module]
pub struct AgentEdit;

#[module]
impl AgentEdit {
    pub fn metrics() -> AgentEditMetrics {
        AgentEditMetrics {
            space5: tokens::SPACE_5,
            font_input: tokens::FONT_INPUT.to_owned(),
        }
    }

    pub fn model(_cx: &mut ModuleCx) -> Memo<AgentEditModel> {
        let state = crate::host::state();
        view_model(move || model(&state))
    }

    pub fn strings(_cx: &mut ModuleCx) -> Memo<AgentEditStrings> {
        let state = crate::host::state();
        view_model(move || strings(state.settings.get().language))
    }

    pub fn instruction(_cx: &mut ModuleCx) -> Signal<String> {
        crate::host::state().agent_edit_instruction
    }

    pub fn set_instruction(text: String, _cx: &mut ModuleCx) {
        crate::host::state().agent_edit_instruction.set(text);
    }

    pub fn toggle_context(_cx: &mut ModuleCx) {
        crate::host::state()
            .agent_edit_include_context
            .update(|on| *on = !*on);
    }

    /// Prepares a run: nothing is sent before the consent card.
    pub fn run(action: AgentEditRun, _cx: &mut ModuleCx) {
        crate::host::state().start_agent_edit(match action {
            AgentEditRun::Tighten => AgentEditAction::Tighten,
            AgentEditRun::Rewrite => AgentEditAction::Rewrite,
            AgentEditRun::Translate => AgentEditAction::Translate,
            AgentEditRun::Custom => AgentEditAction::Custom,
        });
    }

    pub fn dismiss(_cx: &mut ModuleCx) {
        crate::host::state().dismiss_agent_edit();
    }

    pub fn cancel(_cx: &mut ModuleCx) {
        let state = crate::host::state();
        state.cancel_active_agent_edit();
        state.focus_editor();
    }

    pub fn accept(_cx: &mut ModuleCx) {
        agent_edit::accept(&crate::host::state());
    }

    pub fn reject(_cx: &mut ModuleCx) {
        agent_edit::reject(&crate::host::state());
    }
}

fn model(state: &AppState) -> AgentEditModel {
    let proposal = state.agent_edit_active_view().is_some();
    let busy = state.agent_edit_busy();
    AgentEditModel {
        status: state
            .agent_edit_status
            .with(|status| status.as_ref().map(ToString::to_string)),
        status_error: state.agent_edit_status_error.get(),
        waiting: busy && !proposal,
        bar: !busy && !proposal,
        proposal,
        include_context: state.agent_edit_include_context.get(),
    }
}

fn strings(language: Language) -> AgentEditStrings {
    let t = |key| i18n::t(language, key).to_owned();
    let s = |key: S| key.text(language).to_owned();
    AgentEditStrings {
        title: t(Key::AgentEditTitle),
        close: t(Key::AgentEditClose),
        waiting: t(Key::AgentEditWaiting),
        cancel: t(Key::Cancel),
        tighten: t(Key::AgentEditTighten),
        rewrite: t(Key::AgentEditRewrite),
        translate: t(Key::AgentEditTranslate),
        include_on: s(S::IncludeOn),
        include_off: s(S::IncludeOff),
        instruction: t(Key::AgentEditInstruction),
        instruction_hint: t(Key::AgentEditInstructionHint),
        run: t(Key::AgentEditRun),
        scope_hint: s(S::ScopeHint),
        accept: t(Key::AgentEditAccept),
        reject: t(Key::AgentEditReject),
        accept_hint: s(S::AcceptHint),
        reject_hint: s(S::RejectHint),
        dismiss_hint: s(S::DismissHint),
    }
}
