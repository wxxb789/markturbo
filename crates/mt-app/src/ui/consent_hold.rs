//! The send hold's charge, cooling and filament glow.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use mt_core::settings::Language;
use nsh_core::{element::AnimatedValue, prelude::*};

use super::consent_copy::S;
use super::manifest::bytes_label;
use super::{ConsentKind, KeyRole, cancel, role_of};
use crate::{
    state::{AppState, OutboundConsent},
    ui::{motion, tokens},
};

/// The filament's colour: the ramp's three stops, interpolated by the charge.
pub(super) trait FilamentGlow {
    fn filament_glow(&self) -> AnimatedNode;
}

/// What the hold control's label says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HoldLabel {
    Idle,
    Holding,
    /// Reduced motion: the filament's three discrete steps.
    StepOne,
    StepTwo,
    StepThree,
    Released,
    Sent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoldPath {
    Pointer,
    CtrlEnter,
    SendEnter,
    SendSpace,
}

impl HoldPath {
    fn is_keyboard(self) -> bool {
        !matches!(self, HoldPath::Pointer)
    }
}

/// The charge after holding for `ms` from `charge`.
fn charged(charge: f32, ms: f32) -> f32 {
    (charge + ms / motion::FILAMENT_CHARGE_MS).min(1.0)
}

/// The charge after `ms` with the press ended: the spec's decay to dull, tau
/// 250ms.
fn cooled(charge: f32, ms: f32) -> f32 {
    charge * (-ms / motion::FILAMENT_RELEASE_TAU_MS).exp()
}

/// Milliseconds since `at` on the engine's clock, which the hold's timers
/// also run on.
fn elapsed_ms(at: Instant) -> f32 {
    nsh_core::time::now()
        .saturating_duration_since(at)
        .as_secs_f32()
        * 1000.0
}

/// How many of reduced motion's three steps a charge has reached: 0 before the
/// first third, 1 and 2 in the middle, and never 3 (the charge completing is
/// the third step, drawn as `Sending`).
fn reduced_step(charge: f32) -> u8 {
    let reached = (charge * 3.0).floor();
    reached.clamp(0.0, 2.0) as u8
}

#[cfg(test)]
pub(super) fn charged_for_test(charge: f32, ms: f32) -> f32 {
    charged(charge, ms)
}

#[cfg(test)]
pub(super) fn reduced_step_for_test(charge: f32) -> u8 {
    reduced_step(charge)
}

/// One hold: the filament's charge, the timers that decide when the charge is
/// full or a key was let go, and the single send it authorizes.
#[derive(Clone)]
pub(super) struct Hold {
    state: AppState,
    kind: ConsentKind,
    language: Language,
    total: Rc<Cell<u64>>,
    manifest: Rc<RefCell<Option<OutboundConsent>>>,
    focused: Rc<Cell<bool>>,
    label: Signal<HoldLabel>,
    heat: AnimatedValue,
    charging: Rc<Cell<Option<Instant>>>,
    path: Rc<Cell<Option<HoldPath>>>,
    completion: Rc<RefCell<Option<Spawned<()>>>>,
    steps: Rc<RefCell<Vec<Spawned<()>>>>,
    notice: Rc<RefCell<Option<Spawned<()>>>>,
    spent: Rc<Cell<bool>>,
}

impl Hold {
    pub(super) fn new(state: AppState, kind: ConsentKind, language: Language) -> Self {
        Self {
            state,
            kind,
            language,
            total: Rc::new(Cell::new(0)),
            manifest: Rc::new(RefCell::new(None)),
            focused: Rc::new(Cell::new(false)),
            label: signal(HoldLabel::Idle),
            heat: animated_value(0.0),
            charging: Rc::new(Cell::new(None)),
            path: Rc::new(Cell::new(None)),
            completion: Rc::new(RefCell::new(None)),
            steps: Rc::new(RefCell::new(Vec::new())),
            notice: Rc::new(RefCell::new(None)),
            spent: Rc::new(Cell::new(false)),
        }
    }

    pub(super) fn state(&self) -> AppState {
        self.state.clone()
    }

    pub(super) fn label(&self) -> Signal<HoldLabel> {
        self.label
    }

    pub(super) fn heat(&self) -> AnimatedValue {
        self.heat
    }

    /// Track focus on the Send control; blurring Send always releases an active hold.
    pub(super) fn set_send_focused(&self, focused: bool) {
        self.focused.set(focused);
        if !focused {
            self.release();
        }
    }

    /// Follow the body under the card. Every rebuild makes new controls, so
    /// the old ones' state goes with them: the focus flag (a view that is
    /// removed hears no blur) and any press or key charge in flight (its
    /// release can never arrive). A *different* manifest (a scope switch) also
    /// re-arms the hold, because the charge belongs to the binding that just
    /// went away.
    pub(super) fn rebuild(&self, manifest: Option<&OutboundConsent>, total: u64) {
        let changed = {
            let stored = self.manifest.borrow();
            let stored: &Option<OutboundConsent> = &stored;
            stored.as_ref() != manifest
        };
        self.total.set(total);
        self.cancel_completion();
        self.cancel_steps();
        self.charging.set(None);
        self.heat.stop();
        self.focused.set(false);
        self.path.set(None);
        if self.spent.get() {
            // The send already left: its label and full charge stay until the
            // card unmounts.
            return;
        }
        self.heat.set(0.0);
        self.end_notice();
        if !changed {
            // The same binding, a new body: the charge it may have started is
            // gone with the old controls, and the card says so again.
            self.label.try_set(HoldLabel::Idle);
            return;
        }
        *self.manifest.borrow_mut() = manifest.cloned();
        self.spent.set(false);
        self.label.try_set(HoldLabel::Idle);
    }

    /// A pointer press starts a hold from zero: one press, one charge, and
    /// any charge another path owns ends now.
    pub(super) fn press(&self) {
        if self.spent.get() {
            return;
        }
        self.begin(HoldPath::Pointer);
    }

    /// Starts a charge from zero for `path` and schedules the completion a
    /// full [`motion::FILAMENT_CHARGE_MS`] later. A charge already in flight
    /// ends with this call: a fresh press always starts over.
    fn begin(&self, path: HoldPath) {
        self.end_notice();
        self.cancel_completion();
        self.cancel_steps();
        self.path.set(Some(path));
        self.charging.set(Some(nsh_core::time::now()));
        self.heat.stop();
        let hold = self.clone();
        let slot = self.completion.clone();
        if motion::reduced_motion() {
            // Reduced motion: the same charge, drawn in three discrete steps.
            self.press_reduced(0.0);
        } else {
            self.label.try_set(HoldLabel::Holding);
            self.heat
                .timing_with(1.0, Timing::new(motion::FILAMENT_CHARGE_MS, motion::LINEAR));
        }
        *slot.borrow_mut() = Some(set_timeout(
            Duration::from_millis(motion::FILAMENT_CHARGE_MS as u64),
            move || {
                hold.completion.borrow_mut().take();
                hold.complete();
            },
        ));
    }

    /// The reduced-motion charge: the filament jumps to a third and then two
    /// thirds (labelled `1/3`, `2/3`), and [`Hold::complete`] reads `Sending`.
    /// The charge itself is the same, so the hold length and every
    /// authorization are unchanged.
    fn press_reduced(&self, value: f32) {
        self.cancel_steps();
        let third = motion::FILAMENT_CHARGE_MS / 3.0;
        let elapsed = value * motion::FILAMENT_CHARGE_MS;
        for step in [1_u8, 2] {
            if step <= reduced_step(value) {
                self.step_to(step);
                continue;
            }
            let wait = f32::from(step) * third - elapsed;
            let hold = self.clone();
            let slot = self.steps.clone();
            slot.borrow_mut()
                .push(set_timeout(Duration::from_millis(wait as u64), move || {
                    hold.step_to(step)
                }));
        }
    }

    /// One reduced-motion step: the filament jumps to its third and the label
    /// says where the hold is.
    fn step_to(&self, step: u8) {
        if self.spent.get() || self.charging.get().is_none() {
            return;
        }
        self.heat.stop();
        self.heat.set(f32::from(step) / 3.0);
        self.label.try_set(if step == 1 {
            HoldLabel::StepOne
        } else {
            HoldLabel::StepTwo
        });
    }

    /// The press ended before the charge was full: cool back and say so. The
    /// authorization is zero, whatever the filament drew.
    pub(super) fn release(&self) {
        if self.spent.get() {
            return;
        }
        self.path.set(None);
        let Some(at) = self.charging.take() else {
            return;
        };
        let value = charged(0.0, elapsed_ms(at));
        self.cancel_completion();
        self.cancel_steps();
        self.cool(value);
        self.label.try_set(HoldLabel::Released);
        let hold = self.clone();
        let slot = self.notice.clone();
        *slot.borrow_mut() = Some(set_timeout(
            Duration::from_millis(motion::CONSENT_NOTICE_MS),
            move || {
                hold.notice.borrow_mut().take();
                if hold.charging.get().is_none() && !hold.spent.get() {
                    hold.label.try_set(HoldLabel::Idle);
                }
            },
        ));
    }

    /// Drops the charge and its completion timer without a notice: the card
    /// is leaving, so nothing it said would be seen.
    pub(super) fn cancel_hold(&self) {
        if self.spent.get() {
            return;
        }
        self.path.set(None);
        self.charging.set(None);
        self.cancel_completion();
        self.cancel_steps();
        self.end_notice();
        self.heat.stop();
        self.heat.set(0.0);
        self.label.try_set(HoldLabel::Idle);
    }

    /// One raw `KeyDown` on the focused card. A watched key (Enter, Space or
    /// a modifier) is the card's; an auto-repeat neither charges nor
    /// cancels. A fresh press of Enter/Space on the focused Send control
    /// begins from zero; anywhere else in the card it cancels the card, as
    /// the focused default (Cancel) does. A fresh modifier press cancels the
    /// charge and starts nothing; `Ctrl+Enter` begins the charge wherever the
    /// focus is inside the card.
    pub(super) fn key_down(&self, event: &KeyEvent) {
        if self.spent.get() {
            return;
        }
        let role = role_of(&event.key);
        if role == KeyRole::Other || event.repeat {
            return;
        }
        match role {
            KeyRole::Modifier => self.release(),
            KeyRole::Enter => {
                if event.modifiers.ctrl || event.modifiers.cmd {
                    self.begin(HoldPath::CtrlEnter);
                } else if event.modifiers.shift || event.modifiers.alt {
                    // A shifted Enter is not the hold: it sits in the capture
                    // so the platform does not press the focused control.
                } else if self.focused.get() {
                    self.begin(HoldPath::SendEnter);
                } else {
                    cancel(&self.state, self.kind);
                }
            }
            KeyRole::Space => {
                if event.modifiers.ctrl
                    || event.modifiers.cmd
                    || event.modifiers.shift
                    || event.modifiers.alt
                {
                } else if self.focused.get() {
                    self.begin(HoldPath::SendSpace);
                } else {
                    cancel(&self.state, self.kind);
                }
            }
            KeyRole::Other => {}
        }
    }

    /// One raw `KeyUp` on the focused card: the release of a watched key
    /// ends the keyboard charge in progress. A pointer hold is the pointer's
    /// to end, so an unrelated release never breaks it.
    pub(super) fn key_up(&self, event: &KeyEvent) {
        if self.spent.get() || role_of(&event.key) == KeyRole::Other {
            return;
        }
        if self.path.get().is_some_and(HoldPath::is_keyboard) {
            self.release();
        }
    }

    /// The charge is full: authorize exactly once. The focused card heard
    /// every transition that could have ended the hold; nothing else is
    /// queried.
    fn complete(&self) {
        if self.spent.get() {
            return;
        }
        self.spent.set(true);
        self.path.set(None);
        self.charging.set(None);
        self.cancel_completion();
        self.cancel_steps();
        self.end_notice();
        self.heat.stop();
        self.heat.set(1.0);
        self.label.try_set(if motion::reduced_motion() {
            HoldLabel::StepThree
        } else {
            HoldLabel::Sent
        });
        if self.kind != ConsentKind::AgentEdit {
            self.state.notify_count_at(
                crate::state::StatusSurface::Review,
                crate::state::StatusKind::Success,
                format!("{} · ", S::Sent.text(self.language)),
                bytes_label(self.total.get()),
            );
        }
        if self.kind == ConsentKind::Revision {
            self.state.send_revision();
        } else if self.kind == ConsentKind::Translation {
            self.state.send_translation();
        } else if self.kind == ConsentKind::AgentEdit {
            self.state.send_agent_edit();
        } else {
            self.state.send_review();
        }
    }

    /// The drawn cooling of a released filament: the same exponential, sampled
    /// into one keyframe track from where the release left it, and one 100ms
    /// crossfade under reduced motion.
    fn cool(&self, from: f32) {
        self.heat.stop();
        if motion::reduced_motion() {
            self.heat
                .timing(0.0, motion::REDUCED_CROSSFADE_MS, motion::EASE_IN_OUT);
            return;
        }
        let frames: Vec<Keyframe> = (0..16)
            .map(|index| {
                let u = index as f32 / 15.0;
                Keyframe::at(u, cooled(from, u * motion::FILAMENT_COOL_MS)).ease(motion::LINEAR)
            })
            .collect();
        let mut timing = KeyframeTiming::new(motion::FILAMENT_COOL_MS);
        timing.easing = motion::LINEAR;
        self.heat.keyframes(frames, timing);
    }

    fn cancel_completion(&self) {
        if let Some(task) = self.completion.borrow_mut().take() {
            task.cancel();
        }
    }

    fn cancel_steps(&self) {
        for task in self.steps.borrow_mut().drain(..) {
            task.cancel();
        }
    }

    fn end_notice(&self) {
        if let Some(task) = self.notice.borrow_mut().take() {
            task.cancel();
        }
    }
}

impl FilamentGlow for AnimatedValue {
    fn filament_glow(&self) -> AnimatedNode {
        // The ramp resolves per appearance, so the filament follows the theme
        // without the card being rebuilt.
        let ramp: Vec<AdaptiveColor> = tokens::LIGHT
            .filament
            .iter()
            .zip(tokens::DARK.filament.iter())
            .map(|(light, dark)| AdaptiveColor::new(*light, *dark))
            .collect();
        self.interpolate_colors(&[0.0, 0.5, 1.0], &ramp)
    }
}
