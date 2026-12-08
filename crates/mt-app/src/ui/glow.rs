//! Owner lane: review.
//!
//! The document's light: the decorations `document.rs` puts on the source
//! editor so findings move with the text and cannot drift.
//!
//! Contract: [`document_decorations`] is what `document.rs` hands to the
//! editor's `decorations` prop, in the shape `nsh_base::EditorDecoration`
//! takes:
//!
//! * a STATED finding lights the anchored glyphs — an inline range style with
//!   the hot or ember glyph colour, the emitter plate and the tight
//!   under-bloom;
//! * an INFERRED finding lights the air — a `line_style` haze in the
//!   sea-glass phosphor with a 2px gutter edge, while the glyphs stay ink;
//! * every anchored finding gets a 2px heat tick as a gutter mark.
//!
//! The function is called from a reactive binding, so it may read signals; it
//! returns nothing when no review is live, when the review belongs to another
//! tab, or when the document has moved on. It must never mutate state.
//!
//! Emission here is stepped, not engine-animated: decorations carry values,
//! not bindings, so the column's heat is a number this module recomputes on a
//! timer while anything is moving (about 30 steps a second; the spec's stated
//! fallback is a three-step decay). The numbers are the curve the field's
//! [`crate::ui::motion::Heat`] plays — [`IGNITE_MS`] of rise, then
//! `e^(-t/420ms)` to [`EMBER`] — plus [`AFTERIMAGE_MS`] of drain when the
//! source moves on.
//!
//! The review field drives this module: it calls [`observe`] for every result
//! it shows (which resolves the anchors once, against the text the review was
//! made from) and [`focus_finding`] for the finding the user stepped to, so
//! the field's current finding and the column's hot words are one thing.

use std::time::Duration;

use nsh_base::editor::{EditorDecoration, EditorRange};
use nsh_core::{
    prelude::*,
    time::{Instant, now},
};

use crate::{
    state::{AppState, ReviewView, Tab},
    ui::{
        motion::{
            self, AFTERIMAGE_MS, COOL_MS, EMBER, HEAT_TICK_MS, HEAT_WATCH_MS, IGNITE_MS,
            REDUCED_CROSSFADE_MS, normalized_cool, reduced_motion,
        },
        tokens,
    },
};

mod anchors;
mod paint;

pub use anchors::finding_lines;
pub(crate) use anchors::positions;

use anchors::{Anchor, resolve_anchors};
use paint::{inferred_decoration, stated_decoration, twin_decoration};

/// Per-window emission state survives shell reconstruction.
#[derive(Clone, Default)]
struct Emission {
    /// The result the schedule belongs to; `None` when nothing is live.
    view: Option<ReviewView>,
    /// The tab the anchors were resolved in; another tab's text never
    /// carries them.
    tab_id: Option<u64>,
    /// One slot per finding, in the field's order; `None` for a finding
    /// with no anchor in this document (document-wide, another file).
    anchors: Vec<Option<Anchor>>,
    arrived: Option<Instant>,
    /// The finding whose words are HOT, when it took the focus (in ms from
    /// the arrival) and the heat it had then: its ignition rises from the
    /// value on screen, so stepping back to a cooled finding never drops it
    /// to `0.0` first.
    focus: Option<usize>,
    focus_ms: f32,
    focus_from: f32,
    /// When each finding began cooling after losing the focus, and from
    /// what heat, in ms from the arrival.
    cooling_since: Vec<Option<Cooling>>,
    /// When the emission went stale, in ms from the arrival (the edit), the
    /// frame the pre-drain light is sampled at, and how long that drain takes
    /// as the setting was then: a later reduced-motion toggle never brings
    /// the light back.
    stale_ms: Option<f32>,
    stale_sampled_ms: f32,
    drain_ms: f32,
    /// Everything has settled by this time (ms from the arrival).
    motion_until_ms: f32,
    /// The appearance the styles were built under
    /// ([`palette`](tokens::palette)`().is_dark`); the clock repaints when
    /// the window's differs.
    appearance: bool,
    /// Flips on every repaint. A decoration's *style* is not what the
    /// editor's rows watch — a row rebuilds its spans only when its content
    /// changes — so while a result is live every anchored finding also
    /// carries a styleless twin decoration whose presence follows this flag:
    /// the row's content changes, and it reads the styles the clock just
    /// wrote.
    pulse: bool,
    /// The stepped clock: what a repaint reads.
    now_ms: f32,
}

/// A finding losing the focus: the heat it showed when the focus left, and
/// when. Cooling begins at that heat — never at ignition's first frame — and
/// never rises to [`EMBER`] if the heat was already below it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cooling {
    since: f32,
    from: f32,
}

fn emission() -> Signal<Emission> {
    global::<Emission>()
}

fn ticker_running() -> Signal<bool> {
    global::<bool>()
}

#[derive(Clone, Default, PartialEq)]
struct AppearanceWatch(bool);

fn appearance_watch() -> Signal<AppearanceWatch> {
    global::<AppearanceWatch>()
}

/// Repaint the column on the frame the OS switches appearance. Decorations
/// carry resolved colours, so a theme flip must re-run the decorations the
/// way the clock's steps do: waiting for the next [`HEAT_WATCH_MS`] step
/// would leave the lit words in the old palette for up to a quarter second.
fn watch_appearance() {
    let installed = appearance_watch();
    if installed.get_untracked().0 {
        return;
    }
    installed.set(AppearanceWatch(true));
    Owner::detached().run(|| {
        effect(|| {
            let dark = tokens::palette().is_dark;
            let signal = emission();
            let e = signal.get_untracked();
            if e.view.is_some() && e.appearance != dark {
                signal.update(|e| {
                    e.appearance = dark;
                    e.pulse = !e.pulse;
                    e.now_ms = elapsed_ms(e);
                });
            }
        });
    });
}

/// The stepped clock's pending step. `global` keys on the type, so this
/// newtype gives the clock a slot of its own; the UI timers once shared one
/// `Option<Spawned<()>>` and one timer's write displaced another timer's
/// handle.
#[allow(
    dead_code,
    reason = "a keep-alive handle: the slot's occupancy is the whole contract"
)]
#[derive(Default)]
pub(crate) struct TickerStep(pub(crate) Option<Spawned<()>>);

pub(crate) fn ticker_step() -> Signal<TickerStep> {
    global::<TickerStep>()
}

/// How many stepped-clock repaints have run. A test observes the clock's
/// liveness through this: a frozen clock draws no difference on a static
/// screen, while the steps are what the clock is.
#[cfg(any(test, feature = "test-vault"))]
static TICK_COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(any(test, feature = "test-vault"))]
pub(crate) fn tick_count() -> u64 {
    TICK_COUNT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Register the visible result from an effect; never write emission state during render.
pub fn observe(view: Option<&ReviewView>, tab: Option<&Tab>) {
    watch_appearance();
    let signal = emission();
    let current = signal.get_untracked();
    // The result's start is imperative: reading the setting tracked would
    // re-run the field's effect on a reduced-motion toggle.
    let reduced = motion::reduced_now();
    let Some(view) = view else {
        if current.view.is_some() {
            signal.set(Emission::default());
        }
        return;
    };
    if current
        .view
        .as_ref()
        .is_some_and(|shown| shown.same_result(view))
    {
        if view.stale && current.stale_ms.is_none() {
            let at = elapsed_ms(&current);
            // The drain carries the frame on screen: the same repaint the
            // field's drain runs in, not up to HEAT_WATCH_MS later, and not
            // one step of it already gone.
            let painted = current.now_ms;
            let drain_ms = afterimage_ms(reduced);
            signal.update(|e| {
                e.stale_ms = Some(at);
                e.stale_sampled_ms = painted;
                e.drain_ms = drain_ms;
                e.motion_until_ms = e.motion_until_ms.max(at + drain_ms);
                e.now_ms = at;
                e.pulse = !e.pulse;
            });
            ensure_ticker();
        }
        return;
    }
    // Resolve anchors against reviewed text, never the current text on repaint.
    let Some(tab) = tab else {
        signal.set(Emission::default());
        return;
    };
    // A result that arrives already stale was made from text that has since
    // changed: its byte offsets cannot be trusted to the text in hand, and
    // light placed on them would point the afterimage at the wrong words.
    // The field still shows the result; the column shows no light for it.
    let anchors = if view.stale {
        vec![None; view.findings_anchored.len()]
    } else {
        resolve_anchors(view, &tab.text.get_untracked())
    };
    let motion_until = if view.stale || anchors.iter().all(Option::is_none) {
        0.0
    } else {
        ignition_ms(reduced) + cooling_ms(reduced)
    };
    // A result that arrives already stale is drained from the start.
    let drain_ms = afterimage_ms(reduced);
    let stale_ms = view.stale.then_some(-drain_ms);
    signal.set(Emission {
        view: Some(view.clone()),
        tab_id: Some(tab.id),
        anchors,
        arrived: Some(now()),
        focus: None,
        focus_ms: 0.0,
        focus_from: 0.0,
        cooling_since: vec![None; view.findings_anchored.len()],
        stale_ms,
        stale_sampled_ms: 0.0,
        drain_ms,
        motion_until_ms: motion_until,
        appearance: tokens::palette().is_dark,
        pulse: false,
        now_ms: 0.0,
    });
    ensure_ticker();
}

/// Focuses one finding of the live result: its words go HOT, the one before
/// it cools, and the column repaints on the stepped clock.
pub fn focus_finding(finding: Option<usize>) {
    let signal = emission();
    let reduced = motion::reduced_now();
    let at = {
        let e = signal.get_untracked();
        if e.view.is_none() {
            return;
        }
        elapsed_ms(&e)
    };
    let mut moving = false;
    signal.update(|e| {
        if e.focus == finding {
            return;
        }
        // Every retarget starts from the frame on screen, not from a value
        // half a step ahead of it: a mid-ignite word keeps the heat it was
        // drawn at on the frame the focus changes.
        let painted = e.now_ms;
        if let Some(previous) = e.focus {
            let cooling = cooling_from(e, previous, at, painted, reduced);
            // A heat below EMBER holds still, so only a real cooling needs
            // the clock: a focus held for a while must still repaint the
            // finding it leaves until that cooling settles.
            if cooling.from > EMBER {
                moving = true;
                e.motion_until_ms = e.motion_until_ms.max(at + cooling_ms(reduced));
            }
            if let Some(slot) = e.cooling_since.get_mut(previous) {
                *slot = Some(cooling);
            }
        }
        let from = finding.map_or(0.0, |index| heat_at(e, index, painted, reduced));
        e.focus_from = from;
        e.focus = finding;
        e.focus_ms = at;
        e.now_ms = at;
        e.pulse = !e.pulse;
        if finding.is_some() {
            moving = true;
            e.motion_until_ms = e
                .motion_until_ms
                .max(at + ignition_ms(reduced) + cooling_ms(reduced));
        }
    });
    if moving {
        ensure_ticker();
    }
}

/// The 0-based line finding `finding` is anchored to in this document: what
/// the field hands the column's camera with
/// [`AppState::focus_document_line`](crate::state::AppState::focus_document_line)
/// when a step lands on it, and for the first finding when a result arrives
/// (its ignition with the first question is the link). `None` when no result
/// is live, when the finding has no anchor in this document, or when another
/// tab holds it.
pub fn anchor_line(finding: usize) -> Option<u32> {
    anchor_range_of(finding).map(|range| range.start.line)
}

fn anchor_range_of(finding: usize) -> Option<EditorRange> {
    let e = emission().get_untracked();
    e.view.as_ref()?;
    e.anchors
        .get(finding)
        .and_then(|slot| slot.as_ref())
        .map(|anchor| anchor.range)
}

/// The live decorations for `tab`'s source editor: stated glyphs, inferred
/// haze and one gutter tick per anchored finding. Empty when there is nothing
/// live to show (no review, another tab, or a result whose text moved on).
pub fn document_decorations(_state: &AppState, tab: &Tab) -> Vec<EditorDecoration> {
    let e = emission().get();
    let now = e.now_ms;
    if e.view.is_none() || e.tab_id != Some(tab.id) {
        return Vec::new();
    }
    let reduced = reduced_motion();
    let palette = tokens::palette();
    // Once the drain has run, the light is gone but the afterimage stays:
    // neutral ink on a ghost plate, at the positions the findings held.
    let drained = e.stale_ms.is_some_and(|stale| now >= stale + e.drain_ms);
    let mut out = Vec::with_capacity(e.anchors.len() * if e.pulse { 2 } else { 1 });
    for (index, slot) in e.anchors.iter().enumerate() {
        let Some(anchor) = slot else { continue };
        let heat = heat_at(&e, index, now, reduced);
        if heat <= 0.0 && !drained {
            continue;
        }
        // The twin comes first: its declarations must never win over the
        // finding's own.
        if e.pulse {
            out.push(twin_decoration(anchor));
        }
        out.push(if anchor.stated {
            stated_decoration(anchor, heat, palette)
        } else {
            inferred_decoration(anchor, heat, palette)
        });
    }
    out
}

// ─── the heat, as numbers ────────────────────────────────────────────────

fn ignition_ms(reduced: bool) -> f32 {
    if reduced {
        REDUCED_CROSSFADE_MS
    } else {
        IGNITE_MS
    }
}

fn cooling_ms(reduced: bool) -> f32 {
    if reduced {
        REDUCED_CROSSFADE_MS
    } else {
        COOL_MS
    }
}

fn afterimage_ms(reduced: bool) -> f32 {
    if reduced {
        REDUCED_CROSSFADE_MS
    } else {
        AFTERIMAGE_MS
    }
}

fn elapsed_ms(e: &Emission) -> f32 {
    e.arrived.map_or(0.0, |arrived| {
        now().saturating_duration_since(arrived).as_secs_f32() * 1000.0
    })
}

/// The light of finding `index` at `at` before any stale drain: the one
/// current item's ignition, a finding's cooling, or the arrival's own rise.
fn live_at(e: &Emission, index: usize, at: f32, reduced: bool) -> f32 {
    if e.anchors.get(index).and_then(Option::as_ref).is_none() {
        return 0.0;
    }
    if e.focus == Some(index) {
        // The ignition rises from the heat the finding showed when it took
        // the focus, like the field's `Heat::ignite_hold`: stepping back to
        // a cooled finding never drops it to 0 first.
        e.focus_from + (1.0 - e.focus_from) * rise(at - e.focus_ms, reduced)
    } else if let Some(cooling) = e.cooling_since.get(index).copied().flatten() {
        // It was on screen and lost the focus: it cools from the heat it
        // showed, not from the arrival's own curve, and never jumps upward.
        cool_from(cooling.from, at - cooling.since, reduced)
    } else {
        cooling(at, reduced)
    }
}

/// The heat of finding `index` at `now`: `1.0` HOT, [`EMBER`] cooled,
/// `0.0` not emitting.
fn heat_at(e: &Emission, index: usize, now: f32, reduced: bool) -> f32 {
    match e.stale_ms {
        // The drain carries the light that was there when the source moved
        // on: a word still rising under it can neither brighten at the flip
        // nor outlive its afterimage. The field's drain starts from its own
        // level on the same frame.
        Some(stale) => {
            let at_stale = live_at(e, index, e.stale_sampled_ms, reduced);
            let drain = ((now - stale) / e.drain_ms).clamp(0.0, 1.0);
            at_stale * (1.0 - drain)
        }
        None => live_at(e, index, now, reduced),
    }
}

fn rise(elapsed: f32, reduced: bool) -> f32 {
    (elapsed / ignition_ms(reduced)).clamp(0.0, 1.0)
}

/// The cooling a finding enters when the focus leaves it at `since`: the heat
/// painted on the last step, so the first cooling frame is the frame already
/// on screen.
fn cooling_from(e: &Emission, index: usize, since: f32, painted: f32, reduced: bool) -> Cooling {
    Cooling {
        since,
        from: heat_at(e, index, painted, reduced),
    }
}

/// Cooling from a known heat: monotonically down to the lower of [`EMBER`]
/// and that heat. A finding that lost the focus below [`EMBER`] stays where
/// it is; it never rises to [`EMBER`].
fn cool_from(from: f32, elapsed: f32, reduced: bool) -> f32 {
    let target = from.min(EMBER);
    if target == from {
        return from;
    }
    if reduced {
        let u = (elapsed / REDUCED_CROSSFADE_MS).clamp(0.0, 1.0);
        return from + (target - from) * u;
    }
    from + (target - from) * normalized_cool(elapsed)
}

/// The ignition and its cooling to [`EMBER`]: [`rise`] for the first
/// [`IGNITE_MS`], then the same sampled curve [`Heat`] plays — the
/// exponential `e^(-t/420ms)`, normalised over [`COOL_MS`] so it lands
/// exactly on [`EMBER`] — because the column and the field must cool
/// together. Reduced motion crossfades straight to [`EMBER`]: no flash.
fn cooling(elapsed: f32, reduced: bool) -> f32 {
    if reduced {
        return EMBER * (elapsed / REDUCED_CROSSFADE_MS).clamp(0.0, 1.0);
    }
    if elapsed < IGNITE_MS {
        return rise(elapsed, reduced);
    }
    let cooled = normalized_cool(elapsed - IGNITE_MS);
    1.0 - (1.0 - EMBER) * cooled
}

/// Keeps the stepped clock running while the column moves. A settled column
/// is watched on a slow step; starting a motion replaces it with a moving
/// step now, so the frame that starts the motion is drawn at once.
fn ensure_ticker() {
    let running = ticker_running();
    if running.get_untracked() {
        let step = Owner::detached().run(|| set_timeout(Duration::from_millis(HEAT_TICK_MS), tick));
        // Replacing the handle drops the pending watch step.
        ticker_step().set(TickerStep(Some(step)));
        return;
    }
    running.set(true);
    Owner::detached().run(tick);
}

/// One step of the clock: repaints the decorations, then either waits for
/// the next step or stops.
fn tick() {
    #[cfg(any(test, feature = "test-vault"))]
    TICK_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let signal = emission();
    let e = signal.get_untracked();
    if e.view.is_none() {
        ticker_step().set(TickerStep(None));
        ticker_running().set(false);
        return;
    }
    let at = elapsed_ms(&e);
    let settled = !moving(&e, at);
    let appearance = tokens::palette().is_dark;
    // A repaint happens for a moving column, once for the frame that ends the
    // motion (a settled step drops its own repaint, and the end state would
    // otherwise never be drawn), and once for a new appearance: a settled
    // column never repaints.
    if !settled || painting_end(&e, at) || appearance != e.appearance {
        signal.update(|e| {
            e.appearance = appearance;
            e.pulse = !e.pulse;
            e.now_ms = at;
        });
    }
    let step = set_timeout(
        Duration::from_millis(if settled { HEAT_WATCH_MS } else { HEAT_TICK_MS }),
        tick,
    );
    // Replacing the handle drops the step that just ran (its timer is
    // spent) and keeps this one alive under the detached owner.
    ticker_step().set(TickerStep(Some(step)));
}

fn moving(e: &Emission, now: f32) -> bool {
    e.view.is_some() && now < e.motion_until_ms
}

/// Whether this step paints the motion's last frame: the first one at or
/// past its end, when nothing has painted since before it.
fn painting_end(e: &Emission, now: f32) -> bool {
    now >= e.motion_until_ms && e.now_ms < e.motion_until_ms
}

#[cfg(test)]
mod tests;
