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

use mt_core::review::SourceLocation;
use nsh_base::editor::{
    EditorDecoration, EditorGutterMark, EditorGutterPlacement, EditorPosition, EditorRange,
};
use nsh_core::{
    Color, PropertyValue, StyleDecl, StyleKey,
    element::Style,
    prelude::*,
    time::{Instant, now},
};

use crate::{
    state::{AppState, ReviewFindingView, ReviewView, Tab},
    ui::{
        motion::{
            self, AFTERIMAGE_MS, COOL_MS, EMBER, HEAT_TICK_MS, HEAT_WATCH_MS, IGNITE_MS,
            REDUCED_CROSSFADE_MS, normalized_cool, reduced_motion,
        },
        tokens::{self, Palette, with_alpha},
    },
};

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

/// One finding's anchor, in the editor's own coordinates.
#[derive(Clone)]
struct Anchor {
    /// The range the light sits on (the anchored words of a stated finding,
    /// the rows of an inferred one).
    range: EditorRange,
    /// The anchored glyphs themselves emit; else the air beside them does.
    stated: bool,
}

/// A finding losing the focus: the heat it showed when the focus left, and
/// when. Cooling begins at that heat — never at ignition's first frame — and
/// never rises to [`EMBER`] if the heat was already below it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cooling {
    since: f32,
    from: f32,
}

/// The emission of this window.
fn emission() -> Signal<Emission> {
    global::<Emission>()
}

/// Whether the stepped clock is running, and its pending step's handle.
fn ticker_running() -> Signal<bool> {
    global::<bool>()
}

/// Whether the appearance watcher is installed for this window.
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
    // A stale arrival draws no light (one afterimage), so its column is
    // still from the first frame.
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
        // The heat the new focus shows now: its ignition rises from there.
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

/// The range finding `finding` is anchored to, against the text the live
/// result was made from. `None` with no live result, or no such anchor.
fn anchor_range_of(finding: usize) -> Option<EditorRange> {
    let e = emission().get_untracked();
    e.view.as_ref()?;
    e.anchors
        .get(finding)
        .and_then(|slot| slot.as_ref())
        .map(|anchor| anchor.range)
}

/// The 1-based, inclusive line range `finding` is anchored to, against the
/// text it was reviewed from: what the field writes as `lines 14–16`.
/// `None` for a document-wide finding or one anchored in another file.
pub fn finding_lines(finding: &ReviewFindingView, text: &str) -> Option<(u64, u64)> {
    let location = finding.location?;
    let (start, end) = anchored_bytes(text, location)?;
    let first = line_of(text, start) + 1;
    let last = line_of(text, end.saturating_sub(1)) + 1;
    Some((first, last))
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
    let mut out = Vec::new();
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

/// A styleless copy of a finding's range: it draws nothing, and its coming
/// and going is what makes the editor's rows rebuild their spans (see
/// [`Emission::pulse`]).
///
/// Its style is transparent and comes before the finding's own, so the only
/// thing it changes is which decorations a row's spans carry — a decoration
/// with no class, style or token is dropped from a row's content, and then
/// its coming and going would change nothing.
fn twin_decoration(anchor: &Anchor) -> EditorDecoration {
    let mut decoration = EditorDecoration::default();
    decoration.range = anchor.range;
    decoration.style = Some(Style::from_decls([StyleDecl::Set(
        StyleKey::BackgroundColor,
        PropertyValue::Color(Some(Color::TRANSPARENT)),
    )]));
    decoration
}

/// Resolves every finding's anchor against `text`: the quote's words for a
/// stated finding, the anchored range otherwise.
fn resolve_anchors(view: &ReviewView, text: &str) -> Vec<Option<Anchor>> {
    view.findings_anchored
        .iter()
        .map(|finding| {
            Some(Anchor {
                range: finding_range(text, finding)?,
                stated: finding.stated,
            })
        })
        .collect()
}

/// The range one finding lights up, in the editor's coordinates.
fn finding_range(text: &str, finding: &ReviewFindingView) -> Option<EditorRange> {
    let location = finding.location?;
    let (start, end) = anchored_bytes(text, location)?;
    // A stated finding's text is the source's own words: light exactly them
    // inside the anchored range (the core expands the anchor to the
    // paragraph, so the quote is found within). Without a locatable quote,
    // the anchored range itself is the light.
    if finding.stated
        && !finding.text.is_empty()
        && let Some(at) = text.get(start..end).and_then(|hay| hay.find(&finding.text))
    {
        let quote = start + at;
        return positions(text, quote, quote + finding.text.len());
    }
    positions(text, start, end)
}

/// The byte span a location anchors: the bytes themselves, or the lines'
/// bytes (from the start of the first to the end of the last).
fn anchored_bytes(text: &str, location: SourceLocation) -> Option<(usize, usize)> {
    let len = text.len();
    let floor = |byte: u64| {
        let mut byte = (byte as usize).min(len);
        while byte > 0 && !text.is_char_boundary(byte) {
            byte -= 1;
        }
        byte
    };
    match location {
        SourceLocation::ByteRange { start, end } => {
            let start = floor(start);
            let end = floor(end).max(start);
            Some((start, end))
        }
        SourceLocation::LineRange { start, end } => {
            if start == 0 || start > end {
                return None;
            }
            let first = line_start_byte(text, start - 1)?;
            let last = line_start_byte(text, end - 1)?;
            let last_end = text[last..].find('\n').map_or(len, |at| last + at);
            Some((first, last_end.max(first)))
        }
    }
}

/// The byte the `line`-th line (from 0) starts at, when the text has it.
fn line_start_byte(text: &str, line: u64) -> Option<usize> {
    let mut at = 0usize;
    for _ in 0..line {
        at += text.get(at..)?.find('\n')? + 1;
    }
    Some(at.min(text.len()))
}

/// The 0-based line a byte sits on.
fn line_of(text: &str, byte: usize) -> u64 {
    let byte = byte.min(text.len());
    text[..byte].matches('\n').count() as u64
}

/// The editor range from byte `start` to byte `end` (`end` not included);
/// `None` for an empty range or one past the text. The revision's column
/// marks (`ui::revision`) place their ranges with it too.
pub(crate) fn positions(text: &str, start: usize, end: usize) -> Option<EditorRange> {
    if start >= end || start >= text.len() {
        return None;
    }
    Some(EditorRange::new(
        position_of(text, start),
        position_of(text, end.min(text.len())),
    ))
}

/// The editor position of a byte: its line and its UTF-16 column, as the
/// editor counts columns.
fn position_of(text: &str, byte: usize) -> EditorPosition {
    let mut byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    let before = &text[..byte];
    let line = before.matches('\n').count() as u32;
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let column = before[line_start..].encode_utf16().count() as u32;
    EditorPosition::new(line, column)
}

// ─── the heat, as numbers ────────────────────────────────────────────────

/// The rise to HOT.
fn ignition_ms(reduced: bool) -> f32 {
    if reduced {
        REDUCED_CROSSFADE_MS
    } else {
        IGNITE_MS
    }
}

/// The cooling to ember.
fn cooling_ms(reduced: bool) -> f32 {
    if reduced {
        REDUCED_CROSSFADE_MS
    } else {
        COOL_MS
    }
}

/// The drain to the afterimage.
fn afterimage_ms(reduced: bool) -> f32 {
    if reduced {
        REDUCED_CROSSFADE_MS
    } else {
        AFTERIMAGE_MS
    }
}

/// `e`'s clock, in ms from its arrival.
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

/// The rise to `1.0`.
fn rise(elapsed: f32, reduced: bool) -> f32 {
    if reduced {
        (elapsed / REDUCED_CROSSFADE_MS).clamp(0.0, 1.0)
    } else {
        (elapsed / IGNITE_MS).clamp(0.0, 1.0)
    }
}

/// The cooling a finding enters when the focus leaves it at `since`: the heat
/// painted on the last step, so the first cooling frame is the frame already
/// on screen (Amendment 2).
fn cooling_from(e: &Emission, index: usize, since: f32, painted: f32, reduced: bool) -> Cooling {
    Cooling {
        since,
        from: heat_at(e, index, painted, reduced),
    }
}

/// Cooling from a known heat: monotonically down to the lower of [`EMBER`]
/// and that heat. A finding that lost the focus below [`EMBER`] stays where
/// it is; it never rises to [`EMBER`] (Amendment 4).
fn cool_from(from: f32, elapsed: f32, reduced: bool) -> f32 {
    let target = from.min(EMBER);
    if target == from {
        return from;
    }
    if reduced {
        // One 100ms crossfade, the same fallback every class takes.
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

/// A heat as its two levels: how much it emits (`0` nothing, `1` emitting)
/// and its temperature among emitters (`0` ember, `1` HOT).
fn levels(heat: f32) -> (f32, f32) {
    let heat = heat.clamp(0.0, 1.0);
    let live = (heat / EMBER).clamp(0.0, 1.0);
    let temperature = ((heat - EMBER) / (1.0 - EMBER)).clamp(0.0, 1.0);
    (live, temperature)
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

/// Whether anything in the column is still changing at `now`.
fn moving(e: &Emission, now: f32) -> bool {
    e.view.is_some() && now < e.motion_until_ms
}

/// Whether this step paints the motion's last frame: the first one at or
/// past its end, when nothing has painted since before it.
fn painting_end(e: &Emission, now: f32) -> bool {
    now >= e.motion_until_ms && e.now_ms < e.motion_until_ms
}

// ─── the colours ─────────────────────────────────────────────────────────

/// `from` mixed into `to` by `t`, channels and alpha both.
fn mix(from: Color, to: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0) as f64;
    let (r1, g1, b1, a1) = from.to_f64();
    let (r2, g2, b2, a2) = to.to_f64();
    let channel = |a: f64, b: f64| ((a + (b - a) * t) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color::rgba(
        channel(r1, r2),
        channel(g1, g2),
        channel(b1, b2),
        channel(a1, a2),
    )
}

fn alpha(color: Color) -> f32 {
    color.to_f64().3 as f32
}

/// `top` composited over `bottom`, as one colour: a decoration carries one
/// background, so the plate and its tint have to be flattened together.
fn over(bottom: Color, top: Color) -> Color {
    let (br, bg, bb, ba) = bottom.to_f64();
    let (tr, tg, tb, ta) = top.to_f64();
    let out_a = ta + ba * (1.0 - ta);
    if out_a <= 0.0 {
        return Color::TRANSPARENT;
    }
    let channel = |b: f64, t: f64| {
        (((t * ta + b * ba * (1.0 - ta)) / out_a) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color::rgba(
        channel(br, tr),
        channel(bg, tg),
        channel(bb, tb),
        (out_a * 255.0).round() as u8,
    )
}

/// The cooled stated word's ink: ember mixed into body ink (the spec's 35%
/// in dark, 60% in light).
fn ember_ink(palette: &Palette) -> Color {
    let t = if palette.is_dark { 0.35 } else { 0.60 };
    mix(palette.ink, palette.ember, t)
}

/// The glyph colour of a stated finding at `heat`: ink, through the cooled
/// ember ink, to HOT — and, once drained, the afterimage's neutral ink.
fn styled_glyph(heat: f32, palette: &Palette) -> Color {
    let (live, temperature) = levels(heat);
    let base = mix(palette.afterimage_ink, ember_ink(palette), live);
    mix(
        base,
        palette.hot,
        if live >= 1.0 { temperature } else { 0.0 },
    )
}

/// The plate under a stated finding: the emitter plate while it emits, the
/// afterimage's ghost plate once drained.
fn styled_plate(heat: f32, palette: &Palette) -> Color {
    let (live, _) = levels(heat);
    let lit = if palette.is_dark {
        Color::TRANSPARENT
    } else {
        palette.emitter_plate
    };
    mix(palette.afterimage_plate, lit, live)
}

/// The tight under-bloom's colour: the ember and hot blooms mixed by
/// temperature, its alpha scaled by how much the finding emits.
fn styled_bloom(heat: f32, palette: &Palette) -> Color {
    let (live, temperature) = levels(heat);
    let base = mix(palette.ember_bloom, palette.hot_bloom, temperature);
    with_alpha(base, alpha(base) * live)
}

/// The 2px tick's colour: ember to HOT by temperature, fading with the
/// emission.
fn styled_tick(heat: f32, palette: &Palette) -> Color {
    let (live, temperature) = levels(heat);
    with_alpha(mix(palette.ember, palette.hot, temperature), live)
}

/// The haze beside an inferred finding: sea-glass at the resting alpha, up
/// by three quarters when the finding is HOT, and the afterimage's ghost
/// plate once the emission has drained.
fn styled_haze(heat: f32, palette: &Palette) -> Color {
    let (live, temperature) = levels(heat);
    let haze = with_alpha(
        palette.haze,
        alpha(palette.haze) * live * (1.0 + 0.75 * temperature),
    );
    mix(palette.afterimage_plate, haze, live)
}

/// The 2px edge of an inferred finding.
fn styled_edge(heat: f32, palette: &Palette) -> Color {
    let (live, temperature) = levels(heat);
    with_alpha(
        palette.haze_edge,
        alpha(palette.haze_edge) * live * (1.0 + 0.67 * temperature),
    )
}

/// A stated finding's decoration: the glyphs themselves emit.
///
/// The under-bloom is one flat tint composited over the emitter plate: a
/// decoration carries declarations, and a gradient is not one of them (the
/// spec's stated fallback — "the bloom becomes an inline text background
/// tint from the decoration").
fn stated_decoration(anchor: &Anchor, heat: f32, palette: &Palette) -> EditorDecoration {
    let ground = over(styled_plate(heat, palette), styled_bloom(heat, palette));
    let mut decls = vec![StyleDecl::Set(
        StyleKey::Color,
        PropertyValue::Color(Some(styled_glyph(heat, palette))),
    )];
    if alpha(ground) > 0.0 {
        decls.push(StyleDecl::Set(
            StyleKey::BackgroundColor,
            PropertyValue::Color(Some(ground)),
        ));
    }
    let mut decoration = EditorDecoration::default();
    decoration.range = anchor.range;
    decoration.style = Some(Style::from_decls(decls));
    decoration.gutter = Some(tick_mark(anchor, heat, palette));
    decoration
}

/// An inferred finding's decoration: the air beside the words emits, with
/// the 2px edge, while the glyphs stay ink.
fn inferred_decoration(anchor: &Anchor, heat: f32, palette: &Palette) -> EditorDecoration {
    // Drained: no phosphor, a flat ghost plate; live: the phosphor falls off
    // over the line as one tint.
    let ground = if levels(heat).0 <= 0.0 {
        palette.afterimage_plate
    } else {
        styled_haze(heat, palette)
    };
    let mut decoration = EditorDecoration::default();
    decoration.range = anchor.range;
    decoration.line_style = Some(Style::from_decls([StyleDecl::Set(
        StyleKey::BackgroundColor,
        PropertyValue::Color(Some(ground)),
    )]));
    decoration.gutter = Some(edge_mark(styled_edge(heat, palette)));
    decoration
}

/// The 2px heat tick in the gutter, beside the lines the finding covers.
fn tick_mark(_anchor: &Anchor, heat: f32, palette: &Palette) -> EditorGutterMark {
    edge_mark(styled_tick(heat, palette))
}

/// A bar in the gutter, beside the lines a finding covers: the mark fills the
/// editor's decoration strip (a decoration cannot carry a width of its own).
fn edge_mark(color: Color) -> EditorGutterMark {
    let mut mark = EditorGutterMark::default();
    mark.placement = EditorGutterPlacement::Lines;
    mark.style = Some(Style::from_decls([StyleDecl::Set(
        StyleKey::BackgroundColor,
        PropertyValue::Color(Some(color)),
    )]));
    mark
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tokens;

    /// A finding anchored to exact bytes.
    fn stated(text: &str, at: u64, len: u64) -> ReviewFindingView {
        ReviewFindingView {
            stated: true,
            text: text.to_owned(),
            location: Some(SourceLocation::bytes(at, at + len)),
        }
    }

    #[test]
    fn byte_positions_count_lines_and_utf16_columns() {
        let text = "one\ntw\u{00e9}\u{4e2d}\nthree";
        // 'o' of "one".
        assert_eq!(position_of(text, 0), EditorPosition::new(0, 0));
        // 't' of "two" (line 1, column 0).
        assert_eq!(position_of(text, 4), EditorPosition::new(1, 0));
        // Past the CJK glyph: two UTF-16 units, one each.
        let after = 4 + "tw\u{00e9}\u{4e2d}".len();
        assert_eq!(position_of(text, after), EditorPosition::new(1, 4));
        // 't' of "three".
        assert_eq!(
            position_of(text, "one\ntw\u{00e9}\u{4e2d}\n".len()),
            EditorPosition::new(2, 0)
        );
    }

    #[test]
    fn a_stated_finding_lights_its_quote_inside_its_paragraph_anchor() {
        let text = "# Plan\n\nFirst sentence. Second sentence.\n";
        let quote = "Second sentence.";
        let paragraph = text.find("First").unwrap();
        let finding = stated(
            quote,
            paragraph as u64,
            "First sentence. Second sentence.".len() as u64,
        );
        let range = finding_range(text, &finding).expect("a range");
        assert_eq!(
            range.start,
            EditorPosition::new(2, "First sentence. ".len() as u32)
        );
        assert_eq!(
            range.end,
            EditorPosition::new(2, "First sentence. Second sentence.".len() as u32)
        );
    }

    #[test]
    fn a_line_anchor_spans_its_lines_and_names_them() {
        let text = "a\nb\nc\nd\n";
        let finding = ReviewFindingView {
            stated: false,
            text: "because the middle lines say it".to_owned(),
            location: Some(SourceLocation::lines(2, 3)),
        };
        let range = finding_range(text, &finding).expect("a range");
        // From the first line's start to the last line's content's end.
        assert_eq!(range.start, EditorPosition::new(1, 0));
        assert_eq!(range.end, EditorPosition::new(2, 1));
        assert_eq!(finding_lines(&finding, text), Some((2, 3)));
    }

    #[test]
    fn the_heat_rises_cools_holds_and_drains() {
        let view = ReviewView {
            findings_anchored: vec![stated("q", 0, 1), stated("q", 0, 1)],
            ..ReviewView::default()
        };
        let text = "q";
        let mut e = Emission {
            anchors: resolve_anchors(&view, text),
            view: Some(view),
            tab_id: Some(1),
            arrived: Some(now()),
            focus: None,
            focus_ms: 0.0,
            focus_from: 0.0,
            cooling_since: vec![None, None],
            stale_ms: None,
            stale_sampled_ms: 0.0,
            drain_ms: AFTERIMAGE_MS,
            motion_until_ms: 0.0,
            appearance: true,
            pulse: false,
            now_ms: 0.0,
        };
        assert_eq!(heat_at(&e, 0, 0.0, false), 0.0);
        assert_eq!(heat_at(&e, 1, 0.0, false), 0.0);
        assert!((heat_at(&e, 0, IGNITE_MS, false) - 1.0).abs() < 0.001);
        assert!((heat_at(&e, 1, IGNITE_MS, false) - 1.0).abs() < 0.001);
        let cooled = heat_at(&e, 1, IGNITE_MS + COOL_MS, false);
        assert!((cooled - EMBER).abs() < 0.01, "cooled to {cooled}");
        e.focus = Some(1);
        e.focus_ms = 1000.0;
        assert_eq!(heat_at(&e, 1, 1000.0 + IGNITE_MS + COOL_MS, false), 1.0);
        e.cooling_since[0] = Some(Cooling {
            since: 1000.0,
            from: 1.0,
        });
        let losing = heat_at(&e, 0, 1000.0 + crate::ui::motion::COOL_TAU_MS, false);
        assert!(losing < 0.5 && losing > EMBER, "cooling from hot: {losing}");
        e.stale_ms = Some(2000.0);
        e.stale_sampled_ms = 2000.0;
        e.drain_ms = AFTERIMAGE_MS;
        assert_eq!(heat_at(&e, 1, 2000.0 + AFTERIMAGE_MS + 1.0, false), 0.0);
        e.stale_ms = None;
        e.focus = None;
        let stepped = heat_at(&e, 1, REDUCED_CROSSFADE_MS + 1.0, true);
        assert_eq!(stepped, EMBER);
    }

    /// A live result over `findings` stated findings, each anchored to "q",
    /// with nothing focused and nothing drained.
    fn live(findings: usize) -> Emission {
        let view = ReviewView {
            findings_anchored: vec![stated("q", 0, 1); findings],
            ..ReviewView::default()
        };
        Emission {
            anchors: resolve_anchors(&view, "q"),
            view: Some(view),
            tab_id: Some(1),
            arrived: Some(now()),
            focus: None,
            focus_ms: 0.0,
            focus_from: 0.0,
            cooling_since: vec![None; findings],
            stale_ms: None,
            stale_sampled_ms: 0.0,
            drain_ms: AFTERIMAGE_MS,
            motion_until_ms: 0.0,
            appearance: true,
            pulse: false,
            now_ms: 0.0,
        }
    }

    /// The heat of `e`'s finding `index` at each of `times`, asserting that
    /// it only ever falls from `from`, never above it and never below
    /// `floor`.
    fn assert_cools(e: &Emission, index: usize, times: [f32; 6], floor: f32) {
        let mut last = heat_at(e, index, times[0], false);
        for at in times[1..].iter().copied() {
            let heat = heat_at(e, index, at, false);
            assert!(heat <= last + 1e-6, "cooling rose: {heat} after {last}");
            assert!(heat >= floor - 1e-6, "cooling fell below {floor}: {heat}");
            last = heat;
        }
    }

    #[test]
    fn a_lit_finding_cools_from_hot_and_never_rises() {
        // Amendment 2, first case: ignition finished, so the focus left the
        // finding at 1.0 and cooling begins there.
        let mut e = live(1);
        e.focus = Some(0);
        e.focus_ms = 500.0;
        assert_eq!(heat_at(&e, 0, 1000.0, false), 1.0);
        let cooling = cooling_from(&e, 0, 1000.0, 1000.0, false);
        assert_eq!(
            cooling,
            Cooling {
                since: 1000.0,
                from: 1.0
            }
        );
        e.focus = None;
        e.cooling_since[0] = Some(cooling);
        assert!(
            heat_at(&e, 0, 1001.0, false) > 0.95,
            "the first frame after the focus leaves is still hot"
        );
        assert_cools(
            &e,
            0,
            [1000.0, 1001.0, 1016.0, 1100.0, 1420.0, 2260.0],
            EMBER,
        );
        assert!(
            (heat_at(&e, 0, 1000.0 + COOL_MS, false) - EMBER).abs() < 0.001,
            "a lit finding ends at EMBER"
        );
    }

    #[test]
    fn a_finding_losing_the_focus_mid_ignite_cools_from_its_partial_heat() {
        // Amendment 2, second case: the focus leaves half way up the rise, so
        // cooling starts at 0.5 — not at 1.0, and not from the rise again.
        let mut e = live(1);
        e.focus = Some(0);
        e.focus_ms = 955.0;
        assert!((heat_at(&e, 0, 1000.0, false) - 0.5).abs() < 1e-3);
        let cooling = cooling_from(&e, 0, 1000.0, 1000.0, false);
        assert!((cooling.from - 0.5).abs() < 1e-3, "{cooling:?}");
        e.focus = None;
        e.cooling_since[0] = Some(cooling);
        assert!(heat_at(&e, 0, 1000.0 + IGNITE_MS / 2.0, false) <= 0.5 + 1e-6);
        assert_cools(
            &e,
            0,
            [1000.0, 1001.0, 1016.0, 1100.0, 1420.0, 2260.0],
            EMBER,
        );
        assert!(
            (heat_at(&e, 0, 1000.0 + COOL_MS, false) - EMBER).abs() < 0.01,
            "it cools to EMBER, never through it"
        );
    }

    #[test]
    fn a_finding_losing_the_focus_below_ember_stays_where_it_is() {
        // Amendment 4: 9ms into the rise the heat is 0.10, and cooling's
        // target is min(0.10, EMBER) — it never rises to EMBER.
        let mut e = live(1);
        e.focus = Some(0);
        e.focus_ms = 991.0;
        let below = heat_at(&e, 0, 1000.0, false);
        assert!((below - 0.1).abs() < 1e-3, "{below}");
        let cooling = cooling_from(&e, 0, 1000.0, 1000.0, false);
        assert!((cooling.from - below).abs() < 1e-6);
        e.focus = None;
        e.cooling_since[0] = Some(cooling);
        for at in [1000.0, 1001.0, 1016.0, 1100.0, 1420.0, 2260.0] {
            assert!(
                (heat_at(&e, 0, at, false) - below).abs() < 1e-6,
                "a heat below EMBER never moves: {} at {at}",
                heat_at(&e, 0, at, false)
            );
        }
    }

    #[test]
    fn a_finding_taking_the_focus_again_ignites_from_the_heat_it_shows() {
        // The field rises from its current heat; the column does too, so
        // stepping back to a cooled finding never drops it to 0 first.
        let mut e = live(1);
        e.focus = Some(0);
        e.focus_ms = 1000.0;
        e.focus_from = EMBER;
        assert!((heat_at(&e, 0, 1000.0, false) - EMBER).abs() < 1e-6);
        let halfway = heat_at(&e, 0, 1000.0 + IGNITE_MS / 2.0, false);
        assert!(
            (halfway - (EMBER + (1.0 - EMBER) * 0.5)).abs() < 1e-4,
            "it rises from EMBER: {halfway}"
        );
        assert!((heat_at(&e, 0, 1000.0 + IGNITE_MS, false) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn a_stale_drain_never_brightens_a_still_rising_word() {
        let mut e = live(1);
        e.stale_ms = Some(20.0);
        e.stale_sampled_ms = 20.0;
        e.drain_ms = AFTERIMAGE_MS;
        let at_flip = heat_at(&e, 0, 20.0, false);
        assert!((at_flip - 20.0 / IGNITE_MS).abs() < 1e-4);
        // The arrival's rise would have reached 40/90 here; the drain
        // carries the light that was there at 20ms instead.
        let after = heat_at(&e, 0, 40.0, false);
        assert!(
            after < at_flip,
            "the drain only falls: {after} after {at_flip}"
        );
        assert!((after - at_flip * (1.0 - 20.0 / AFTERIMAGE_MS)).abs() < 1e-4);
    }

    #[test]
    fn a_stale_flip_starts_from_the_frame_on_screen_however_old_it_is() {
        // The result settled a minute ago: the last painted frame is old,
        // and the edit is now. The drain samples that frame and starts now —
        // the column must not snap to the afterimage because the sample
        // time is older than the drain.
        let mut e = live(1);
        e.now_ms = 60_000.0;
        e.stale_ms = Some(60_050.0);
        e.stale_sampled_ms = 60_000.0;
        e.drain_ms = AFTERIMAGE_MS;
        let displayed = heat_at(&e, 0, 60_000.0, false);
        let at_flip = heat_at(&e, 0, 60_050.0, false);
        assert!(
            (at_flip - displayed).abs() < 1e-6,
            "the flip frame is the frame on screen: {at_flip} vs {displayed}"
        );
        // The drain runs from the edit, not from the older sample.
        assert_eq!(heat_at(&e, 0, 60_050.0 + AFTERIMAGE_MS, false), 0.0);
        assert!(heat_at(&e, 0, 60_050.0 + AFTERIMAGE_MS / 2.0, false) > 0.0);
        assert!(
            heat_at(&e, 0, 60_000.0 + AFTERIMAGE_MS, false) > 0.0,
            "the drain ends after the edit, not after the sample"
        );
    }

    #[test]
    fn the_clock_paints_one_frame_at_the_end_of_a_motion() {
        let mut e = live(1);
        e.motion_until_ms = 1000.0;
        e.now_ms = 984.0;
        assert!(painting_end(&e, 1017.0), "the step past the end paints it");
        e.now_ms = 1017.0;
        assert!(
            !painting_end(&e, 1050.0),
            "a settled column stops repainting"
        );
        e.motion_until_ms = 0.0;
        assert!(!painting_end(&e, 5000.0), "no motion, no end frame");
    }

    #[test]
    fn the_reduced_motion_cooling_crossfades_and_never_rises() {
        // The spec's fallback for this class: one 100ms crossfade from the
        // heat on screen to the lower of EMBER and that heat.
        assert_eq!(cool_from(1.0, 0.0, true), 1.0);
        let mut last = 1.0;
        for ms in [1.0, 16.0, 50.0, REDUCED_CROSSFADE_MS] {
            let heat = cool_from(1.0, ms, true);
            assert!(heat <= last + 1e-6, "the crossfade only falls");
            last = heat;
        }
        assert!((last - EMBER).abs() < 1e-6, "it lands on EMBER: {last}");
        // Below EMBER the fallback holds the heat it has, as the full
        // motion does (Amendment 4).
        assert_eq!(cool_from(0.1, REDUCED_CROSSFADE_MS, true), 0.1);
    }

    #[test]
    fn the_reduced_arrival_crossfades_to_ember_without_a_flash() {
        // The reduced fallback for this class: one 100ms crossfade straight
        // to the ember level, never a rise to HOT first.
        let e = live(1);
        assert_eq!(heat_at(&e, 0, 0.0, true), 0.0);
        assert!(heat_at(&e, 0, REDUCED_CROSSFADE_MS / 4.0, true) <= EMBER);
        let mid = heat_at(&e, 0, REDUCED_CROSSFADE_MS / 2.0, true);
        assert!((mid - EMBER / 2.0).abs() < 1e-4, "half way to ember: {mid}");
        assert_eq!(heat_at(&e, 0, REDUCED_CROSSFADE_MS + 1.0, true), EMBER);
    }

    #[test]
    fn a_drained_stated_finding_is_neutral_ink_on_the_ghost_plate() {
        for palette in [&tokens::DARK, &tokens::LIGHT] {
            assert_eq!(styled_glyph(0.0, palette), palette.afterimage_ink);
            assert_eq!(styled_plate(0.0, palette), palette.afterimage_plate);
            assert_eq!(alpha(styled_bloom(0.0, palette)), 0.0);
            assert_eq!(alpha(styled_tick(0.0, palette)), 0.0);
            // At rest it is ember, and hot is hot.
            let ember_glyph = styled_glyph(EMBER, palette);
            assert_eq!(ember_glyph, ember_ink(palette));
            assert_eq!(styled_glyph(1.0, palette), palette.hot);
            // The resting bloom is the palette's ember bloom.
            assert_eq!(styled_bloom(EMBER, palette), palette.ember_bloom);
            assert_eq!(styled_tick(EMBER, palette), palette.ember);
        }
    }

    #[test]
    fn an_inferred_finding_hazes_the_air_and_keeps_the_glyphs_ink() {
        for palette in [&tokens::DARK, &tokens::LIGHT] {
            // At rest: the palette's haze, no glyph style at all.
            assert_eq!(
                alpha(styled_haze(EMBER, palette)),
                alpha(palette.haze),
                "the resting haze is the palette's"
            );
            assert!(
                alpha(styled_haze(1.0, palette)) > alpha(palette.haze),
                "HOT air hazes more"
            );
            let anchor = Anchor {
                range: EditorRange::new(EditorPosition::new(0, 0), EditorPosition::new(0, 1)),
                stated: false,
            };
            let decoration = inferred_decoration(&anchor, 1.0, palette);
            assert!(decoration.style.is_none(), "the glyphs stay ink");
            assert!(decoration.line_style.is_some(), "the line emits");
            assert!(decoration.gutter.is_some(), "with its edge");
        }
    }

    #[test]
    fn a_stated_decoration_carries_the_glyph_plate_bloom_and_tick() {
        for palette in [&tokens::DARK, &tokens::LIGHT] {
            let anchor = Anchor {
                range: EditorRange::new(EditorPosition::new(0, 0), EditorPosition::new(0, 1)),
                stated: true,
            };
            let hot = stated_decoration(&anchor, 1.0, palette);
            assert!(hot.style.is_some() && hot.gutter.is_some());
            assert!(hot.line_style.is_none(), "stated light is on the words");
            // The editor applies a decoration's *declarations*: a style the
            // editor cannot read is a style that never shows.
            assert!(
                !hot.style.as_ref().expect("a style").decls().is_empty(),
                "the span style carries declarations"
            );
            assert!(
                !hot.gutter
                    .as_ref()
                    .expect("a mark")
                    .style
                    .as_ref()
                    .expect("a mark style")
                    .decls()
                    .is_empty(),
                "the tick carries declarations"
            );
            let inferred = inferred_decoration(&anchor, 1.0, palette);
            assert!(
                !inferred
                    .line_style
                    .as_ref()
                    .expect("a line style")
                    .decls()
                    .is_empty(),
                "the haze carries declarations"
            );
            let drained = stated_decoration(&anchor, 0.0, palette);
            assert!(drained.style.is_some(), "the afterimage stays readable");
            assert!(drained.gutter.is_some());
        }
    }

    #[test]
    fn a_twin_decoration_draws_nothing_but_carries_a_style() {
        // The editor drops a decoration with no class, style or token from a
        // row's content, and a row's spans are only rebuilt when that content
        // changes: the twin has to carry a style, and it must draw nothing —
        // it comes before the finding's own decoration, whose declarations
        // then win.
        let anchor = Anchor {
            range: EditorRange::new(EditorPosition::new(0, 0), EditorPosition::new(0, 1)),
            stated: true,
        };
        let twin = twin_decoration(&anchor);
        assert_eq!(twin.range, anchor.range);
        assert!(twin.class.is_none() && twin.line_style.is_none() && twin.gutter.is_none());
        let decls = twin.style.as_ref().expect("a style").decls();
        assert_eq!(decls.len(), 1, "one declaration, and it is transparent");
        assert_eq!(
            decls[0],
            StyleDecl::Set(
                StyleKey::BackgroundColor,
                PropertyValue::Color(Some(Color::TRANSPARENT))
            )
        );
    }

    /// What each decoration declares, key by key.
    ///
    /// The editor replays a decoration's style through `Style::decls`, so the
    /// keys are the whole contract: a style built from a refinement has none
    /// and is dropped, and a colour declared as the wrong key (a glyph
    /// colour where the row's background belongs) draws nothing where the
    /// spec wants light. This is the regression guard for both.
    #[test]
    fn the_decorations_carry_the_declarations_the_editor_replays() {
        for palette in [&tokens::DARK, &tokens::LIGHT] {
            let anchor = Anchor {
                range: EditorRange::new(EditorPosition::new(0, 0), EditorPosition::new(0, 1)),
                stated: true,
            };

            let hot = stated_decoration(&anchor, 1.0, palette);
            let style = hot.style.as_ref().expect("a span style");
            let decls = style.decls();
            assert_eq!(decls.len(), 2, "{decls:?}");
            assert_eq!(
                decls[0],
                StyleDecl::Set(
                    StyleKey::Color,
                    PropertyValue::Color(Some(styled_glyph(1.0, palette)))
                )
            );
            assert!(
                matches!(
                    &decls[1],
                    StyleDecl::Set(StyleKey::BackgroundColor, PropertyValue::Color(Some(color)))
                        if alpha(*color) > 0.0
                ),
                "the under-bloom must be a visible span background: {decls:?}"
            );
            assert_eq!(styled_glyph(1.0, palette), palette.hot);

            // Drained: neutral ink on the ghost plate, still declared the
            // same way (readable, colourless).
            let drained = stated_decoration(&anchor, 0.0, palette);
            let decls = drained.style.as_ref().expect("a style").decls();
            assert_eq!(decls.len(), 2, "{decls:?}");
            assert_eq!(
                decls[0],
                StyleDecl::Set(
                    StyleKey::Color,
                    PropertyValue::Color(Some(palette.afterimage_ink))
                )
            );
            assert_eq!(
                decls[1],
                StyleDecl::Set(
                    StyleKey::BackgroundColor,
                    PropertyValue::Color(Some(palette.afterimage_plate))
                )
            );

            // The gutter tick alone, beside the lines it covers.
            let gutter = hot.gutter.as_ref().expect("a tick");
            assert_eq!(gutter.placement, EditorGutterPlacement::Lines);
            assert_eq!(
                gutter.style.as_ref().expect("a mark style").decls(),
                &[StyleDecl::Set(
                    StyleKey::BackgroundColor,
                    PropertyValue::Color(Some(styled_tick(1.0, palette)))
                )][..]
            );

            // An inferred finding: the air emits (the row's background and
            // the 2px gutter edge), the glyphs carry nothing.
            let inferred = inferred_decoration(&anchor, 1.0, palette);
            assert!(inferred.style.is_none(), "the glyphs stay ink");
            assert_eq!(
                inferred.line_style.as_ref().expect("a line style").decls(),
                &[StyleDecl::Set(
                    StyleKey::BackgroundColor,
                    PropertyValue::Color(Some(styled_haze(1.0, palette)))
                )][..]
            );
            let edge = inferred.gutter.as_ref().expect("an edge");
            assert_eq!(edge.placement, EditorGutterPlacement::Lines);
            assert_eq!(
                edge.style.as_ref().expect("a mark style").decls(),
                &[StyleDecl::Set(
                    StyleKey::BackgroundColor,
                    PropertyValue::Color(Some(styled_edge(1.0, palette)))
                )][..]
            );
        }
    }
}
