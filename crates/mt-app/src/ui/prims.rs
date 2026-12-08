//! Owner lane: foundation.
//!
//! The small primitives every surface composes: ink text at the spec's
//! levels, quiet and primary actions, a text field, a hairline, emitter
//! plates and `kbd` hints.
//!
//! Two rules live here, because every surface must obey them and neither is
//! easy to check by eye:
//!
//! * Local actions never glow. [`quiet_action`] and [`primary_action`] step
//!   their ink and draw the designed focus ring; no colour in them comes from
//!   the heat scale.
//! * Only model output and outbound data emit. [`bloom`], [`halo`] and
//!   [`emitter_plate`] take a [`Heat`] and are the only ways to draw with the
//!   hot/ember colours.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use nsh_base::input;
use nsh_core::{
    Color, EventKind, EventPayload,
    element::effect,
    element::{
        Accessible, AdaptiveColor, AnimatedNode, ComponentBuilder, Element, Interactive,
        IntoListener, IntoReactive, ParentElement, Reactive, ReadSignal, SharedString, Signal,
        StyleRefinement, Styled, Text,
    },
    prelude::*,
};
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

use crate::ui::{
    motion::{self, HOVER_MS, Heat, PRESS_RELEASE_MS},
    tokens::{self, FONT_INPUT, FONT_SOURCE, FONT_UI, HAIRLINE, TYPE_UI, TYPE_UI_LINE},
};

/// The native window controls' area, in points: their height (`top`) and the
/// widths they take at the window's left and right edges. Zero while the
/// system title bar is shown; reading it subscribes.
pub fn caption_insets() -> Edges<Points> {
    let area = nsh_core::element::desktop::title_bar();
    if area == Edges::default() {
        // The host's own channel for the main window's area, the
        // environment's: the window's own report wins where there is one.
        nsh_core::element::desktop::main_window().title_bar()
    } else {
        area
    }
}

/// The same colour, fully opaque (a gradient stop, where the plate's opacity
/// carries the heat instead of the colour's alpha).
pub fn opaque(color: Color) -> Color {
    let (r, g, b, _) = color.to_f64();
    Color::rgba(
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
        0xff,
    )
}

pub(crate) const UI_TEXT_BOX_H: f32 = TYPE_UI_LINE - 2.0;

/// Body ink at the UI size and line height: your own text and the labels that
/// are not quiet.
pub fn ink(content: impl IntoReactive<SharedString>) -> impl IntoElement + Styled {
    text(content)
        .font_family(FONT_UI)
        .text_size(px(TYPE_UI))
        .line_height(px(TYPE_UI_LINE))
        .text_color(move || tokens::palette().ink)
}

/// Resting ink: quiet local actions and captions.
pub fn rest(content: impl IntoReactive<SharedString>) -> impl IntoElement + Styled {
    text(content)
        .font_family(FONT_UI)
        .text_size(px(TYPE_UI))
        .line_height(px(TYPE_UI_LINE))
        .text_color(move || tokens::palette().ink_rest)
}

/// Caption ink: the quietest text that must still be read (hints,
/// disclosures, secondary lines), at 4.5:1 or better on every ground.
pub fn faint(content: impl IntoReactive<SharedString>) -> impl IntoElement + Styled {
    text(content)
        .font_family(FONT_UI)
        .text_size(px(TYPE_UI))
        .line_height(px(TYPE_UI_LINE))
        .text_color(move || tokens::palette().ink_caption)
}

/// Source-mode ink: Martian Mono at 14/24, in the given colour.
pub fn source_ink(
    content: impl IntoReactive<SharedString>,
    color: impl IntoReactive<AdaptiveColor>,
) -> impl IntoElement {
    text(content)
        .font_family(FONT_SOURCE)
        .text_size(px(tokens::TYPE_SOURCE))
        .line_height(px(tokens::TYPE_SOURCE_LINE))
        .text_color(color)
}

pub(crate) fn script_text(
    content: impl IntoReactive<SharedString>,
    base_size: f32,
    base_weight: nsh_core::element::FontWeight,
    optics: tokens::CjkOptics,
) -> Text {
    if optics.is_unchanged() {
        return text(content);
    }
    let runs = content.into_reactive().map(|content| script_runs(&content));
    text("").child(each(
        move || runs.get(),
        |run: &ScriptRun| (run.index, run.is_cjk),
        move |run: ReadSignal<ScriptRun>, _| {
            let current = run.get();
            let span = text(move || run.get().text.clone())
                .text_size(px(optics.size(base_size, current.is_cjk)))
                .font_weight(optics.weight(base_weight, current.is_cjk));
            if current.is_cjk && optics.changes_weight() {
                // FONT_MODEL's Windows fallback starts with a fixed DengXian Light face.
                span.font_family(FONT_UI)
            } else {
                span
            }
        },
    ))
}

#[derive(Clone, PartialEq)]
struct ScriptRun {
    index: usize,
    is_cjk: bool,
    text: String,
}

fn script_runs(content: &str) -> Vec<ScriptRun> {
    let graphemes = content.graphemes(true);
    let mut previous = graphemes.clone().find_map(cjk_script).unwrap_or(false);
    let mut runs: Vec<ScriptRun> = Vec::new();
    for grapheme in graphemes {
        let is_cjk = cjk_script(grapheme).unwrap_or(previous);
        previous = is_cjk;
        match runs.last_mut() {
            Some(run) if run.is_cjk == is_cjk => run.text.push_str(grapheme),
            _ => runs.push(ScriptRun {
                index: runs.len(),
                is_cjk,
                text: grapheme.to_owned(),
            }),
        }
    }
    runs
}

fn cjk_script(grapheme: &str) -> Option<bool> {
    match grapheme.chars().next().map(|character| character.script()) {
        Some(
            Script::Bopomofo | Script::Han | Script::Hangul | Script::Hiragana | Script::Katakana,
        ) => Some(true),
        Some(Script::Common | Script::Inherited) | None => None,
        Some(_) => Some(false),
    }
}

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
        let ring = ring;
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
/// Win32 nsh 0.8.0 keyboard activation dispatches `Press`, not `PressDown` or `PressUp`.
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

/// A text field per spec: no plate of its own, a 1px hairline under it, ink
/// text at the UI size, and the field's ground transparent so the room shows
/// through.
pub fn text_field(
    test_id: &str,
    label: &'static str,
    value: impl IntoReactive<String>,
    placeholder: impl IntoReactive<String>,
    on_change: impl Fn(&str) + 'static,
    on_blur: impl Fn() + 'static,
) -> impl ParentElement {
    view()
        .flex_col()
        .child(
            input()
                .test_id(test_id)
                .label(SharedString::from(label))
                .value(value)
                .placeholder(placeholder)
                .font_family(FONT_INPUT)
                .text_size(px(TYPE_UI))
                // The field is one UI line box, its rule included; the
                // intrinsic height is the platform's.
                .h(px(TYPE_UI_LINE - HAIRLINE))
                .bg(Color::TRANSPARENT)
                .on_change(move |text: &str| on_change(text))
                .on_blur(on_blur)
                .w_full(),
        )
        .child(hairline())
}

/// The 1px 8% rule that is this direction's only divider.
pub fn hairline() -> impl IntoElement {
    view()
        .w_full()
        .h(px(HAIRLINE))
        .bg(move || tokens::palette().hairline)
}

/// A keyboard hint: `kbd`, Martian Mono 11px with a hairline around it.
pub fn kbd(key: &'static str) -> impl IntoElement {
    view()
        .px(px(tokens::SPACE_1))
        .border(px(HAIRLINE))
        .border_color(move || tokens::palette().ink_caption)
        .bg(Color::TRANSPARENT)
        .child(
            text(key)
                .font_family(FONT_SOURCE)
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(move || tokens::palette().ink),
        )
}

/// An emitter's plate. In light theme it is a plate brighter than the room
/// (`#FFFDF7` on `#F2F0EB`); in dark theme there is no plate — the under-bloom
/// is the light — so nothing is drawn.
pub fn emitter_plate(content: impl IntoElement) -> impl IntoElement {
    view()
        .bg(move || {
            let p = tokens::palette();
            if p.is_dark {
                Color::TRANSPARENT
            } else {
                p.emitter_plate
            }
        })
        .child(content)
}

/// The tight under-bloom under an emitter: a statically feathered plate whose
/// opacity follows the heat. Its geometry, its feathering and its blur never
/// change — only how strongly it shows.
///
/// (nsh binds a plate's colour, not a gradient's stops, so the plate is drawn
/// in the hot hue and the temperature reaches the eye through the glyphs and
/// through this plate's opacity.)
pub fn bloom(heat: Heat, height: f32) -> impl IntoElement {
    let alpha = heat.levels(0.0, BLOOM_EMBER, BLOOM_HOT);
    view()
        .h(px(height))
        .w_full()
        .bg_linear_to_b()
        .gradient_from(Color::TRANSPARENT)
        .gradient_via(move || opaque(tokens::palette().hot_bloom))
        .gradient_to(Color::TRANSPARENT)
        .bind_opacity(&alpha)
}

/// The faint halo plate, capped at 6% and 24px: only the single HOT item has
/// one.
pub fn halo(heat: Heat) -> impl IntoElement {
    let alpha = heat.levels(0.0, 0.0, HALO);
    view()
        .absolute()
        .inset(px(-tokens::SPACE_4))
        .bg_radial()
        .gradient_from(move || tokens::palette().halo)
        .gradient_to(Color::TRANSPARENT)
        .bind_opacity(&alpha)
}

/// The under-bloom's alphas at the two ends of the heat scale (the spec's 30%
/// hot, 18% ember).
const BLOOM_HOT: f32 = 0.30;
const BLOOM_EMBER: f32 = 0.18;
/// The halo's cap.
const HALO: f32 = 0.06;

/// An animated node interpolating `cold`..`hot` for a caller that mixes its
/// own scale.
pub fn heat_levels(heat: Heat, cold: f32, ember: f32, hot: f32) -> AnimatedNode {
    heat.levels(cold, ember, hot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::EngineConfig;
    use nsh_testing::{DragOptions, Headless};

    #[test]
    fn a_hovered_actions_label_steps_to_its_hover_ink() {
        use nsh_core::{
            platform::ColorScheme,
            tailwind::state::{FOCUSED, HOVERED},
        };

        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<Harness>().tokens(tokens::theme()));
        config.environment.color_scheme = ColorScheme::Light;
        config.environment.reduce_motion = true;
        let mut app = Headless::start(config).expect("start the harness");
        app.wait_for("id:harness-danger").expect("the harness");
        for (id, text, hovered, resting) in [
            (
                "harness-quiet",
                "Quiet",
                tokens::LIGHT.ink,
                tokens::LIGHT.ink_rest,
            ),
            (
                "harness-primary",
                "Primary",
                tokens::LIGHT.ink,
                tokens::LIGHT.ink,
            ),
            (
                "harness-danger",
                "Danger",
                tokens::LIGHT.danger,
                tokens::LIGHT.ink_rest,
            ),
        ] {
            let node = node_with(&app, id);
            app.engine().control().set_states(node, HOVERED);
            app.settle();
            let style = app
                .screen()
                .span_style(&format!("id:{id} >> text:/^{text}$/"))
                .expect("the hovered label");
            assert_eq!(style.color, hovered, "{id} hovers in its ink");
            assert!(style.decoration.underline, "{id} hovers underlined");
            app.engine().control().set_states(node, 0);
            app.settle();
            let style = app
                .screen()
                .span_style(&format!("id:{id} >> text:/^{text}$/"))
                .expect("the resting label");
            assert_eq!(style.color, resting, "{id} rests again");

            app.press_key("a").expect("keyboard modality");
            app.engine().control().set_states(node, FOCUSED);
            app.settle();
            let style = app
                .screen()
                .span_style(&format!("id:{id} >> text:/^{text}$/"))
                .expect("the focused label");
            assert_eq!(style.color, hovered, "{id} focuses in its ink");
            app.engine().control().set_states(node, 0);
            app.settle();
        }
    }

    #[test]
    fn script_runs_follow_primary_scripts_and_keep_graphemes_whole() {
        for (input, expected) in [
            ("A·B", vec![(false, "A·B")]),
            ("e\u{0305}", vec![(false, "e\u{0305}")]),
            ("中\u{05B0}", vec![(true, "中\u{05B0}")]),
            ("中文·中文", vec![(true, "中文·中文")]),
            ("中文, Latin", vec![(true, "中文, "), (false, "Latin")]),
            ("Latin, 中文", vec![(false, "Latin, "), (true, "中文")]),
            ("·中文", vec![(true, "·中文")]),
        ] {
            let runs = script_runs(input);
            assert_eq!(
                runs.iter()
                    .map(|run| (run.is_cjk, run.text.as_str()))
                    .collect::<Vec<_>>(),
                expected,
                "{input}"
            );
        }
    }

    /// One action of each option: a chosen one, a disabled one, one with its
    /// own accessible name, and one in the card frame.
    #[component]
    fn OptionsHarness() -> impl IntoElement {
        let chosen = signal(true);
        let disabled = signal(true);
        let ring = signal(true);
        view()
            .flex_col()
            .child(prims_action(
                "options-chosen",
                "Chosen",
                ActionTone::Quiet,
                ActionOptions {
                    chosen: Some(chosen.into_reactive()),
                    ..Default::default()
                },
                move || chosen.set(!chosen.get_untracked()),
            ))
            .child(prims_action(
                "options-disabled",
                "Disabled",
                ActionTone::Quiet,
                ActionOptions {
                    disabled: Some(disabled.into_reactive()),
                    ..Default::default()
                },
                move || disabled.set(false),
            ))
            .child(prims_action(
                "options-named",
                "Named",
                ActionTone::Quiet,
                ActionOptions {
                    name: Some(SharedString::from("Named action name").into_reactive()),
                    ..Default::default()
                },
                || {},
            ))
            .child(prims_action(
                "options-framed",
                "Framed",
                ActionTone::Full,
                ActionOptions {
                    framed: true,
                    ring: Some(ring.into_reactive()),
                    ..Default::default()
                },
                move || ring.set(!ring.get_untracked()),
            ))
    }

    fn prims_action(
        test_id: &str,
        label: &'static str,
        tone: ActionTone,
        options: ActionOptions,
        on_press: impl Fn() + 'static,
    ) -> impl Interactive + ParentElement {
        action(test_id, label, tone, options, on_press)
    }

    #[test]
    fn a_chosen_action_announces_and_draws_as_selected() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            OptionsHarness,
        >()))
        .expect("start the options harness");
        app.wait_for("id:options-chosen")
            .expect("the chosen action");
        let chosen = app
            .screen()
            .span_style("id:options-chosen >> text:/^Chosen$/")
            .expect("the chosen label")
            .color;
        assert!(
            [tokens::DARK.ink, tokens::LIGHT.ink].contains(&chosen),
            "a chosen action draws in full ink: {chosen:?}"
        );
        assert!(
            app.screen()
                .accessibility_state("id:options-chosen")
                .expect("the chosen state")
                .selected,
            "a chosen action announces its selected state"
        );
        app.press("id:options-chosen").expect("choose again");
        let resting = app
            .screen()
            .span_style("id:options-chosen >> text:/^Chosen$/")
            .expect("the resting label")
            .color;
        assert!(
            [tokens::DARK.ink_rest, tokens::LIGHT.ink_rest].contains(&resting),
            "an unchosen action rests: {resting:?}"
        );
        assert!(
            !app.screen()
                .accessibility_state("id:options-chosen")
                .expect("the unchosen state")
                .selected,
            "an unchosen action stops announcing selected"
        );
    }

    #[test]
    fn a_disabled_action_refuses_the_press() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            OptionsHarness,
        >()))
        .expect("start the options harness");
        app.wait_for("id:options-disabled")
            .expect("the disabled action");
        assert!(
            !app.screen()
                .enabled("id:options-disabled")
                .expect("the disabled state"),
            "the option starts disabled"
        );
        assert!(
            app.press("id:options-disabled").is_err(),
            "a disabled action takes no press"
        );
        assert!(
            !app.screen()
                .enabled("id:options-disabled")
                .expect("the disabled state"),
            "the refused press left it disabled"
        );
    }

    #[test]
    fn an_action_carries_its_own_accessible_name() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            OptionsHarness,
        >()))
        .expect("start the options harness");
        app.wait_for("id:options-named").expect("the named action");
        let node = node_with(&app, "options-named");
        assert_eq!(
            app.screen()
                .press_target("role:button[Named action name]")
                .expect("selector"),
            Some(node),
            "the accessible name differs from the visible label"
        );
    }

    /// One of each action, and a line that counts the presses they hear.
    #[component]
    fn Harness() -> impl IntoElement {
        let presses = signal(0u32);
        view()
            .flex_col()
            .child(quiet_action("harness-quiet", "Quiet", move || {
                presses.update(|n| *n += 1)
            }))
            .child(primary_action("harness-primary", "Primary", move || {
                presses.update(|n| *n += 1)
            }))
            .child(danger_action("harness-danger", "Danger", move || {
                presses.update(|n| *n += 1)
            }))
            .child(
                press_feedback(view())
                    .test_id("harness-row")
                    .on_press(move || presses.update(|n| *n += 1))
                    .child(rest("A row")),
            )
            .child(view().test_id("harness-presses").child(ink(move || {
                SharedString::from(format!("{} presses", presses.get()))
            })))
            .child(faint("A caption"))
    }

    /// A caption is text someone must read: it draws in caption ink, which
    /// reads at 4.5:1 on the room, not in the non-text faint ink.
    #[test]
    fn a_caption_reads_at_4_5_to_1() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Harness>()))
            .expect("start the harness");
        app.wait_for("text:A caption").expect("the caption");
        let color = app
            .screen()
            .span_style("text:A caption")
            .expect("the caption's style")
            .color;
        let palette = [&tokens::DARK, &tokens::LIGHT]
            .into_iter()
            .find(|p| p.ink_caption == color)
            .unwrap_or_else(|| panic!("the caption is {color:?}, not caption ink"));
        let room = nsh_core::Hsla::from(palette.room);
        let ratio = room.blend(nsh_core::Hsla::from(color)).contrast_ratio(room);
        assert!(ratio >= 4.5, "the caption is {ratio:.2}:1 on the room");
    }

    /// Every UI text primitive keeps 0.6.1's 18pt line: the box a caller pins
    /// is layout, not the type's own line height.
    #[test]
    fn every_text_primitive_declares_the_ui_line_height() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Harness>()))
            .expect("start the harness");
        app.wait_for("id:harness-presses").expect("the harness");
        for selector in ["text:A row", "text:0 presses", "text:A caption"] {
            assert_eq!(
                app.screen()
                    .span_style(selector)
                    .expect(selector)
                    .line_height,
                px(TYPE_UI_LINE),
                "{selector}"
            );
        }
    }

    /// The node carrying `test_id` on the headless screen.
    fn node_with(app: &Headless, test_id: &str) -> nsh_core::NodeId {
        let nodes: Vec<_> = app
            .screen()
            .layout_nodes()
            .into_iter()
            .filter(|node| node.test_id.as_deref() == Some(test_id))
            .collect();
        assert_eq!(nodes.len(), 1, "one view carries `{test_id}`");
        nodes[0].id
    }

    /// An action's test id names the pressable button itself — the element UI
    /// Automation exposes, so its AutomationId — not a plain view around it
    /// that no accessibility tree shows.
    #[test]
    fn an_actions_test_id_is_on_the_button_itself() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Harness>()))
            .expect("start the harness");
        app.wait_for("id:harness-presses").expect("the harness");
        for (id, name) in [("harness-quiet", "Quiet"), ("harness-primary", "Primary")] {
            let node = node_with(&app, id);
            assert_eq!(
                app.screen()
                    .press_target(&format!("id:{id}"))
                    .expect("selector"),
                Some(node),
                "`{id}` is the control a press goes to"
            );
            assert_eq!(
                app.screen()
                    .press_target(&format!("role:button[{name}]"))
                    .expect("selector"),
                Some(node),
                "`{id}` is the button named {name}"
            );
        }
        app.press("id:harness-quiet")
            .expect("press the quiet action");
        app.press("id:harness-primary")
            .expect("press the primary action");
        app.wait_for("text:2 presses").expect("both presses heard");
    }

    #[test]
    fn all_three_controls_show_the_pressed_plate_before_activation() {
        use nsh_core::geometry::point;

        for id in ["harness-quiet", "harness-primary", "harness-row"] {
            let mut app =
                Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Harness>()))
                    .expect("start");
            let selector = format!("id:{id}");
            app.wait_for(&selector).expect("control");
            assert_eq!(
                app.screen()
                    .view_style(&selector)
                    .unwrap()
                    .unwrap()
                    .background_color,
                None
            );
            app.drag_and_hold(&selector, point(px(0.0), px(0.0)), DragOptions::default())
                .expect("pointer down");
            // Headless sends the gesture, but the platform normally reports
            // the native active state separately.
            let node = node_with(&app, id);
            let engine = app.engine().control();
            engine.set_states(node, nsh_core::tailwind::state::PRESSED);
            app.settle();
            let color = app
                .screen()
                .view_style(&selector)
                .unwrap()
                .unwrap()
                .background_color;
            assert!(
                [&tokens::DARK, &tokens::LIGHT]
                    .iter()
                    .any(|palette| color == Some(palette.ink_at(0.16).0)),
                "{id} did not show the pressed plate: {color:?}"
            );
            app.wait_for("text:0 presses")
                .expect("press does not fire on down");
            engine.set_states(node, 0);
            app.drop_held().expect("pointer up");
            app.wait_for("text:1 presses")
                .expect("activated on release");
        }
    }

    #[test]
    fn a_theme_switch_does_not_transition_a_stationary_hover_plate() {
        use std::sync::{Arc, Mutex};

        use nsh_core::{MountItem, platform::ColorScheme};

        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<Harness>().tokens(tokens::theme()));
        config.environment.color_scheme = ColorScheme::Light;
        config.environment.reduce_motion = false;
        let mut app = Headless::start(config).expect("start the harness");
        app.wait_for("id:harness-quiet").expect("the quiet action");
        let control = node_with(&app, "harness-quiet");
        app.engine()
            .control()
            .set_states(control, nsh_core::tailwind::state::HOVERED);
        app.settle();
        assert_eq!(
            app.screen()
                .view_style("id:harness-quiet")
                .unwrap()
                .unwrap()
                .background_color,
            Some(tokens::LIGHT.ink_at(0.06).0),
            "the light hover plate is visible before the theme changes"
        );

        let updates = Arc::new(Mutex::new(Vec::new()));
        app.observe({
            let updates = updates.clone();
            move |_, batch| {
                for item in &batch.items {
                    if let MountItem::ViewStyle { id, style } = item
                        && *id == control
                    {
                        updates
                            .lock()
                            .expect("lock the test record")
                            .push((style.background_color, style.transition));
                    }
                }
            }
        });
        app.set_environment("system appearance becomes dark", |env| {
            env.color_scheme = ColorScheme::Dark;
        })
        .expect("report OS appearance");

        let first_dark_update = updates
            .lock()
            .expect("lock the test record")
            .iter()
            .find(|(background, _)| *background == tokens::DARK.ink_at(0.06))
            .copied()
            .unwrap_or_else(|| panic!("the hovered control never took the dark plate"));
        assert!(
            first_dark_update
                .1
                .is_none_or(|transition| transition.duration == 0.0),
            "the theme's hover plate applies without a transition: {first_dark_update:?}"
        );
    }

    #[test]
    fn a_theme_switch_uses_one_duration_for_the_label_and_its_plate() {
        use std::sync::{Arc, Mutex};

        use nsh_core::{MountItem, platform::ColorScheme};

        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<Harness>().tokens(tokens::theme()));
        config.environment.color_scheme = ColorScheme::Light;
        config.environment.reduce_motion = false;
        let mut app = Headless::start(config).expect("start the harness");
        app.wait_for("id:harness-quiet").expect("the quiet action");
        let control = node_with(&app, "harness-quiet");
        app.engine()
            .control()
            .set_states(control, nsh_core::tailwind::state::HOVERED);
        app.settle();
        let label = app
            .screen()
            .id("id:harness-quiet >> text:/^Quiet$/")
            .expect("the action's label");

        let updates = Arc::new(Mutex::new(Vec::<MountItem>::new()));
        app.observe({
            let updates = updates.clone();
            move |_, batch| {
                updates
                    .lock()
                    .expect("lock the test record")
                    .extend(batch.items.iter().cloned());
            }
        });
        app.set_environment("system appearance becomes dark", |env| {
            env.color_scheme = ColorScheme::Dark;
        })
        .expect("report OS appearance");

        let updates = updates.lock().expect("lock the test record");
        let plate = updates
            .iter()
            .find_map(|item| match item {
                MountItem::ViewStyle { id, style }
                    if *id == control && style.background_color == tokens::DARK.ink_at(0.06) =>
                {
                    Some(style.transition)
                }
                _ => None,
            })
            .expect("the hovered control took the dark plate");
        let label_transition = updates
            .iter()
            .find_map(|item| match item {
                MountItem::ViewStyle { id, style } if *id == label => Some(style.transition),
                _ => None,
            })
            .expect("the label took the theme's transition with its plate");
        assert!(
            plate.is_none_or(|transition| transition.duration == 0.0),
            "the plate snaps to the theme: {plate:?}"
        );
        assert!(
            label_transition.is_none_or(|transition| transition.duration == 0.0),
            "the label snaps with its plate: {label_transition:?}"
        );
    }

    #[test]
    fn press_down_does_not_transition_the_pressed_plate() {
        use std::sync::{Arc, Mutex};

        use nsh_core::MountItem;

        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Harness>()))
            .expect("start the harness");
        app.wait_for("id:harness-presses").expect("the harness");
        app.drag_and_hold(
            "id:harness-quiet",
            nsh_core::geometry::point(px(0.0), px(0.0)),
            DragOptions::default(),
        )
        .expect("pointer down");
        let node = node_with(&app, "harness-quiet");
        let engine = app.engine().control();
        let transitions = Arc::new(Mutex::new(Vec::new()));
        app.observe({
            let transitions = transitions.clone();
            move |_, batch| {
                for item in &batch.items {
                    if let MountItem::ViewStyle { id, style } = item
                        && *id == node
                    {
                        transitions
                            .lock()
                            .expect("lock the test record")
                            .push(style.transition);
                    }
                }
            }
        });
        engine.set_states(node, nsh_core::tailwind::state::PRESSED);
        app.settle();
        let transition = transitions
            .lock()
            .expect("lock the test record")
            .last()
            .copied()
            .unwrap_or_else(|| panic!("press-down emitted no style update"));
        assert_eq!(transition, None, "the pressed plate snaps on");
        app.wait_for("text:0 presses")
            .expect("press does not fire on down");
        engine.set_states(node, 0);
        app.drop_held().expect("pointer up");
        app.wait_for("text:1 presses")
            .expect("activated on release");
    }
}
