//! Local ambient-ink actions and pointer/keyboard press-feedback timing.
//!
//! Local actions never glow: [`quiet_action`] and [`action`] step their ink
//! and draw the designed focus ring without touching the heat scale.

use std::cell::Cell;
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
    tokens::{self, FONT_UI, TYPE_UI, TYPE_UI_LINE},
};

/// The extra choices an action makes beyond its test id, label and press
/// handler. [`Default`] is the plain quiet action.
#[derive(Default)]
pub struct ActionOptions {
    /// Whether the control refuses presses; its label steps back while it
    /// holds.
    pub disabled: Option<Reactive<bool>>,
    /// The control a card's Tab ring lands on.
    pub reference: Option<ElementRef>,
    /// What runs when the control takes the keyboard focus.
    pub on_focus: Option<Rc<dyn Fn()>>,
    /// What runs when it loses it.
    pub on_blur: Option<Rc<dyn Fn()>>,
    /// The underline's distance below its text, when the default does not fit
    /// the control.
    pub underline_offset: Option<f32>,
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
    action(test_id, label, ActionOptions::default(), on_press)
}

/// [`quiet_action`] with every knob [`ActionOptions`] offers.
pub fn action(
    test_id: &str,
    label: impl IntoReactive<SharedString>,
    options: ActionOptions,
    on_press: impl Fn() + 'static,
) -> impl Interactive + ParentElement {
    let ActionOptions {
        disabled,
        reference,
        on_focus,
        on_blur,
        underline_offset,
    } = options;
    let duration = press_color_duration();
    let label = label.into_reactive();
    let mut control = press_target(test_id, label.clone().map(Some), duration)
        .px(px(2.0))
        .py(px(4.0))
        .group();
    if let Some(disabled) = disabled {
        control = control
            .disabled(move || disabled.get())
            .disabled_style(|style| style.opacity(0.45));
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
            .line_height(px(TYPE_UI_LINE))
            .h(px(UI_TEXT_BOX_H))
            .text_color(move || tokens::palette().ink_rest)
            .transition_colors()
            .duration(move || duration.get()),
    );
    if let Some(offset) = underline_offset {
        text = text.underline_offset(px(offset));
    }
    // A deferred read: the theme the action sits in, at the moment the hover
    // draws, never at build time.
    let hover = || tokens::palette().ink;
    text = text
        .group_hover(move |s| s.text_color(hover).underline())
        .group_focus_visible(move |s| s.text_color(hover).underline());
    control.child(text)
}

/// The control an action is: a plain view that is the button itself, so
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
