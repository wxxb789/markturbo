//! Lane 21-E: the env-gated frame-time probe.
//!
//! Goal 21's amendment 3 measures three scenarios on a production build with a
//! large document open in Split: the banner reveal, the sidebar's collapse and
//! expand, and the card enter and exit. Each is triggered 20 times, and the
//! metric is the interval between the display frames presented inside the
//! animation's own window (the motion token's duration), reported per scenario
//! as p50, p95 and max.
//!
//! The probe is inert unless `MT_FRAME_PROBE=1`: [`start`] reads one
//! environment variable and returns before anything else is scheduled.
//! Enabled, it writes one JSON report to `MT_FRAME_PROBE_OUT` and closes the
//! window when the sweep ends. The report is content-free: scenario names,
//! counts and milliseconds, never document text, paths or titles.
//!
//! Frames, not timers: [`request_animation_frame`] runs on the frame the
//! platform posts from the compositor (`DwmFlush` on Windows), with the frame's
//! own time. The surface writes the animated values in that tick and draws and
//! presents before the message loop handles the next one, so a draw or present
//! that overruns a refresh delays the next timestamp: one long interval is the
//! stall this probe exists to find. The timestamp is the frame's start, not the
//! `Present` call's completion, and a desktop that composes nothing feeds this
//! clock from animation deadlines instead; the runner
//! (`mt.py probe frame`) refuses a session whose `DwmFlush` median exceeds
//! 33 ms, so a non-presenting desktop cannot produce a report it would read.

use std::{
    cell::{Cell, RefCell},
    fs,
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use nsh_core::{
    element::{request_animation_frame, timer},
    prelude::*,
    time::{Instant, now},
};
use serde_json::{Value, json};

use crate::{
    state::{AppState, GuardChoice, GuardKind, GuardRequest, Pane, Tab, View},
    ui::{motion, tokens::Layout},
};

/// `1` turns the probe on; anything else leaves the app as it is.
const ENABLE_ENV: &str = "MT_FRAME_PROBE";
/// The report's path. Without it the probe does nothing, even when enabled.
const OUT_ENV: &str = "MT_FRAME_PROBE_OUT";
/// The amendment's repetition count per scenario.
const REPEATS: usize = 20;
/// Quiet time after a window before the next trigger: the unmeasured half of a
/// pair (a banner's exit, a card's leave) must settle first.
const GAP_MS: u64 = 120;
/// After Split is chosen: the 10,000-line document's first render and layout.
const SETTLE_MS: u64 = 1_500;
/// Longest wait for the document the app was launched with.
const READY_MS: u64 = 10_000;
/// The fixture the amendment names (`fixtures/perf/large-10k.md`). Fewer lines
/// means another document is open, so the measurement is not the one it names.
const LARGE_DOCUMENT_LINES: usize = 10_000;

/// One scenario of the amendment, and the window it is measured over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    BannerReveal,
    SidebarCollapse,
    SidebarExpand,
    CardEnter,
    CardExit,
}

impl Scenario {
    const ALL: [Scenario; 5] = [
        Scenario::BannerReveal,
        Scenario::SidebarCollapse,
        Scenario::SidebarExpand,
        Scenario::CardEnter,
        Scenario::CardExit,
    ];

    fn id(self) -> &'static str {
        match self {
            Scenario::BannerReveal => "banner-reveal",
            Scenario::SidebarCollapse => "sidebar-collapse",
            Scenario::SidebarExpand => "sidebar-expand",
            Scenario::CardEnter => "card-enter",
            Scenario::CardExit => "card-exit",
        }
    }

    /// The animation's own duration: the motion token the view animates with.
    fn window(self) -> Duration {
        let ms = match self {
            Scenario::BannerReveal | Scenario::CardEnter => motion::ENTER_MS,
            Scenario::CardExit => motion::EXIT_MS,
            Scenario::SidebarCollapse | Scenario::SidebarExpand => motion::RAIL_WIDEN_MS,
        };
        Duration::from_secs_f32(ms / 1000.0)
    }
}

/// One window while it is open: the trigger instant and the frames presented
/// inside the animation so far.
struct Window {
    scenario: Scenario,
    opened: Instant,
    frames: Vec<Instant>,
    /// The frame that presented the animation's final state was seen; one
    /// more frame measures what drawing and presenting it cost.
    closing: bool,
    /// That one more frame arrived, so the closing frame's cost is in the
    /// sample.
    trailing: bool,
}

/// A closed window's numbers. Intervals are in milliseconds between
/// consecutive presented frames; `None` when the window had no frame at all
/// (a hidden or locked desktop presents none).
struct ClosedWindow {
    scenario: Scenario,
    intervals_ms: Vec<f64>,
    first_frame_ms: Option<f64>,
    /// The trailing observation completed. A window closed by the next step's
    /// deadline instead is missing the cost of its closing frame and refuses
    /// the run rather than hiding it.
    complete: bool,
}

/// The window bookkeeping, split from the app so it is testable on its own.
#[derive(Default)]
struct Windows {
    open: Option<Window>,
    closed: Vec<ClosedWindow>,
}

impl Windows {
    fn begin(&mut self, scenario: Scenario, at: Instant) {
        self.close();
        self.open = Some(Window {
            scenario,
            opened: at,
            frames: Vec::new(),
            closing: false,
            trailing: false,
        });
    }

    /// Records a presented frame; whether it closed the window. A timestamp is
    /// a frame's start, so the interval ending at it measures the work of the
    /// frame before it. The window therefore keeps one trailing frame after
    /// the first one at or after the animation's duration: the interval to
    /// that trailing frame measures the closing frame's own draw and present,
    /// and a stall presenting the final state stays in the sample instead of
    /// being cut off at the boundary.
    fn record(&mut self, at: Instant) -> bool {
        let Some(window) = self.open.as_mut() else {
            return false;
        };
        if at < window.opened {
            return false;
        }
        window.frames.push(at);
        if window.closing {
            window.trailing = true;
            return true;
        }
        if at.saturating_duration_since(window.opened) >= window.scenario.window() {
            window.closing = true;
        }
        false
    }

    fn close(&mut self) {
        let Some(window) = self.open.take() else {
            return;
        };
        let first_frame_ms = window
            .frames
            .first()
            .map(|at| at.saturating_duration_since(window.opened).as_secs_f64() * 1000.0);
        let intervals_ms = window
            .frames
            .windows(2)
            .map(|pair| pair[1].saturating_duration_since(pair[0]).as_secs_f64() * 1000.0)
            .collect();
        self.closed.push(ClosedWindow {
            scenario: window.scenario,
            intervals_ms,
            first_frame_ms,
            complete: window.trailing,
        });
    }

    /// One entry per scenario, never pooled across them.
    fn scenarios(&self) -> Vec<Value> {
        Scenario::ALL
            .into_iter()
            .map(|scenario| {
                let windows: Vec<&ClosedWindow> = self
                    .closed
                    .iter()
                    .filter(|window| window.scenario == scenario)
                    .collect();
                let mut intervals: Vec<f64> = windows
                    .iter()
                    .flat_map(|window| window.intervals_ms.iter().copied())
                    .collect();
                let mut first_frames: Vec<f64> = windows
                    .iter()
                    .filter_map(|window| window.first_frame_ms)
                    .collect();
                json!({
                    "scenario": scenario.id(),
                    "window_ms": rounded(scenario.window().as_secs_f64() * 1000.0),
                    "windows": windows.len(),
                    "windows_with_frames": windows
                        .iter()
                        .filter(|window| window.first_frame_ms.is_some())
                        .count(),
                    "windows_incomplete": windows
                        .iter()
                        .filter(|window| !window.complete)
                        .count(),
                    "frames": frames(&windows),
                    "interval_ms": stats(&mut intervals),
                    "first_frame_ms": stats(&mut first_frames),
                })
            })
            .collect()
    }
}

/// The frames the windows drew (one more than their intervals).
fn frames(windows: &[&ClosedWindow]) -> usize {
    windows
        .iter()
        .map(|window| {
            if window.first_frame_ms.is_some() {
                window.intervals_ms.len() + 1
            } else {
                0
            }
        })
        .sum()
}

/// `p50`, `p95` and `max` by nearest rank, the tooling's percentile rule
/// (`.harness/markturbo_tools/metrics.py`). Empty: all `null`.
fn stats(values: &mut [f64]) -> Value {
    if values.is_empty() {
        return json!({"p50": Value::Null, "p95": Value::Null, "max": Value::Null});
    }
    values.sort_by(|a, b| a.total_cmp(b));
    json!({
        "p50": rounded(nearest_rank(values, 0.50)),
        "p95": rounded(nearest_rank(values, 0.95)),
        "max": rounded(values[values.len() - 1]),
    })
}

/// The nearest-rank percentile of `sorted`.
fn nearest_rank(sorted: &[f64], quantile: f64) -> f64 {
    let rank = (quantile * sorted.len() as f64).ceil() as usize;
    sorted[rank.saturating_sub(1).min(sorted.len() - 1)]
}

fn rounded(ms: f64) -> f64 {
    (ms * 100.0).round() / 100.0
}

/// The probe's run: the app it drives, the report's path, and the windows.
struct Probe {
    state: AppState,
    out: PathBuf,
    layout: Cell<&'static str>,
    narrow: Cell<bool>,
    windows: RefCell<Windows>,
    /// A frame request is pending; the chain re-arms itself while a window is
    /// open.
    requested: Cell<bool>,
}

impl Probe {
    fn begin(self: &Rc<Self>, scenario: Scenario) {
        self.windows.borrow_mut().begin(scenario, now());
        self.request_frame();
    }

    fn request_frame(self: &Rc<Self>) {
        if self.requested.replace(true) {
            return;
        }
        let probe = self.clone();
        // Bound to the app's owner, like every other frame chain in the app,
        // so the request outlives whichever task or callback asked for it.
        self.state
            .owned(|| request_animation_frame(move |at| probe.frame(at)));
    }

    fn frame(self: &Rc<Self>, at: Instant) {
        self.requested.set(false);
        let closed = self.windows.borrow_mut().record(at);
        if closed {
            self.windows.borrow_mut().close();
        }
        if self.windows.borrow().open.is_some() {
            self.request_frame();
        }
    }

    fn close_last_window(&self) {
        self.windows.borrow_mut().close();
    }

    fn finish(&self) {
        self.write_report(&self.report());
        self.state.request_quit();
    }

    /// Writes one report, making its directory and naming a write failure.
    fn write_report(&self, report: &Value) {
        if let Some(parent) = self
            .out
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            let _ = fs::create_dir_all(parent);
        }
        let bytes = match serde_json::to_vec_pretty(report) {
            Ok(bytes) => bytes,
            Err(error) => {
                log::error!("frame probe: cannot encode the report: {error}");
                return;
            }
        };
        match fs::write(&self.out, &bytes) {
            Ok(()) => log::info!("frame probe: wrote {}", self.out.display()),
            Err(error) => log::error!("frame probe: cannot write {}: {error}", self.out.display()),
        }
    }

    fn report(&self) -> Value {
        let size = window();
        let windows = self.windows.borrow();
        let intervals: usize = windows
            .closed
            .iter()
            .map(|window| window.intervals_ms.len())
            .sum();
        let incomplete = windows
            .closed
            .iter()
            .filter(|window| !window.complete)
            .count();
        json!({
            "schema": "markturbo-frame-probe/1",
            "repeats": REPEATS,
            "layout": self.layout.get(),
            "window_pt": [rounded(f64::from(size.width.0)), rounded(f64::from(size.height.0))],
            "document": self.document(),
            // A frame deadline can run one frame per animation without a
            // compositor; only a non-empty interval in a session the runner's
            // composition preflight accepted proves two display frames.
            "intervals": intervals,
            "presented": intervals > 0,
            "incomplete": incomplete,
            "scenarios": windows.scenarios(),
        })
    }

    /// Content-free facts about the open document: its line count, and the
    /// view it is shown in. No path, title or text.
    fn document(&self) -> Value {
        let Some(tab) = self.state.active_tab() else {
            return json!({"lines": 0, "view": "none"});
        };
        let lines = tab.text.get_untracked().lines().count();
        let view = match tab.pane.get_untracked().view() {
            View::Edit => "edit",
            View::Split => "split",
            View::Preview => "preview",
        };
        json!({"lines": lines, "view": view})
    }

    /// Why the sweep could not run, so a report says it rather than showing
    /// empty numbers.
    fn block(&self, reason: &'static str) {
        let report = json!({
            "schema": "markturbo-frame-probe/1",
            "repeats": REPEATS,
            "blocked": reason,
        });
        self.write_report(&report);
        log::warn!("frame probe: blocked ({reason})");
        self.state.request_quit();
    }
}

/// Env-gated entry: does nothing unless `MT_FRAME_PROBE=1` and
/// `MT_FRAME_PROBE_OUT` name where the report goes.
pub(crate) fn start(state: &AppState) {
    let Some(out) = enabled_report_path() else {
        return;
    };
    let probe = Rc::new(Probe {
        state: state.clone(),
        out,
        layout: Cell::new("unknown"),
        narrow: Cell::new(false),
        windows: RefCell::new(Windows::default()),
        requested: Cell::new(false),
    });
    state.spawn_task(sweep(probe));
}

/// The report's path when the probe is enabled, `None` otherwise.
fn enabled_report_path() -> Option<PathBuf> {
    enabled_report_path_from(environment)
}

/// One environment variable, as the app sees it.
fn environment(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name)
}

fn enabled_report_path_from(
    variable: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    let enabled = variable(ENABLE_ENV).is_some_and(|value| value == "1");
    if !enabled {
        return None;
    }
    let out = variable(OUT_ENV)?;
    if out.is_empty() {
        log::warn!("frame probe: {ENABLE_ENV}=1 but {OUT_ENV} is empty");
        return None;
    }
    Some(PathBuf::from(out))
}

/// The three scenarios, in the amendment's order, on the app's own state.
async fn sweep(probe: Rc<Probe>) {
    let Some(tab) = wait_for_document(&probe).await else {
        probe.block("no_document");
        return;
    };
    probe.state.set_pane(tab.id, Pane::Split);
    sleep(SETTLE_MS).await;
    if tab_of(&probe.state, tab.id).map(|tab| tab.pane.get_untracked()) != Some(Pane::Split) {
        probe.block("split_not_applied");
        return;
    }
    let width = crate::ui::shell::client_width_now();
    let layout = Layout::of(width);
    probe.layout.set(match layout {
        Layout::Wide => "wide",
        Layout::Medium => "medium",
        Layout::Narrow => "narrow",
    });
    probe.narrow.set(layout.field_overlays());
    let lines = tab.text.get_untracked().lines().count();
    if lines < LARGE_DOCUMENT_LINES {
        probe.block("document_too_small");
        return;
    }
    // Whatever the profile left open would otherwise start the first
    // window from a mid-animation value.
    probe.state.guard.set(None);
    // Unfolded, so the sweep's first collapse animates.
    set_sidebar(&probe, true);
    if let Some(tab) = tab_of(&probe.state, tab.id) {
        tab.conflict.set(false);
    }
    // The forced unfold above is not a measured window; let it settle.
    sleep(duration(motion::RAIL_WIDEN_MS).as_millis() as u64 + GAP_MS).await;

    run_steps(&probe, tab.id).await;

    probe.close_last_window();
    probe.finish();
}

/// The startup document: the tab the launch argument opened.
async fn wait_for_document(probe: &Probe) -> Option<Tab> {
    let mut waited = 0;
    loop {
        if let Some(tab) = probe
            .state
            .active_tab()
            .filter(|tab| !tab.text.get_untracked().is_empty())
        {
            return Some(tab);
        }
        if waited >= READY_MS {
            return None;
        }
        sleep(50).await;
        waited += 50;
    }
}

/// One trigger of the sweep. The boolean is the direction: a banner reveal,
/// a sidebar expand, a card enter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Banner(bool),
    Sidebar(bool),
    Card(bool),
}

impl Step {
    /// The window this step opens; `None` for the unmeasured half of a pair
    /// (a banner's close).
    fn scenario(self) -> Option<Scenario> {
        match self {
            Step::Banner(true) => Some(Scenario::BannerReveal),
            Step::Banner(false) => None,
            Step::Sidebar(false) => Some(Scenario::SidebarCollapse),
            Step::Sidebar(true) => Some(Scenario::SidebarExpand),
            Step::Card(true) => Some(Scenario::CardEnter),
            Step::Card(false) => Some(Scenario::CardExit),
        }
    }

    /// How long the app needs before the next step may begin. Every measured
    /// window lasts its token; the banner's close is the one unmeasured
    /// animation, and it lasts `EXIT_MS`.
    fn settle(self) -> Duration {
        self.scenario()
            .map_or(duration(motion::EXIT_MS), Scenario::window)
    }
}

/// The amendment's sequence: 20 of each named trigger, pairs adjacent so
/// every measured window starts from a settled opposite state.
fn steps() -> impl Iterator<Item = Step> {
    (0..REPEATS).flat_map(|_| {
        [
            Step::Banner(true),
            Step::Banner(false),
            Step::Sidebar(false),
            Step::Sidebar(true),
            Step::Card(true),
            Step::Card(false),
        ]
    })
}

async fn run_steps(probe: &Rc<Probe>, tab_id: u64) {
    let guard = probe.state.owned(|| GuardRequest {
        kind: GuardKind::CloseTab(tab_id),
        choice: signal(GuardChoice::Cancel),
        busy: signal(false),
        notice: signal(None),
        overwrite: None,
    });
    for step in steps() {
        // A stall can leave the previous window open past its step; close it
        // before the next trigger so its exit frames never join this window.
        probe.close_last_window();
        if let Some(scenario) = step.scenario() {
            probe.begin(scenario);
        }
        match step {
            Step::Banner(open) => {
                if let Some(tab) = tab_of(&probe.state, tab_id) {
                    tab.conflict.set(open);
                }
            }
            Step::Sidebar(open) => set_sidebar(probe, open),
            Step::Card(true) => probe.state.guard.set(Some(guard.clone())),
            Step::Card(false) => probe.state.guard_cancel(),
        }
        match step.scenario() {
            // The window closes on its own once the trailing frame lands; a
            // window that never does is kept as incomplete, not silently cut.
            Some(scenario) => await_window(probe, scenario.window()).await,
            None => sleep(step.settle().as_millis() as u64).await,
        }
        sleep(GAP_MS).await;
    }
}

/// Waits for the probe's window to close on its trailing frame. Past a generous
/// deadline it closes it anyway; the window is then reported incomplete and
/// the runner refuses the run, so a stall cannot disappear from the sample.
async fn await_window(probe: &Rc<Probe>, window: Duration) {
    let deadline = now() + window + Duration::from_millis(GAP_MS + 1_000);
    while probe.windows.borrow().open.is_some() && now() < deadline {
        sleep(10).await;
    }
    probe.close_last_window();
}

/// The sidebar's open state through the same signal its Ctrl+B path flips: the
/// push signal above the narrow breakpoint, the overlay below it.
fn set_sidebar(probe: &Probe, open: bool) {
    if probe.narrow.get() {
        probe.state.sidebar_overlay.set(open);
    } else {
        probe.state.set_sidebar_open(open);
    }
}

fn duration(ms: f32) -> Duration {
    Duration::from_secs_f32(ms / 1000.0)
}

/// The tab with `id`, without subscribing: the sweep runs outside a render.
fn tab_of(state: &AppState, id: u64) -> Option<Tab> {
    state
        .tabs
        .get_untracked()
        .into_iter()
        .find(|tab| tab.id == id)
}

async fn sleep(milliseconds: u64) {
    timer(Duration::from_millis(milliseconds)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, ms: f64) -> Instant {
        base + Duration::from_secs_f64(ms / 1000.0)
    }

    #[test]
    fn nearest_rank_is_the_tooling_rule() {
        let values = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(nearest_rank(&values, 0.50), 3.0);
        assert_eq!(nearest_rank(&values, 0.95), 5.0);
        assert_eq!(nearest_rank(&values, 1.0), 5.0);
        assert_eq!(nearest_rank(&values[..1], 0.50), 1.0);
    }

    #[test]
    fn stats_report_null_without_samples() {
        let mut empty: Vec<f64> = Vec::new();
        let value = stats(&mut empty);
        assert_eq!(value["p50"], Value::Null);
        assert_eq!(value["max"], Value::Null);
    }

    #[test]
    fn a_window_keeps_one_trailing_frame_after_its_duration() {
        let mut windows = Windows::default();
        let start = Instant::now();
        windows.begin(Scenario::BannerReveal, start);
        // 200 ms window, one frame every 16 ms: 16, 32 … 224. The frame at
        // 208 ms is the closing one; 224 measures what presenting it cost.
        for step in 1..=20 {
            let closed = windows.record(at(start, f64::from(step) * 16.0));
            if closed {
                break;
            }
        }
        windows.close();
        let closed = &windows.closed;
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].scenario, Scenario::BannerReveal);
        // Frames at 16, 32, …, 224 ms: fourteen, so thirteen intervals.
        assert_eq!(closed[0].intervals_ms.len(), 13);
        assert!(
            closed[0].complete,
            "the trailing frame measured the closing frame"
        );
        assert!(
            closed[0]
                .intervals_ms
                .iter()
                .all(|ms| (*ms - 16.0).abs() < 1e-6)
        );
        assert_eq!(closed[0].first_frame_ms, Some(16.0));
    }

    #[test]
    fn a_window_with_no_frame_is_counted_and_reports_no_numbers() {
        let mut windows = Windows::default();
        windows.begin(Scenario::CardEnter, Instant::now());
        windows.close();
        let report = windows.scenarios();
        let entry = report
            .iter()
            .find(|entry| entry["scenario"] == "card-enter")
            .expect("the card window is reported");
        assert_eq!(entry["windows"], 1);
        assert_eq!(entry["windows_with_frames"], 0);
        assert_eq!(entry["windows_incomplete"], 1);
        assert_eq!(entry["frames"], 0);
        assert_eq!(entry["interval_ms"]["p95"], Value::Null);
    }

    #[test]
    fn scenarios_are_never_pooled() {
        let mut windows = Windows::default();
        let start = Instant::now();
        for scenario in [Scenario::BannerReveal, Scenario::CardExit] {
            windows.begin(scenario, start);
            windows.record(at(start, 1.0));
            windows.record(at(start, 3.0));
            windows.record(at(start, 5.0));
            windows.close();
        }
        let report = windows.scenarios();
        let banner = report
            .iter()
            .find(|entry| entry["scenario"] == "banner-reveal")
            .expect("banner entry");
        let card = report
            .iter()
            .find(|entry| entry["scenario"] == "card-exit")
            .expect("card entry");
        // Each window contributed its own two 2 ms intervals, not a pooled set.
        assert_eq!(banner["frames"], 3);
        assert_eq!(card["frames"], 3);
        assert_eq!(banner["interval_ms"]["max"], 2.0);
        assert_eq!(card["interval_ms"]["max"], 2.0);
        assert_eq!(banner["window_ms"], 200.0);
        assert_eq!(card["window_ms"], 150.0);
    }

    #[test]
    fn the_sweep_is_off_by_default() {
        assert_eq!(
            enabled_report_path_from(|_| None),
            None,
            "an unset environment leaves the app alone"
        );
        assert_eq!(
            enabled_report_path_from(|name| match name {
                ENABLE_ENV => Some("0".into()),
                OUT_ENV => Some("report.json".into()),
                _ => None,
            }),
            None,
            "only 1 enables it"
        );
        assert_eq!(
            enabled_report_path_from(|name| match name {
                ENABLE_ENV => Some("1".into()),
                _ => None,
            }),
            None,
            "no output path, no run"
        );
        assert_eq!(
            enabled_report_path_from(|name| match name {
                ENABLE_ENV => Some("1".into()),
                OUT_ENV => Some("report.json".into()),
                _ => None,
            }),
            Some(PathBuf::from("report.json"))
        );
    }

    #[test]
    fn the_window_is_the_motion_token() {
        assert_eq!(Scenario::BannerReveal.window(), duration(motion::ENTER_MS));
        assert_eq!(Scenario::CardEnter.window(), duration(motion::ENTER_MS));
        assert_eq!(Scenario::CardExit.window(), duration(motion::EXIT_MS));
        assert_eq!(
            Scenario::SidebarCollapse.window(),
            duration(motion::RAIL_WIDEN_MS)
        );
        assert_eq!(
            Scenario::SidebarExpand.window(),
            duration(motion::RAIL_WIDEN_MS)
        );
    }

    #[test]
    fn the_sweep_triggers_each_named_scenario_twenty_times() {
        let steps: Vec<Step> = steps().collect();
        assert_eq!(steps.len(), REPEATS * 6);
        for scenario in Scenario::ALL {
            assert_eq!(
                steps
                    .iter()
                    .filter(|step| step.scenario() == Some(scenario))
                    .count(),
                REPEATS,
                "{} is measured {REPEATS} times",
                scenario.id()
            );
        }
        // The banner's close is the one trigger with no window of its own; it
        // still waits out the exit before the next reveal.
        assert_eq!(
            steps
                .iter()
                .filter(|step| **step == Step::Banner(false))
                .count(),
            REPEATS
        );
        assert_eq!(Step::Banner(false).settle(), duration(motion::EXIT_MS));
        assert_eq!(Step::Card(false).settle(), duration(motion::EXIT_MS));
    }
}
