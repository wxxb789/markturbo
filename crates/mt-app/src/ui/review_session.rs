//! Review UI session: focus scheduling, result observation, stale drain,
//! keyboard shortcuts and revision handoff.

use std::time::Duration;

use nsh_core::{element::KeyOptions, keymap::When, prelude::*};

use crate::{
    state::{AppState, ReviewView},
    ui::{
        glow,
        motion::Heat,
        review::{current_question, priority_order, reviewed_tab},
        room,
    },
};

/// What the field remembers between rebuilds. One per window.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Session {
    /// The result it belongs to; a new one resets the rest.
    pub(super) view: Option<ReviewView>,
    /// The question ordinals the user answered, and the ones they skipped.
    pub(super) answered: Vec<usize>,
    pub(super) skipped: Vec<usize>,
    /// The finding `J`/`K` stepped to.
    pub(super) focus: Option<usize>,
    /// Whether the docked position is showing that finding rather than the
    /// question to answer.
    pub(super) showing_finding: bool,
    pub(super) showing_finding_before_revision: Option<bool>,
    /// Whether the user expanded `All fields`.
    pub(super) all_fields: bool,
    /// Whether the user cancelled this run's wait.
    pub(super) cancelled: bool,
    /// Whether the run has been waiting long enough for the seconds hint.
    pub(super) slow: bool,
    /// Whether the shown result went stale: its emitters drain once, with the
    /// column's afterimage, and never ignite again.
    pub(super) stale: bool,
}

/// What takes the keyboard focus once, when its state is entered: the field
/// asks for it here rather than through `autoFocus`, which would take the
/// focus back on every rebuild — and steal it from `J`/`K`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Focus {
    /// The answer field of question `index`.
    Answer(usize),
    /// `Prepare revision`, once every question is answered or skipped.
    Prepare,
    /// `Review again`, on a result that is already stale.
    ReviewAgain,
}

pub(super) fn focus_request() -> Signal<Option<Focus>> {
    global::<Option<Focus>>()
}

/// A one-shot focus, kept alive until it fires: an effect runs before the
/// commit that carries the control is in, so the ref reaches it only at the
/// next step of the executor. `global` keys on the type, so this newtype
/// gives the focus step a slot of its own; the UI timers once shared one
/// `Option<Spawned<()>>` and one timer's write displaced another timer's
/// handle.
#[allow(
    dead_code,
    reason = "a keep-alive handle: the slot's occupancy is the whole contract"
)]
#[derive(Default)]
pub(crate) struct FocusStep(pub(crate) Option<Spawned<()>>);

pub(crate) fn focus_step() -> Signal<FocusStep> {
    global::<FocusStep>()
}

/// A question never takes the keyboard from the source editor the user is
/// typing in — a stale result's `Review again` included: a background result
/// arriving while the user types must not yank the focus anywhere. Nor does
/// it take the keyboard from an open consent card, which owns it while it is
/// open.
pub(super) fn arrival_focus(
    stale: bool,
    current: Option<usize>,
    editor_focused: bool,
    consent_open: bool,
) -> Option<Focus> {
    if editor_focused || consent_open {
        return None;
    }
    if stale {
        return Some(Focus::ReviewAgain);
    }
    match current {
        Some(index) => Some(Focus::Answer(index)),
        None => Some(Focus::Prepare),
    }
}

pub(super) fn focus_soon(reference: ElementRef) {
    let step = set_timeout(Duration::from_millis(0), move || reference.focus());
    focus_step().set(FocusStep(Some(step)));
}

pub(super) fn session() -> Signal<Session> {
    global::<Session>()
}

/// The wait was cancelled: the review field shows its cancelled state when
/// no result replaced it.
pub(crate) fn mark_wait_cancelled() {
    session().update(|session| session.cancelled = true);
}

pub(super) fn prepare_revision(state: &AppState, session: Signal<Session>) {
    session.update(|session| {
        session.showing_finding_before_revision = Some(session.showing_finding);
        session.showing_finding = false;
    });
    state.start_revision();
}

pub(crate) fn cancel_revision(state: &AppState) {
    restore_showing_finding();
    state.cancel_revision();
}

/// Cancel the Revision the tab on screen owns, restoring the session state
/// the prepare switched away from.
pub(crate) fn cancel_active_revision(state: &AppState) {
    restore_showing_finding();
    state.cancel_active_revision();
}

pub(crate) fn restore_showing_finding() {
    session().update(|session| {
        if let Some(showing_finding) = session.showing_finding_before_revision.take() {
            session.showing_finding = showing_finding;
        }
    });
}

/// Every model item's heat: the goal, the questions (in the state's order)
/// and the findings. Built once per result, so a rebuild binds the same
/// emitters and an animation never restarts.
#[derive(Clone, Default)]
pub(super) struct Emitters {
    pub(super) goal: Heat,
    pub(super) questions: Vec<Heat>,
    pub(super) findings: Vec<Heat>,
}

pub(super) fn emitters() -> Signal<Emitters> {
    global::<Emitters>()
}

/// The step that will show the seconds hint, kept alive until it fires.
/// `global` keys on the type, so this newtype gives the hint a slot of its
/// own; the UI timers once shared one `Option<Spawned<()>>` and one timer's
/// write displaced another timer's handle.
#[allow(
    dead_code,
    reason = "a keep-alive handle: the slot's occupancy is the whole contract"
)]
#[derive(Default)]
pub(crate) struct HintStep(pub(crate) Option<Spawned<()>>);

pub(crate) fn hint_step() -> Signal<HintStep> {
    global::<HintStep>()
}

pub(super) fn observe(state: &AppState, session: Signal<Session>) {
    let state = state.clone();
    effect(move || {
        let view = state.review_view.get();
        // The review belongs to the tab it was made from, whatever tab the
        // user is on when it arrives: its anchors and its `lines N–M` are
        // that document's, and another document's bytes never receive them.
        // The tab list is read untracked — only the result re-runs this.
        let reviewed = view.as_ref().and_then(|view| reviewed_tab(&state, view));
        glow::observe(view.as_ref(), reviewed.as_ref());
        let known = session.get_untracked();
        let arrival = match (&known.view, &view) {
            (Some(known), Some(view)) => !known.same_result(view),
            (None, None) => return,
            _ => true,
        };
        if !arrival {
            // The same result moved on: the first edit drains the field's
            // light with the column's afterimage, once.
            if starts_drain(&known, view.as_ref()) {
                drain_emitters(&emitters().get_untracked());
                session.update(|session| session.stale = true);
            }
            return;
        }
        let next = Session {
            view: view.clone(),
            stale: view.as_ref().is_some_and(|view| view.stale),
            ..Session::default()
        };
        let emitters = emitters();
        match &view {
            Some(view) => {
                let order = priority_order(&view.questions_detail);
                let current = current_question(&next, &order);
                // Under a detached owner: an emitter is a handle held by the
                // owner it is made under, and this effect's owner dies with
                // every re-run of it and with every rebuild of the field. A
                // handle whose owner is gone does nothing, so the heats would
                // stop moving — the field's own lines and the column's
                // docked position alike.
                let built = Owner::detached().run(|| Emitters {
                    goal: Heat::cold(),
                    questions: order.iter().map(|_| Heat::cold()).collect(),
                    findings: view
                        .findings_anchored
                        .iter()
                        .map(|_| Heat::cold())
                        .collect(),
                });
                emitters.set(built.clone());
                // A result that arrives already stale is drawn at the
                // afterimage from the first frame: nothing ignites.
                if !view.stale {
                    built.goal.ignite();
                    for (slot, index) in order.iter().enumerate() {
                        let Some(heat) = built.questions.get(slot).cloned() else {
                            continue;
                        };
                        if Some(*index) == current {
                            heat.ignite_hold();
                        } else {
                            heat.ignite();
                        }
                    }
                }
                // Nothing is focused yet: the question is the one HOT item
                // until `J`/`K` (or the stepper) steps to a finding.
                glow::focus_finding(None);
                level_finding(&state, view.tab_id, 0, true);
                // A result must not take the keyboard from the source
                // editor: while the user is typing there, the question waits
                // for a press instead.
                focus_request().set(arrival_focus(
                    view.stale,
                    current,
                    state.source_editor_focused.get_untracked(),
                    state.consent_open(),
                ));
            }
            None => {
                emitters.set(Emitters::default());
                focus_request().set(None);
            }
        }
        session.set(next);
    });
}

/// The seconds hint: after a full second of waiting, one resting line.
pub(super) fn loading_hint(state: &AppState, session: Signal<Session>) {
    let busy_state = state.clone();
    let step = hint_step();
    effect(move || {
        if busy_state.review_busy() {
            session.update(|session| session.slow = false);
            let inner_state = busy_state.clone();
            step.set(HintStep(Some(set_timeout(
                Duration::from_secs(1),
                move || {
                    if inner_state.review_busy() {
                        session.update(|session| session.slow = true);
                    }
                },
            ))));
        } else {
            step.set(HintStep(None));
            session.update(|session| session.slow = false);
        }
    });
}

/// `Esc` cancels the wait; `J`/`K` step the current finding. Both bind while
/// this field's owner lives (the shell keeps it only while the review is the
/// field's surface). `J`/`K` fire only while no text input edits, so typing
/// an answer never steps a finding, and while no consent card owns the
/// keyboard.
pub(super) fn keys(state: &AppState, session: Signal<Session>) {
    // `Esc` fires wherever the focus is: the keymap counts it as one an
    // editor uses, and the spec's 'Esc cancels' must reach this handler
    // while the column's editor has the focus.
    on_key_with(
        "escape",
        KeyOptions {
            when: When::Always,
            ..KeyOptions::default()
        },
        {
            let state = state.clone();
            move |_| {
                room::escape(&state);
            }
        },
    );
    let step_state = state.clone();
    effect(move || {
        if step_state.consent_open() {
            return;
        }
        for (key, delta) in [("j", 1i32), ("k", -1i32)] {
            let state = step_state.clone();
            on_key_with(
                key,
                KeyOptions {
                    when: When::NotEditing,
                    ..KeyOptions::default()
                },
                move |_| step_finding(&state, session, delta),
            );
        }
    });
}

pub(super) fn step_finding(state: &AppState, session: Signal<Session>, delta: i32) {
    let Some(view) = state.review_view.get_untracked() else {
        return;
    };
    if view.stale {
        return;
    }
    let count = view.findings_anchored.len() as i32;
    if count == 0 {
        return;
    }
    let current = session.get_untracked();
    let last = count as usize - 1;
    // From nothing focused, a step lands on the first (or, backwards, the
    // last) finding: it must not step past the one it meant.
    let (from, to) = match current.focus.map(|from| from.min(last)) {
        Some(from) => (
            Some(from),
            (from as i32 + delta).clamp(0, last as i32) as usize,
        ),
        None => (None, if delta >= 0 { 0 } else { last }),
    };
    session.update(|session| {
        session.focus = Some(to);
        session.showing_finding = true;
    });
    glow::focus_finding(Some(to));
    level_finding(state, view.tab_id, to, false);
    let heats = emitters().get_untracked().findings;
    if let Some(from) = from
        && from != to
        && let Some(heat) = heats.get(from).cloned()
    {
        heat.cool();
    }
    if let Some(heat) = heats.get(to).cloned() {
        heat.ignite_hold();
    }
}

fn level_finding(state: &AppState, tab_id: Option<u64>, finding: usize, animated: bool) {
    if let Some(tab_id) = tab_id
        && let Some(line) = glow::anchor_line(finding)
    {
        if animated {
            state.focus_document_line(tab_id, line);
        } else {
            state.focus_document_line_instant(tab_id, line);
        }
    }
}

/// Whether this observation starts the field's drain: the shown result went
/// stale, and it has not drained yet — a later edit never drains it again.
fn starts_drain(known: &Session, view: Option<&ReviewView>) -> bool {
    view.is_some_and(|view| view.stale) && !known.stale
}

/// Drains every emitter of the shown result: the field's light leaves with
/// the column's afterimage when the source moves on.
fn drain_emitters(emitters: &Emitters) {
    emitters.goal.drain();
    for heat in &emitters.questions {
        heat.drain();
    }
    for heat in &emitters.findings {
        heat.drain();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_field_drains_once_when_the_result_goes_stale() {
        let fresh = Session::default();
        let live = ReviewView::default();
        let stale = ReviewView {
            stale: true,
            ..ReviewView::default()
        };
        assert!(!starts_drain(&fresh, None), "no result, no drain");
        assert!(
            !starts_drain(&fresh, Some(&live)),
            "a live result does not drain"
        );
        assert!(starts_drain(&fresh, Some(&stale)), "the first edit drains");
        let drained = Session {
            stale: true,
            ..Session::default()
        };
        assert!(
            !starts_drain(&drained, Some(&stale)),
            "a drained result never drains again"
        );
    }
}
