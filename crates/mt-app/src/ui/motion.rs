//! Owner lane: foundation.
//!
//! The Afterglow motion tokens, and [`Heat`]: one emitter's temperature,
//! rising to HOT and cooling to ember on the spec's curve.
//!
//! See [Goal 16](../../../../docs/goals/16-crisp-afterglow-motion.md) for the motion frequency map.

use std::{cell::Cell, sync::OnceLock};

use nsh_core::{
    Color, LayoutCurve, LayoutTransition,
    element::{
        AdaptiveColor, AnimatedNode, AnimatedValue, Easing, Element, Keyframe, KeyframeTiming,
        Signal, Spawned, Styled, animated_value, computed, effect, reduce_motion, sample_easing,
        signal, spawn,
    },
};

/// Ignite: how long an emitter takes to reach HOT.
pub const IGNITE_MS: f32 = 90.0;
/// The cooling time constant: `e^(-t/420ms)`.
pub const COOL_TAU_MS: f32 = 420.0;
/// How long the cooling is drawn out: three time constants, where the curve
/// reads as settled (the prototype's 1260ms).
pub const COOL_MS: f32 = 3.0 * COOL_TAU_MS;
/// The afterimage: how long stale emission takes to drain to neutral.
pub const AFTERIMAGE_MS: f32 = 1200.0;
/// Model output that has cooled sits at this level of the heat scale.
pub const EMBER: f32 = 0.18;
/// The filament's charge (hold to send), linear from dull red to white.
pub const FILAMENT_CHARGE_MS: f32 = 900.0;
/// Its release: decay toward dull, tau 250ms.
pub const FILAMENT_RELEASE_TAU_MS: f32 = 250.0;
pub const FILAMENT_COOL_MS: f32 = 3.0 * FILAMENT_RELEASE_TAU_MS;
/// A pip lighting, a leaving row's flash.
pub const FLASH_MS: f32 = 120.0;
pub const EXTINGUISH_MS: f32 = 120.0;
pub const HEAT_TICK_MS: u64 = 33;
// Poll after the heat settles because mounted decorations keep resolved colors.
pub const HEAT_WATCH_MS: u64 = 250;
pub const OUTBOUND_DECAY_MS: f32 = 250.0;
/// A local action's hover ink step (never warmth).
pub const HOVER_MS: f32 = 100.0;
/// The WebView's "Preparing preview…" delay: a navigation that finishes
/// sooner never says it loaded, so a fast keystroke repaint says nothing.
pub const LOAD_LABEL_DELAY_MS: u64 = 100;
/// How often the CJK companion font's download line reports its progress.
pub const PROGRESS_TICK_MS: u64 = 150;
const EASE_OUT_POINTS: (f32, f32, f32, f32) = (0.23, 1.0, 0.32, 1.0);
pub const EASE_OUT: Easing = {
    let (x1, y1, x2, y2) = EASE_OUT_POINTS;
    Easing::Bezier(x1, y1, x2, y2)
};
pub const EASE_IN_OUT: Easing = Easing::EaseInOut;
pub const LINEAR: Easing = Easing::Linear;
pub const ENTER_MS: f32 = 200.0;
pub const EXIT_MS: f32 = 150.0;
pub const MENU_ENTER_MS: f32 = 125.0;
pub const MENU_EXIT_MS: f32 = 90.0;
pub const PRESS_RELEASE_MS: f32 = 120.0;
pub const SCALE_FLOOR: f32 = 0.96;
pub const MENU_SCALE: f32 = 0.97;
pub const CARD_RISE_PX: f32 = 4.0;
pub const CARD_RISE_MS: f32 = ENTER_MS;
pub const STATUS_HOLD_MS: u64 = 3000;
pub const CONSENT_NOTICE_MS: u64 = 1500;
/// The Tier 2 undo hold: a destructive local action takes effect at once and
/// commits after this long unless its status-line `Undo` is pressed first.
pub const UNDO_HOLD_MS: u64 = 5000;
pub const RAIL_WIDEN_MS: f32 = 160.0;
pub const CAMERA_MS: f32 = 360.0;
pub const CAMERA_TICK: std::time::Duration = std::time::Duration::from_micros(16_667);
/// Maximum opacity or heat fade under reduced motion.
pub const REDUCED_CROSSFADE_MS: f32 = 100.0;

pub fn ease_out_layout(ms: f32) -> LayoutTransition {
    let (x1, y1, x2, y2) = EASE_OUT_POINTS;
    LayoutTransition::new(LayoutCurve::bezier(x1, y1, x2, y2), ms)
}

pub fn ease_out<T: Styled>(control: T) -> T {
    let (x1, y1, x2, y2) = EASE_OUT_POINTS;
    control.ease_bezier(x1, y1, x2, y2)
}

/// Keep the drawing and its animation values alive until its fade ends.
/// The caller gates interaction on logical openness, not on visibility.
#[derive(Clone, Copy)]
pub(super) struct Presence {
    pub visible: Signal<bool>,
    pub opacity: AnimatedValue,
}

impl Presence {
    pub fn new(open: impl Fn() -> bool + 'static) -> Self {
        Self::with_initial(open, false)
    }

    pub fn with_initial(open: impl Fn() -> bool + 'static, snap_on_mount: bool) -> Self {
        let open = computed(open);
        let visible = signal(false);
        let opacity = animated_value(0.0);
        let previous = Cell::new(None);
        let hide = Cell::new(None::<Spawned<()>>);
        effect(move || {
            let open = open.get();
            let reduced = reduced_motion();
            let before = previous.replace(Some((open, reduced)));
            if before == Some((open, reduced)) {
                return;
            }
            hide.set(None);
            if before.is_none() && snap_on_mount && open {
                opacity.set(1.0);
                visible.set(true);
            } else if open {
                visible.set(true);
                let ms = if reduced {
                    REDUCED_CROSSFADE_MS
                } else {
                    ENTER_MS
                };
                opacity.timing(1.0, ms, EASE_OUT);
            } else if reduced {
                opacity.set(0.0);
                visible.set(false);
            } else if visible.get_untracked() {
                let end = opacity.timing(0.0, EXIT_MS, EASE_OUT);
                hide.set(Some(spawn(async move {
                    if end.await {
                        visible.set(false);
                    }
                })));
            }
        });
        Self { visible, opacity }
    }
}

/// Run the card's rise/scale inside its retained owner. An exit freezes the
/// two transforms, so a new entrance can continue from the displayed frame.
pub(super) fn card_geometry<T: Element>(card: T, open: impl Fn() -> bool + 'static) -> T {
    let rise = animated_value(CARD_RISE_PX);
    let scale = animated_value(SCALE_FLOOR);
    effect(move || {
        let open = open();
        if reduced_motion() {
            rise.set(0.0);
            scale.set(1.0);
        } else if open {
            rise.timing(0.0, CARD_RISE_MS, EASE_OUT);
            scale.timing(1.0, ENTER_MS, EASE_OUT);
        } else {
            rise.stop();
            scale.stop();
        }
    });
    if reduced_motion() {
        card
    } else {
        card.bind_scale(&scale).bind_translate_y(&rise)
    }
}

/// The cooling curve `1 - e^(-t/420ms)`, normalised to reach exactly 1 at the
/// last of 16 evenly spaced stops, so it can be played as keyframes: index `i`
/// is the fraction cooled at `i/15` of the animation.
pub const COOL_STOPS: [f32; 16] = [
    0.0000, 0.1908, 0.3470, 0.4748, 0.5795, 0.6652, 0.7354, 0.7929, 0.8399, 0.8784, 0.9100, 0.9358,
    0.9569, 0.9742, 0.9884, 1.0000,
];

/// The camera's curve: 360ms of `cubic-bezier(0.22, 1, 0.36, 1)`.
pub fn camera_easing() -> Easing {
    Easing::Bezier(0.22, 1.0, 0.36, 1.0)
}

/// How far the camera has travelled `elapsed_ms` into its glide: 0 at the
/// start, 1 from [`CAMERA_MS`] on, along [`camera_easing`].
///
/// The column's scroll offset is not a style an [`AnimatedValue`] can drive,
/// so the camera steps it itself; the curve is nsh's own, sampled once a
/// millisecond and read between samples.
pub fn camera_progress(elapsed_ms: f32) -> f32 {
    static CURVE: OnceLock<Vec<f32>> = OnceLock::new();
    let curve = CURVE.get_or_init(|| sample_easing(camera_easing(), CAMERA_MS as usize + 1));
    let at = elapsed_ms.clamp(0.0, CAMERA_MS);
    let index = at.floor() as usize;
    let next = (index + 1).min(curve.len() - 1);
    let fraction = at - index as f32;
    curve[index] + (curve[next] - curve[index]) * fraction
}

/// Whether the system asks for reduced motion. Reading it subscribes.
pub fn reduced_motion() -> bool {
    reduce_motion()
}

/// The heat of an emitter that has just ignited: [`IGNITE_MS`] of rise, then
/// cooling on the sampled curve to [`EMBER`], as one keyframe track.
fn ignition_frames() -> Vec<Keyframe> {
    let rise = IGNITE_MS / (IGNITE_MS + COOL_MS);
    let mut frames = Vec::with_capacity(COOL_STOPS.len() + 2);
    frames.push(Keyframe::at(0.0, 0.0).ease(Easing::Linear));
    for (i, cooled) in COOL_STOPS.iter().enumerate() {
        let u = i as f32 / (COOL_STOPS.len() - 1) as f32;
        let offset = if i == 0 {
            // The top of the rise is where the cooling starts.
            rise
        } else {
            rise + (1.0 - rise) * u
        };
        let heat = 1.0 - (1.0 - EMBER) * cooled;
        frames.push(Keyframe::at(offset, heat).ease(Easing::Linear));
    }
    frames
}

/// The cooling alone, for an emitter that is already lit.
fn cooling_frames() -> Vec<Keyframe> {
    COOL_STOPS
        .iter()
        .enumerate()
        .map(|(i, cooled)| {
            let u = i as f32 / (COOL_STOPS.len() - 1) as f32;
            Keyframe::at(u, 1.0 - (1.0 - EMBER) * cooled).ease(Easing::Linear)
        })
        .collect()
}

/// One emitter's temperature: `0` not emitting, [`EMBER`] model output that
/// has cooled, `1.0` the one HOT item.
///
/// Everything a surface draws for an emitter is an interpolation of this one
/// number — glyph colour, under-bloom, halo, the rail's mark — through
/// [`Heat::glyph`], [`Heat::plate`] and [`Heat::levels`], so an item cannot be
/// hot in one place and cool in another. The bindings read the value
/// reactively: a view that binds them repaints as the heat moves.
///
/// The value lives under the owner that made it (the component) and goes with
/// it.
#[derive(Clone, Copy, Debug)]
pub struct Heat(AnimatedValue);

impl Heat {
    /// An emitter at rest, not emitting: its glyphs are the caller's ink.
    pub fn cold() -> Self {
        Heat(animated_value(0.0))
    }

    /// An emitter holding cooled model output ([`EMBER`]).
    pub fn ember() -> Self {
        Heat(animated_value(EMBER))
    }

    /// The value itself, for a binding no helper covers.
    pub fn value(&self) -> AnimatedValue {
        self.0
    }

    /// Ignite over [`IGNITE_MS`] and cool to [`EMBER`] over [`COOL_MS`].
    /// Reduced motion crossfades directly to [`EMBER`] over [`REDUCED_CROSSFADE_MS`].
    pub fn ignite(&self) {
        self.0.stop();
        if reduced_motion() {
            self.0
                .timing(EMBER, REDUCED_CROSSFADE_MS, Easing::EaseInOut);
            return;
        }
        // `KeyframeTiming` is `#[non_exhaustive]`: built from its defaults.
        let mut timing = KeyframeTiming::new(IGNITE_MS + COOL_MS);
        timing.easing = Easing::Linear;
        self.0.keyframes(ignition_frames(), timing);
    }

    /// Cool from wherever it is, on the same curve: the item that was hot when
    /// a new one ignites.
    pub fn cool(&self) {
        self.0.stop();
        if reduced_motion() {
            self.0
                .timing(EMBER, REDUCED_CROSSFADE_MS, Easing::EaseInOut);
            return;
        }
        let mut timing = KeyframeTiming::new(COOL_MS);
        timing.easing = Easing::Linear;
        self.0.keyframes(cooling_frames(), timing);
    }

    /// The settled ember level at once: a state shown as if it had already
    /// cooled (a restored review, a screenshot).
    pub fn settle(&self) {
        self.0.stop();
        self.0.set(EMBER);
    }

    /// Extinguish: to nothing in 120ms, ease-in (an accepted proposal, a
    /// dismissed card).
    pub fn extinguish(&self) {
        self.0.stop();
        let ms = if reduced_motion() {
            REDUCED_CROSSFADE_MS
        } else {
            EXTINGUISH_MS
        };
        self.0.timing(0.0, ms, Easing::EaseIn);
    }

    /// The temperature alone, 1 HOT to 0 ember, for a caller that mixes its
    /// own colours.
    pub fn temperature(&self) -> AnimatedNode {
        self.0.interpolate(&[EMBER, 1.0], &[0.0, 1.0])
    }

    /// A glyph colour that follows the heat: `cold` when nothing is emitting,
    /// `ember` when the model's output has cooled, `hot` for the one current
    /// item.
    pub fn glyph(
        &self,
        cold: impl Into<AdaptiveColor>,
        ember: impl Into<AdaptiveColor>,
        hot: impl Into<AdaptiveColor>,
    ) -> AnimatedNode {
        self.0.interpolate_colors::<AdaptiveColor>(
            &[0.0, EMBER, 1.0],
            &[cold.into(), ember.into(), hot.into()],
        )
    }

    /// A plate's colour that follows the heat (an under-bloom, a tick, an
    /// added-word ground). The colours carry their own alpha, so a bloom's
    /// opacity moves with its temperature and its geometry never changes.
    pub fn plate(&self, cold: Color, ember: Color, hot: Color) -> AnimatedNode {
        self.glyph(cold, ember, hot)
    }

    /// A number that follows the heat between three levels: a bloom's
    /// thickness, a halo's opacity, a filament's width.
    pub fn levels(&self, cold: f32, ember: f32, hot: f32) -> AnimatedNode {
        self.0.interpolate(&[0.0, EMBER, 1.0], &[cold, ember, hot])
    }
}

impl Default for Heat {
    fn default() -> Self {
        Heat::ember()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One concrete duration or curve in a UI source file: motion.rs owns the
    /// tokens, so a literal at the call site is what this guard catches.
    fn motion_offenses(source: &str) -> Vec<String> {
        use syn::parse::Parser;
        use syn::visit::Visit;

        struct Scan(Vec<String>);
        impl<'ast> Visit<'ast> for Scan {
            fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
                if call.method == "duration" && call.args.first().is_some_and(starts_with_number) {
                    self.0
                        .push("a `duration` call with a literal argument".to_owned());
                }
                syn::visit::visit_expr_method_call(self, call);
            }
            fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
                if let syn::Expr::Path(callee) = &*call.func
                    && is_bezier(&callee.path)
                {
                    self.0
                        .push("an `Easing::Bezier` curve built from literals".to_owned());
                }
                syn::visit::visit_expr_call(self, call);
            }
            fn visit_macro(&mut self, mac: &'ast syn::Macro) {
                // A payload that parses as expressions is visited; a
                // `macro_rules!` body, an attribute's token stream and a macro
                // DSL that does not are out of reach.
                if let Ok(expression) = syn::parse_str::<syn::Expr>(&format!("[{}]", mac.tokens)) {
                    self.visit_expr(&expression);
                } else if let Ok(expressions) =
                    syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated
                        .parse2(mac.tokens.clone())
                {
                    for expression in &expressions {
                        self.visit_expr(expression);
                    }
                }
                syn::visit::visit_macro(self, mac);
            }
        }

        /// A number written out at the start of the expression, through
        /// parentheses, a leading minus, a cast, a leftmost operand or a
        /// receiver, as the text scan it replaces read a leading digit.
        fn starts_with_number(expr: &syn::Expr) -> bool {
            match expr {
                syn::Expr::Lit(lit) => matches!(lit.lit, syn::Lit::Int(_) | syn::Lit::Float(_)),
                syn::Expr::Paren(paren) => starts_with_number(&paren.expr),
                syn::Expr::Group(group) => starts_with_number(&group.expr),
                syn::Expr::Unary(unary) => {
                    matches!(unary.op, syn::UnOp::Neg(_)) && starts_with_number(&unary.expr)
                }
                syn::Expr::Binary(binary) => starts_with_number(&binary.left),
                syn::Expr::Cast(cast) => starts_with_number(&cast.expr),
                syn::Expr::MethodCall(call) => starts_with_number(&call.receiver),
                syn::Expr::Field(field) => starts_with_number(&field.base),
                _ => false,
            }
        }

        /// The `Easing::Bezier` constructor, however its path is qualified.
        fn is_bezier(path: &syn::Path) -> bool {
            let mut tail = path.segments.iter().rev();
            matches!(
                (tail.next(), tail.next()),
                (Some(bezier), Some(easing))
                    if bezier.ident == "Bezier" && easing.ident == "Easing"
            )
        }

        let file = syn::parse_file(source).expect("the UI source parses");
        let mut scan = Scan(Vec::new());
        scan.visit_file(&file);
        scan.0
    }

    /// The UI's durations and curves come from motion.rs's tokens, not from
    /// literals at the call sites. The scan reads expressions, not spelling: a
    /// comment or a string with the same words is not a call.
    #[test]
    fn ui_durations_and_beziers_are_tokenized() {
        fn scan(dir: &std::path::Path, offenses: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    scan(&path, offenses);
                } else if path.file_name().unwrap() != "motion.rs"
                    && path.extension().is_some_and(|ext| ext == "rs")
                {
                    let source = std::fs::read_to_string(&path).unwrap();
                    for offense in motion_offenses(&source) {
                        offenses.push(format!("{offense} in {}", path.display()));
                    }
                }
            }
        }

        let mut offenses = Vec::new();
        scan(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui"),
            &mut offenses,
        );
        assert!(
            offenses.is_empty(),
            "move the durations and curves in these files to motion.rs: {offenses:#?}"
        );
    }

    /// The scan's own control: it must see a call however it is spaced, and
    /// must not see a comment or a string that only reads like one.
    #[test]
    fn the_motion_scan_reads_tokens_not_spelling() {
        let comment = "// .duration(300.0) Easing::Bezier(0.2, 1.0, 0.3, 1.0)\nfn f() {}\n";
        let string = "fn f() { let _ = \".duration(300.0)\"; }\n";
        assert!(
            motion_offenses(comment).is_empty(),
            "a comment is not a call"
        );
        assert!(motion_offenses(string).is_empty(), "a string is not a call");

        let duration_offense = ["a `duration` call with a literal argument"];
        let curve_offense = ["an `Easing::Bezier` curve built from literals"];
        let spaced = "fn f() { let ms = rate . duration ( -300.0 ); }\n";
        let bezier = "fn f() { let e = nsh::easing :: Easing :: Bezier (0.2, 1.0, 0.3, 1.0); }\n";
        let product = "fn f() { let ms = rate.duration(300.0 * scale); }\n";
        let payload = "fn f() { let v = vec![rate.duration(300.0)]; }\n";
        let repeated = "fn f() { let v = vec![rate.duration(300.0); 2]; }\n";
        let repeated_curve =
            "fn f() { let v = vec![nsh::easing::Easing::Bezier(0.2, 1.0, 0.3, 1.0); 2]; }\n";
        let receiver = "fn f() { let ms = rate.duration(300.0f32.min(cap)); }\n";
        assert_eq!(
            motion_offenses(spaced),
            duration_offense,
            "a spaced call is still a call"
        );
        assert_eq!(
            motion_offenses(bezier),
            curve_offense,
            "a qualified curve is still a curve"
        );
        assert_eq!(
            motion_offenses(product),
            duration_offense,
            "a literal that leads a product is still a literal"
        );
        assert_eq!(
            motion_offenses(payload),
            duration_offense,
            "a call in a macro payload is still a call"
        );
        assert_eq!(
            motion_offenses(repeated),
            duration_offense,
            "a call repeated in a macro payload is still a call"
        );
        assert_eq!(
            motion_offenses(repeated_curve),
            curve_offense,
            "a curve repeated in a macro payload is still a curve"
        );
        assert_eq!(
            motion_offenses(receiver),
            duration_offense,
            "a literal that leads a receiver is still a literal"
        );
    }

    #[test]
    fn the_cooling_curve_only_cools() {
        assert_eq!(COOL_STOPS[0], 0.0);
        assert_eq!(COOL_STOPS[15], 1.0);
        for (i, cooled) in COOL_STOPS.iter().enumerate() {
            // Three time constants over the run: stop `i` is `1 - e^(-3i/15)`,
            // normalised to reach 1 at the end — what the prototype's
            // `linear(...)` easing sampled.
            let u = i as f32 / 15.0;
            let expected = (1.0 - (-3.0 * u).exp()) / (1.0 - (-3.0f32).exp());
            assert!((cooled - expected).abs() < 0.001, "stop {i}");
            if i > 0 {
                assert!(*cooled > COOL_STOPS[i - 1], "the curve only ever cools");
            }
        }
    }

    #[test]
    fn the_cool_curve_spans_three_time_constants() {
        assert_eq!(COOL_MS, 1260.0);
        assert_eq!(COOL_TAU_MS, 420.0);
    }

    #[test]
    fn ignition_rises_to_hot_then_cools_to_ember() {
        let frames = ignition_frames();
        let close = |a: f32, b: f32| (a - b).abs() < 0.0001;
        assert!(close(frames[0].value, 0.0), "it starts not emitting");
        assert!(
            close(frames[1].value, 1.0),
            "it reaches HOT at the rise's end"
        );
        assert!(close(
            frames[1].offset.unwrap(),
            IGNITE_MS / (IGNITE_MS + COOL_MS)
        ));
        let last = frames.last().unwrap();
        assert!(close(last.value, EMBER));
        assert_eq!(frames.last().unwrap().offset, Some(1.0));
        // The rise, then nothing but cooling.
        assert!(frames[1].value >= frames[0].value);
        for pair in frames[1..].windows(2) {
            assert!(
                pair[1].value <= pair[0].value,
                "heat never rises again after the ignition"
            );
            assert!(pair[1].offset >= pair[0].offset);
        }
    }

    #[test]
    fn the_camera_glides_out_fast_and_settles_on_its_target() {
        assert_eq!(camera_progress(0.0), 0.0);
        assert_eq!(camera_progress(CAMERA_MS), 1.0);
        assert_eq!(camera_progress(CAMERA_MS * 2.0), 1.0, "it stays put after");
        // `cubic-bezier(0.22, 1, 0.36, 1)` is an ease-out: most of the way is
        // covered in the first half.
        assert!(camera_progress(CAMERA_MS / 2.0) > 0.8);
        let mut last = 0.0;
        for ms in 1..=CAMERA_MS as usize {
            let progress = camera_progress(ms as f32 - 0.5);
            assert!(progress >= last, "the camera never backs up at {ms}ms");
            last = progress;
        }
    }
}
