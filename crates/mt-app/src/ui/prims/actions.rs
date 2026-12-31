//! Local ambient-ink actions and pointer/keyboard press-feedback timing.
//!
//! Local actions never glow: [`quiet_action`], [`danger_action`], [`action`],
//! and [`primary_action`] step their ink and draw the designed focus ring
//! without touching the heat scale.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use nsh_core::{
    Color, EventKind, EventPayload,
    element::{
        Accessible, ComponentBuilder, Interactive, IntoListener, IntoReactive, ParentElement,
        Reactive, SharedString, Signal, StyleRefinement, Styled, effect,
    },
    prelude::*,
};

use super::UI_TEXT_BOX_H;
use crate::ui::{
    motion::{self, HOVER_MS, PRESS_RELEASE_MS},
    tokens::{self, FONT_UI, HAIRLINE, TYPE_UI, TYPE_UI_LINE},
};

/// The ink a flat action draws in. A local action never glows — it is lit by
/// ambient light only.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ActionTone {
    /// Resting ink that steps to full ink, underlined, on hover or keyboard
    /// focus.
    #[default]
    Quiet,
    /// Resting ink that steps to danger ink, underlined, on hover or keyboard
    /// focus.
    QuietDanger,
    /// Full ink that does not step (a card's control).
    Full,
    /// Danger ink that does not step (a card's destructive control).
    Danger,
}

/// The extra choices an action makes beyond its test id, label and press
/// handler. [`Default`] is the plain quiet action.
#[derive(Default)]
pub struct ActionOptions {
    /// The accessible name, when it differs from the visible label.
    pub name: Option<Reactive<SharedString>>,
    /// The chosen one of a mutually exclusive set: full ink, underline and
    /// the accessibility selected state.
    pub chosen: Option<Reactive<bool>>,
    /// Whether the control refuses presses; its label steps back while it
    /// holds.
    pub disabled: Option<Reactive<bool>>,
    /// The control a card's Tab ring lands on.
    pub reference: Option<ElementRef>,
    /// What runs when the control takes the keyboard focus.
    pub on_focus: Option<Rc<dyn Fn()>>,
    /// What runs when it loses it.
    pub on_blur: Option<Rc<dyn Fn()>>,
    /// Draw the card frame around the control: the fixed 164×36 box with the
    /// designed ring outside it.
    pub framed: bool,
    /// The card frame's ring follows it (no ring without it).
    pub ring: Option<Reactive<bool>>,
    /// The underline's distance below its text, when the tone's default does
    /// not fit the control.
    pub underline_offset: Option<f32>,
    /// The label's line box, when the tone's default line does not fit the
    /// control.
    pub line_height: Option<f32>,
}

/// A quiet local action: resting ink that steps to full ink with an underline
/// on hover, and a designed ring when it has the keyboard focus. It never
/// glows — local actions are lit by ambient light only.
///
/// `test_id` is required: every interactive control carries one.
pub fn quiet_action(
    test_id: &str,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl Interactive + ParentElement {
    action(
        test_id,
        label,
        ActionTone::Quiet,
        ActionOptions::default(),
        on_press,
    )
}

pub fn danger_action(
    test_id: &str,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl Interactive + ParentElement {
    action(
        test_id,
        label,
        ActionTone::QuietDanger,
        ActionOptions::default(),
        on_press,
    )
}

/// One flat action with every knob [`ActionOptions`] offers: the control, its
/// label and the card frame the guard's controls draw. Callers that need
/// none of them use [`quiet_action`], [`danger_action`] or
/// [`primary_action`].
pub fn action(
    test_id: &str,
    label: impl IntoReactive<SharedString>,
    tone: ActionTone,
    options: ActionOptions,
    on_press: impl Fn() + 'static,
) -> impl Interactive + ParentElement {
    let ActionOptions {
        name,
        chosen,
        disabled,
        reference,
        on_focus,
        on_blur,
        framed,
        ring,
        underline_offset,
        line_height,
    } = options;
    let duration = press_color_duration();
    let label = label.into_reactive();
    // The name the accessibility tree announces: its own, or the visible
    // label.
    let accessible = name.unwrap_or_else(|| label.clone()).map(Some);
    let ink = {
        let chosen = chosen.clone();
        move || match tone {
            ActionTone::Quiet if chosen.as_ref().is_some_and(Reactive::get) => {
                tokens::palette().ink
            }
            ActionTone::Quiet => tokens::palette().ink_rest,
            ActionTone::QuietDanger if chosen.as_ref().is_some_and(Reactive::get) => {
                tokens::palette().danger
            }
            ActionTone::QuietDanger => tokens::palette().ink_rest,
            ActionTone::Full => tokens::palette().ink,
            ActionTone::Danger => tokens::palette().danger,
        }
    };
    let mut control = press_target(test_id, accessible, duration)
        .px(px(2.0))
        .py(px(4.0))
        .group();
    if framed {
        control = control
            .w_full()
            .h_full()
            .flex_col()
            .items_center()
            .justify_center();
    }
    if let Some(disabled) = disabled {
        control = control
            .disabled(move || disabled.get())
            .disabled_style(|style| style.opacity(0.45));
    }
    if let Some(chosen) = chosen {
        control = control
            .accessibility_state(move || AccessibilityState {
                selected: chosen.get(),
                ..AccessibilityState::default()
            })
            .selected_style(|| {
                StyleRefinement::default()
                    .text_color(tokens::palette().ink)
                    .underline()
                    .text_decoration_color(tokens::palette().ink)
                    .text_decoration_thickness(px(tokens::SELECTION_UNDERLINE))
            });
    }
    if let Some(reference) = reference {
        control = control.element_ref(&reference);
    }
    if let Some(on_focus) = on_focus {
        control = control.on_focus(move || on_focus());
    }
    if let Some(on_blur) = on_blur {
        control = control.on_blur(move || on_blur());
    }
    control = control.on_press(on_press);
    let mut text = motion::ease_out(
        text(label)
            .font_family(FONT_UI)
            .text_size(px(TYPE_UI))
            .line_height(px(line_height.unwrap_or(TYPE_UI_LINE)))
            .h(px(UI_TEXT_BOX_H))
            .text_color(ink)
            .transition_colors()
            .duration(move || duration.get()),
    );
    if let Some(offset) = underline_offset {
        text = text.underline_offset(px(offset));
    }
    if matches!(tone, ActionTone::Quiet | ActionTone::QuietDanger) {
        // A deferred read: the theme the action sits in, at the moment the
        // hover draws, never at build time.
        let hover = move || match tone {
            ActionTone::QuietDanger => tokens::palette().danger,
            _ => tokens::palette().ink,
        };
        text = text
            .group_hover(move |s| s.text_color(hover).underline())
            .group_focus_visible(move |s| s.text_color(hover).underline());
    }
    let control = control.child(text);
    if framed {
        view()
            .p(px(tokens::FOCUS_RING_OFFSET))
            .border(px(tokens::FOCUS_RING))
            .border_color(move || {
                if ring.as_ref().is_some_and(Reactive::get) {
                    tokens::palette().ink
                } else {
                    Color::TRANSPARENT
                }
            })
            .child(
                view()
                    .w(px(tokens::CONSENT_BUTTON_W))
                    .h(px(tokens::CONSENT_BUTTON_H))
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .bg(Color::TRANSPARENT)
                    .border(px(HAIRLINE))
                    .border_color(move || {
                        if tone == ActionTone::Danger {
                            tokens::palette().hairline
                        } else {
                            tokens::palette().ink_caption
                        }
                    })
                    .child(control),
            )
    } else {
        control
    }
}

/// The state's one next action: full ink, a designed ring, and no heat (it is
/// your action, not the model's).
pub fn primary_action(
    test_id: &str,
    label: impl Into<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl Interactive + ParentElement {
    let duration = press_color_duration();
    let label: SharedString = label.into();
    press_target(test_id, label.clone(), duration)
        .px(px(tokens::SPACE_3))
        .py(px(tokens::SPACE_2))
        .border(px(HAIRLINE))
        .border_color(move || tokens::palette().ink_caption)
        .hover(|s| s.border_color(|| tokens::palette().ink))
        .focus_visible(|s| s.border_color(|| tokens::palette().ink))
        .group()
        .on_press(on_press)
        .child(
            motion::ease_out(
                text(label)
                    .font_family(FONT_UI)
                    .text_size(px(TYPE_UI))
                    .line_height(px(TYPE_UI_LINE))
                    .text_color(move || tokens::palette().ink)
                    .transition_colors()
                    .duration(move || duration.get()),
            )
            .group_hover(|s| s.text_color(|| tokens::palette().ink).underline())
            .group_focus_visible(|s| s.text_color(|| tokens::palette().ink).underline()),
        )
}

/// The control both actions are: a plain view that is the button itself, so
/// its test id — UI Automation's AutomationId — names the element a press
/// reaches and screen readers announce, rather than a view around it.
fn press_target(
    test_id: &str,
    name: impl IntoReactive<Option<SharedString>>,
    duration: Signal<f32>,
) -> View {
    press_feedback_with_duration(view(), duration)
        .test_id(test_id)
        .role(AccessibilityRole::Button)
        .optional_label(name)
        // A control is never a drag handle: inside a `window_drag` region (the
        // title row) the innermost view decides, and a press here must reach
        // the control.
        .window_drag(false)
        .cursor_pointer()
        .bg(Color::TRANSPARENT)
        .rounded(px(0.0))
}

/// Pointer press-down snaps the plate; release eases ink over [`PRESS_RELEASE_MS`].
/// Win32 nsh 0.12.0 keyboard activation dispatches `Press`, not `PressDown` or `PressUp`.
pub(crate) fn press_feedback<T: PressControl<Kind>, Kind>(control: T) -> T {
    press_feedback_with_duration(control, press_color_duration())
}

/// One control's colour-transition timing: [`HOVER_MS`], [`PRESS_RELEASE_MS`]
/// around a press, and `0` on the frame a theme switch lands, so a stationary
/// hovered plate, border or label snaps to the new palette instead of
/// crossfading (the "theme switches stay instant" rule). The control's label
/// shares the same signal, so ink and plate always move together.
pub(crate) fn press_color_duration() -> Signal<f32> {
    let duration = signal(HOVER_MS);
    let appearance = Cell::new(None::<bool>);
    effect(move || {
        let is_dark = tokens::palette().is_dark;
        if appearance
            .replace(Some(is_dark))
            .is_some_and(|appearance| appearance != is_dark)
        {
            duration.set(0.0);
        }
    });
    duration
}

/// The timing of a label whose colour follows both the pointer and state that
/// must stay instant: [`HOVER_MS`] for the pointer, `0` on the frame the
/// value `state` reports changes (a keyboard highlight, the active row) or the
/// theme switches, so stepping a list never crossfades. Only the rows whose
/// own value changed pay for it. The control around the label restores
/// [`HOVER_MS`] on pointer enter and leave through
/// [`press_feedback_with_duration`].
pub(crate) fn hover_duration<T: PartialEq + 'static>(
    state: impl Fn() -> T + 'static,
) -> Signal<f32> {
    let duration = signal(HOVER_MS);
    let previous = RefCell::new(None::<(T, bool)>);
    effect(move || {
        let key = (state(), tokens::palette().is_dark);
        let recorded = previous.borrow();
        // The first run only records the state, so a control starts on the
        // hover token rather than snapping its first pointer step.
        let first = recorded.is_none();
        let changed = recorded.as_ref().is_some_and(|before| before != &key);
        drop(recorded);
        if first || changed {
            *previous.borrow_mut() = Some(key);
        }
        if changed {
            duration.set(0.0);
        }
    });
    duration
}

pub(crate) fn press_feedback_with_duration<T: PressControl<Kind>, Kind>(
    control: T,
    duration: Signal<f32>,
) -> T {
    let pressed = signal(false);
    motion::ease_out(control.transition_colors().duration(move || duration.get()))
        .feedback_on(EventKind::MouseEnter, move |_| {
            if !pressed.get() {
                duration.set(HOVER_MS);
            }
        })
        .feedback_on(EventKind::MouseLeave, move |_| {
            if !pressed.get() {
                duration.set(HOVER_MS);
            }
        })
        .feedback_on(EventKind::PressDown, move |_| {
            pressed.set(true);
            duration.set(PRESS_RELEASE_MS);
        })
        .feedback_on(EventKind::PressUp, move |_| {
            pressed.set(false);
            duration.set(PRESS_RELEASE_MS);
        })
        .feedback_styles()
}

fn hover_plate(style: StyleRefinement) -> StyleRefinement {
    style.bg(move || tokens::palette().ink_at(0.06))
}

fn pressed_plate(style: StyleRefinement) -> StyleRefinement {
    style
        .transition_none()
        .bg(move || tokens::palette().ink_at(0.16))
}

// nsh gives views and component roots separate builder traits. The adapters
// keep the feedback and its timing identical without replacing native widgets.
pub(crate) enum DirectControl {}
pub(crate) enum ComponentControl {}

pub(crate) trait PressControl<Kind>: Styled {
    fn feedback_styles(self) -> Self;
    fn feedback_on(self, event: EventKind, listener: impl Fn(&EventPayload) + 'static) -> Self;
}

impl<T: Interactive + Styled> PressControl<DirectControl> for T {
    fn feedback_styles(self) -> Self {
        self.hover(hover_plate).active(pressed_plate)
    }

    fn feedback_on(self, event: EventKind, listener: impl Fn(&EventPayload) + 'static) -> Self {
        self.on(event, listener)
    }
}

impl<T: ComponentBuilder + Styled> PressControl<ComponentControl> for T {
    fn feedback_styles(self) -> Self {
        self.hover(hover_plate).active(pressed_plate)
    }

    fn feedback_on(self, event: EventKind, listener: impl Fn(&EventPayload) + 'static) -> Self {
        self.__listen(event, listener.into_listener())
    }
}
