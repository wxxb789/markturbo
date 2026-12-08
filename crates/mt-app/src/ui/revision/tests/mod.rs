use super::*;
use std::time::Duration;

use nsh_engine::EngineConfig;
use nsh_testing::Headless;

mod decisions_and_keys;
mod layout_and_motion;
mod lifecycle_and_isolation;

pub(super) const PROBE_TEXT: &str = "compiles but no check\n";
pub(super) const OTHER_TEXT: &str = "draft but unchecked\n";
pub(super) const OTHER_CHANGES: &[(&str, &str, &str)] = &[
    ("Tighten the draft.", "draft but", "draft, but"),
    ("Name the state.", "unchecked", "checked"),
];
pub(super) const TWO_CHANGES: &[(&str, &str, &str)] = &[
    ("Tighten the promise.", "compiles but", "compiles, but"),
    ("Name the check.", "no check", "one check"),
];
pub(super) const REPLACEMENT_CHANGES: &[(&str, &str, &str)] = &[
    ("Another take.", "compiles, but", "compiles cleanly"),
    ("Second take.", "no check", "two checks"),
];
pub(super) const SCRIPT_LINE: &str = "<script>alert('proposal')</script>";

pub(super) fn tall_sides() -> (String, String) {
    let side = |word: &str| {
        (1..=20)
            .map(|line| format!("{word} line {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    (side("old"), side("new"))
}

pub(super) fn many_changes() -> (String, Vec<(String, String, String)>) {
    let source = (0..40).map(|index| format!("old {index}\n")).collect();
    let changes = (0..40)
        .map(|index| {
            (
                format!("Reason {index}."),
                format!("old {index}\n"),
                format!("new {index}\n"),
            )
        })
        .collect();
    (source, changes)
}

pub(super) fn present(state: &AppState, source: &str, changes: &[(&str, &str, &str)]) {
    use mt_core::review::{
        ByteRange, SourceSnapshot,
        revision::{RevisionChange, RevisionEdit, RevisionLimits, RevisionProposal},
    };
    let changes = changes
        .iter()
        .map(|&(reason, before, after)| {
            let start = source.find(before).expect("the old text is in the source") as u64;
            let range = ByteRange::new(start, start + before.len() as u64).expect("a range");
            RevisionChange::new(reason, vec![RevisionEdit::new(range, before, after)])
        })
        .collect();
    let proposal = RevisionProposal::validate(
        source,
        SourceSnapshot::new(0, 0),
        changes,
        RevisionLimits::default(),
    )
    .expect("a valid proposal");
    state.present_revision(proposal);
}

pub(super) fn open_probe_document(state: &AppState, text: &str) {
    state.new_document();
    if let Some(tab) = state.active_tab() {
        tab.text.set(SharedString::from(text.to_owned()));
    }
}

pub(super) fn bounds_of(screen: &nsh_testing::Screen, test_id: &str) -> Bounds<Points> {
    screen
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(test_id))
        .map(|node| node.bounds)
        .unwrap_or_else(|| panic!("no {test_id} on screen: {:?}", screen.texts()))
}

#[component]
pub(super) fn ProposalProbe() -> impl IntoElement {
    let state = AppState::new();
    open_probe_document(&state, PROBE_TEXT);
    present(&state, PROBE_TEXT, TWO_CHANGES);
    field(state, Language::English)
}

#[component]
pub(super) fn TallHunkProbe() -> impl IntoElement {
    let state = AppState::new();
    let (before, after) = tall_sides();
    let after = format!("{after}\n{SCRIPT_LINE}");
    let source = format!("{before}\n");
    open_probe_document(&state, &source);
    present(&state, &source, &[("Rewrite the block.", &before, &after)]);
    field(state, Language::English)
}

#[component]
pub(super) fn ManyHunksProbe() -> impl IntoElement {
    let state = AppState::new();
    let (source, changes) = many_changes();
    open_probe_document(&state, &source);
    let changes: Vec<(&str, &str, &str)> = changes
        .iter()
        .map(|(reason, before, after)| (reason.as_str(), before.as_str(), after.as_str()))
        .collect();
    present(&state, &source, &changes);
    field(state, Language::English)
}

pub(super) fn advance_frames(app: &mut Headless, total_ms: u64) {
    let mut moved = Duration::ZERO;
    let target = Duration::from_millis(total_ms);
    while moved < target {
        moved += app
            .next_frame(Duration::from_millis(100))
            .expect("advance frame");
    }
}

pub(super) fn manual_config<C: Component>() -> EngineConfig
where
    C::Props: Default,
{
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<C>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    config
}
