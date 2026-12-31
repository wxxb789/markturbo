//! Owner lane: foundation.
//!
//! The Afterglow motion tokens, and [`Heat`]: one emitter's temperature,
//! rising to HOT and cooling to ember on the spec's curve.
//!
//! See [Goal 16](../../../../docs/goals/archive/16-crisp-afterglow-motion.md) for the motion frequency map.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::OnceLock,
};

use nsh_core::{
    Color, LayoutCurve, LayoutTransition,
    element::{
        AdaptiveColor, AnimatedNode, AnimatedValue, Easing, Element, Keyframe, KeyframeTiming,
        Owner, Signal, Spawned, Styled, animated_value, computed, effect, reduce_motion,
        sample_easing, signal, spawn,
    },
    time::{Instant, now},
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
/// The preview rebuild waiting for a typing burst to end: edits inside this
/// window coalesce into one parse, keeping the keystroke path free.
pub const PREVIEW_REBUILD_MS: u64 = 80;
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
/// Full-screen reading's entry rise; reduced motion drops the translation.
pub const READING_RISE_PX: f32 = 6.0;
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

/// The same, read without subscribing: a heat's start is imperative — an
/// event handler's or an effect's — and an effect that starts one must not
/// re-run when the setting changes (`Heat::ignite` would restart the whole
/// track).
pub fn reduced_now() -> bool {
    nsh_core::element::untracked(reduced_motion)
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

/// The cooling alone, from `from` (what is on screen now) to the lower of
/// [`EMBER`] and `from`: an emitter that lost the focus mid-ignite cools from
/// the partial value it had reached, and one below [`EMBER`] never rises to
/// it.
fn cooling_frames(from: f32) -> Vec<Keyframe> {
    let target = from.min(EMBER);
    COOL_STOPS
        .iter()
        .enumerate()
        .map(|(i, cooled)| {
            let u = i as f32 / (COOL_STOPS.len() - 1) as f32;
            Keyframe::at(u, from + (target - from) * cooled).ease(Easing::Linear)
        })
        .collect()
}

/// The cooling curve, normalised to reach exactly `1.0` at [`COOL_MS`]: the
/// exponential `e^(-t/420ms)` the sampled [`COOL_STOPS`] play.
pub fn normalized_cool(elapsed: f32) -> f32 {
    let t = elapsed.clamp(0.0, COOL_MS) / COOL_TAU_MS;
    let span = COOL_MS / COOL_TAU_MS;
    (1.0 - (-t).exp()) / (1.0 - (-span).exp())
}

/// Milliseconds from `started` to `at`.
fn elapsed_ms(started: Instant, at: Instant) -> f32 {
    at.saturating_duration_since(started).as_secs_f32() * 1000.0
}

/// What a [`Heat`] last started. The engine plays a keyframe track from its
/// first frame, so a retarget that must begin where the emitter is needs the
/// track it is on: this is that record.
#[derive(Clone, Copy, Debug)]
enum Track {
    /// Nothing animating: the level it holds.
    Rest(f32),
    /// The full ignition: `0` to HOT over [`IGNITE_MS`], then the cooling
    /// curve to [`EMBER`].
    Ignition { started: Instant },
    /// A move from `from` to `to` over `ms` along `easing`.
    Move {
        from: f32,
        to: f32,
        ms: f32,
        easing: Easing,
        started: Instant,
    },
    /// A cooling from `from` on the exponential, toward the lower of
    /// [`EMBER`] and `from`.
    Cooling { from: f32, started: Instant },
}

impl Track {
    /// The level this track draws at `at`.
    fn level_at(self, at: Instant) -> f32 {
        match self {
            Track::Rest(level) => level,
            Track::Ignition { started } => {
                let elapsed = elapsed_ms(started, at);
                if elapsed < IGNITE_MS {
                    (elapsed / IGNITE_MS).clamp(0.0, 1.0)
                } else {
                    1.0 - (1.0 - EMBER) * normalized_cool(elapsed - IGNITE_MS)
                }
            }
            Track::Cooling { from, started } => {
                let target = from.min(EMBER);
                from + (target - from) * normalized_cool(elapsed_ms(started, at))
            }
            Track::Move {
                from,
                to,
                ms,
                easing,
                started,
            } => {
                let u = if ms <= 0.0 {
                    1.0
                } else {
                    (elapsed_ms(started, at) / ms).clamp(0.0, 1.0)
                };
                from + (to - from) * eased(easing, u)
            }
        }
    }
}

/// The engine's easing, sampled where a retarget reads it: the curves it
/// plays, cached once each, so reading a level allocates nothing.
fn eased(easing: Easing, p: f32) -> f32 {
    static EASE_IN: std::sync::LazyLock<Vec<f32>> =
        std::sync::LazyLock::new(|| sample_easing(Easing::EaseIn, 65));
    static EASE_IN_OUT: std::sync::LazyLock<Vec<f32>> =
        std::sync::LazyLock::new(|| sample_easing(Easing::EaseInOut, 65));
    let p = p.clamp(0.0, 1.0);
    let samples = match easing {
        Easing::Linear => return p,
        Easing::EaseIn => &*EASE_IN,
        Easing::EaseInOut => &*EASE_IN_OUT,
        // The heat starts nothing else; a linear read keeps a retarget
        // monotonic if one appears.
        _ => return p,
    };
    let at = p * (samples.len() - 1) as f32;
    let index = at.floor() as usize;
    let next = (index + 1).min(samples.len() - 1);
    samples[index] + (samples[next] - samples[index]) * (at - index as f32)
}

/// One emitter's temperature: `0` not emitting, [`EMBER`] model output that
/// has cooled, `1.0` the one HOT item.
///
/// Everything a surface draws for an emitter is an interpolation of this one
/// number — glyph colour, under-bloom, halo, a field mark — through
/// [`Heat::glyph`], [`Heat::plate`] and [`Heat::levels`], so an item cannot be
/// hot in one place and cool in another. The bindings read the value
/// reactively: a view that binds them repaints as the heat moves.
///
/// The value lives under the owner that made it (the component) and goes with
/// it.
///
/// The heat also remembers what it last started, so a retarget can begin at
/// the level on screen: the engine's keyframe tracks always play from their
/// first frame, and cooling from the first frame would jump upward.
#[derive(Clone)]
pub struct Heat {
    value: AnimatedValue,
    track: Rc<Cell<Track>>,
    /// The start a cooling's read-back belongs to: a newer start cancels the
    /// read, so a landed cooling can never overwrite it.
    generation: Rc<Cell<u64>>,
    /// Keeps the cooling's read-back task alive while it runs.
    reading: Rc<RefCell<Option<Spawned<()>>>>,
}

impl std::fmt::Debug for Heat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Heat")
            .field("track", &self.track.get())
            .finish_non_exhaustive()
    }
}

impl Heat {
    /// An emitter at rest, not emitting: its glyphs are the caller's ink.
    pub fn cold() -> Self {
        Self::resting(0.0)
    }

    /// An emitter holding cooled model output ([`EMBER`]).
    pub fn ember() -> Self {
        Self::resting(EMBER)
    }

    /// An emitter holding `level` still.
    fn resting(level: f32) -> Self {
        Heat {
            value: animated_value(level),
            track: Rc::new(Cell::new(Track::Rest(level))),
            generation: Rc::new(Cell::new(0)),
            reading: Rc::new(RefCell::new(None)),
        }
    }

    /// Starts a new track: a cooling whose value is still being read back
    /// from the engine belongs to the start it was asked for, and a newer
    /// start cancels it.
    fn begin(&self) -> u64 {
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        self.reading.borrow_mut().take();
        generation
    }

    /// The value itself, for a binding no helper covers.
    pub fn value(&self) -> AnimatedValue {
        self.value
    }

    /// The heat the track draws at `at`: a retarget begins here, never at
    /// the track's first frame.
    fn level_at(&self, at: Instant) -> f32 {
        self.track.get().level_at(at)
    }

    /// Ignite over [`IGNITE_MS`] and cool to [`EMBER`] over [`COOL_MS`].
    /// Reduced motion crossfades directly to [`EMBER`] over [`REDUCED_CROSSFADE_MS`].
    pub fn ignite(&self) {
        self.begin();
        self.value.stop();
        let started = now();
        if reduced_now() {
            self.value
                .timing(EMBER, REDUCED_CROSSFADE_MS, Easing::EaseInOut);
            self.track.set(Track::Move {
                from: self.level_at(started),
                to: EMBER,
                ms: REDUCED_CROSSFADE_MS,
                easing: Easing::EaseInOut,
                started,
            });
            return;
        }
        // `KeyframeTiming` is `#[non_exhaustive]`: built from its defaults.
        let mut timing = KeyframeTiming::new(IGNITE_MS + COOL_MS);
        timing.easing = Easing::Linear;
        self.value.keyframes(ignition_frames(), timing);
        self.track.set(Track::Ignition { started });
    }

    /// Cool from wherever it is, on the same curve: the item that was hot when
    /// a new one ignites. A heat already below [`EMBER`] stays where it is
    /// ([`EMBER`] is the cooling's floor, never a rise).
    ///
    /// The start is the value the engine last drew, read back from it: a
    /// keyframe track paints its first frame, and between frames (or after a
    /// stalled one) the curve is ahead of what is on screen. Cooling from the
    /// estimate would paint a step upward.
    pub fn cool(&self) {
        let generation = self.begin();
        let estimate = self.level_at(now());
        self.value.stop();
        let answer = self.value.value();
        let heat = self.clone();
        let task = Owner::detached().run(|| {
            spawn(async move {
                let from = answer.await;
                if heat.generation.get() != generation {
                    return;
                }
                heat.cool_from(from);
            })
        });
        *self.reading.borrow_mut() = Some(task);
        // Until the read lands, the engine holds the frame it stopped on.
        self.track.set(Track::Rest(estimate));
    }

    /// Cools from a level the engine drew, on the spec's track.
    fn cool_from(&self, from: f32) {
        let started = now();
        let target = from.min(EMBER);
        if target == from {
            self.track.set(Track::Rest(from));
            return;
        }
        if reduced_now() {
            self.value
                .timing(target, REDUCED_CROSSFADE_MS, Easing::EaseInOut);
            self.track.set(Track::Move {
                from,
                to: target,
                ms: REDUCED_CROSSFADE_MS,
                easing: Easing::EaseInOut,
                started,
            });
            return;
        }
        let mut timing = KeyframeTiming::new(COOL_MS);
        timing.easing = Easing::Linear;
        self.value.keyframes(cooling_frames(from), timing);
        self.track.set(Track::Cooling { from, started });
    }

    /// Rise to HOT and hold it: this emitter is the one current item (the
    /// question being answered, the finding stepped to). A plain
    /// [`Heat::ignite`] would cool away from it.
    pub fn ignite_hold(&self) {
        self.begin();
        let started = now();
        let from = self.level_at(started);
        self.value.stop();
        let (ms, easing) = if reduced_now() {
            (REDUCED_CROSSFADE_MS, Easing::EaseInOut)
        } else {
            (IGNITE_MS, Easing::Linear)
        };
        self.value.timing(1.0, ms, easing);
        self.track.set(Track::Move {
            from,
            to: 1.0,
            ms,
            easing,
            started,
        });
    }

    /// Drain to nothing over [`AFTERIMAGE_MS`]: the result went stale and the
    /// field's light leaves with the column's afterimage (a 100ms crossfade
    /// under reduced motion).
    pub fn drain(&self) {
        self.begin();
        let started = now();
        let from = self.level_at(started);
        self.value.stop();
        if from <= 0.0 {
            self.value.set(0.0);
            self.track.set(Track::Rest(0.0));
            return;
        }
        let (ms, easing) = if reduced_now() {
            (REDUCED_CROSSFADE_MS, Easing::EaseInOut)
        } else {
            (AFTERIMAGE_MS, Easing::Linear)
        };
        self.value.timing(0.0, ms, easing);
        self.track.set(Track::Move {
            from,
            to: 0.0,
            ms,
            easing,
            started,
        });
    }

    /// The settled ember level at once: a state shown as if it had already
    /// cooled (a restored review, a screenshot).
    pub fn settle(&self) {
        self.begin();
        self.value.stop();
        self.value.set(EMBER);
        self.track.set(Track::Rest(EMBER));
    }

    /// Extinguish: to nothing in 120ms, ease-in (an accepted proposal, a
    /// dismissed card).
    pub fn extinguish(&self) {
        self.begin();
        let started = now();
        let from = self.level_at(started);
        self.value.stop();
        let (ms, easing) = if reduced_now() {
            (REDUCED_CROSSFADE_MS, Easing::EaseInOut)
        } else {
            (EXTINGUISH_MS, Easing::EaseIn)
        };
        self.value.timing(0.0, ms, easing);
        self.track.set(Track::Move {
            from,
            to: 0.0,
            ms,
            easing,
            started,
        });
    }

    /// The temperature alone, 1 HOT to 0 ember, for a caller that mixes its
    /// own colours.
    pub fn temperature(&self) -> AnimatedNode {
        self.value.interpolate(&[EMBER, 1.0], &[0.0, 1.0])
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
        self.value.interpolate_colors::<AdaptiveColor>(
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
        self.value
            .interpolate(&[0.0, EMBER, 1.0], &[cold, ember, hot])
    }
}

impl Default for Heat {
    fn default() -> Self {
        Heat::ember()
    }
}
