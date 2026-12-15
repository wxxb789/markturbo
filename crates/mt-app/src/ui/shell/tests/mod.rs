use std::sync::Arc;
use std::time::{Duration, Instant};

use mt_core::credentials::CredentialVault;
use mt_core::settings::Language;
use nsh_core::Points;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{Headless, LayoutNode};

use super::*;
use crate::state::{AppState, GuardChoice, Pane, ReviewUnavailable};
use crate::test_vault::NoStore;
use crate::ui::test_support::{press_and_catch_up, probe_file};
use crate::ui::{document, motion, notices, settings, tokens, tokens::Layout, welcome};

mod banners;
mod dock_and_layout;
mod editing;
mod fullscreen;
mod modals_and_focus;
mod picker_focus;
mod retention;
mod status;

/// The document the probes open: a heading on its first line, so the
/// first glyph the column draws is known.
fn probe_path() -> std::path::PathBuf {
    probe_file("shell", "plan.md", || {
        let mut text = String::from("# Release plan\n\nDescribe the next release.\n");
        for index in 4..12 {
            text.push_str(&format!("line {index}\n"));
        }
        text
    })
}

/// A control the test presses: a small box above the shell that runs
/// `act` on the state.
fn control(
    id: &'static str,
    state: &AppState,
    act: impl Fn(&AppState) + 'static,
) -> impl IntoElement {
    let state = state.clone();
    view()
        .test_id(id)
        .w(px(8.0))
        .h(px(8.0))
        .on_press(move || act(&state))
}

/// Sets the active tab's pane.
fn pane(state: &AppState, pane: Pane) {
    if let Some(tab) = state.active_tab() {
        state.set_pane(tab.id, pane);
    }
}

fn recovered_record() -> mt_core::recovery::RecoveredRecord {
    use mt_core::{
        document::io::{FileStamp, Newline, SourceIdentity},
        recovery::{RecoveredRecord, RecoveryKey, RecoveryMetadata, RecoveryRecord},
    };
    RecoveredRecord {
        record: RecoveryRecord {
            key: RecoveryKey::for_document_id("shell-undo-probe"),
            text: "Recovered text".to_owned(),
            metadata: RecoveryMetadata {
                source_path: None,
                encoding_name: "UTF-8".to_owned(),
                had_bom: false,
                newline: Newline::Lf,
                original_stamp: FileStamp {
                    modified: None,
                    len: 0,
                    digest: [0; 32],
                    object_id: None,
                },
                source_identity: SourceIdentity::Regular,
                decode_had_errors: false,
            },
            checkpointed_at: std::time::SystemTime::UNIX_EPOCH,
            revision: None,
        },
        source_conflicted: false,
    }
}

fn second_recovered_record() -> mt_core::recovery::RecoveredRecord {
    let mut record = recovered_record();
    record.record.key = mt_core::recovery::RecoveryKey::for_document_id("shell-undo-probe-2");
    record
}

/// What the app's own last focus move handed the keyboard to, as text a
/// test can read: one signal per app, so parallel lib tests never share
/// a focus record.
fn focus_trace_text(state: &AppState) -> impl IntoElement {
    let state = state.clone();
    text(move || match state.focus_last.get() {
        Some(target) => format!("focus: {target:?}"),
        None => "focus: none".to_owned(),
    })
}

/// The shell at `layout` with the fixture open, under controls that open
/// and close the review and pick the pane. The pane is chosen by the
/// test, never left to the default.
fn probe(layout: Layout) -> impl IntoElement {
    let state = AppState::new();
    if let Some(parent) = probe_path().parent() {
        state.open_folder(parent.to_path_buf());
    }
    state.open_file(probe_path());
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(focus_trace_text(&state))
        .child(
            view()
                .flex_row()
                .child(control("probe-review-open", &state, |state| {
                    state.review_open.set(true)
                }))
                .child(control("probe-review-close", &state, |state| {
                    state.review_open.set(false)
                }))
                .child(control("probe-source", &state, |state| {
                    pane(state, Pane::Source)
                }))
                .child(control("probe-split", &state, |state| {
                    pane(state, Pane::Split)
                }))
                .child(control("probe-preview", &state, |state| {
                    pane(state, Pane::Preview)
                }))
                .child(control("probe-dirty", &state, |state| {
                    if let Some(tab) = state.active_tab() {
                        tab.dirty.set(true);
                    }
                }))
                .child(control("probe-guard", &state, |state| {
                    if let Some(tab) = state.active_tab() {
                        state.request_close_tab(tab.id);
                    }
                }))
                .child(control("probe-forget-focus", &state, |state| {
                    state.focus_last.set(None);
                }))
                .child(control("probe-discard-recovered", &state, |state| {
                    state.discard_recovered(&recovered_record());
                })),
        )
        .child(shell(state, Language::English, layout))
}

#[component]
fn WideProbe() -> impl IntoElement {
    probe(Layout::Wide)
}

#[component]
fn NarrowProbe() -> impl IntoElement {
    probe(Layout::Narrow)
}

/// The shell with nothing open: the welcome.
#[component]
fn WelcomeProbe() -> impl IntoElement {
    shell(AppState::new(), Language::English, Layout::Wide)
}

#[component]
fn RecoveryBannerProbe() -> impl IntoElement {
    let state = AppState::new();
    view()
        .w_full()
        .h(relative(1.0))
        .child(control("probe-show-recovery", &state, move |state| {
            state.recovery_records.set(vec![recovered_record()]);
        }))
        .child(shell(state, Language::English, Layout::Wide))
}

#[component]
fn ConflictBannerProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let other = state.active.get().expect("untitled tab");
    let dir = tempfile::tempdir().expect("conflict fixture directory");
    let path = dir.path().join("conflict.md");
    std::fs::write(&path, "Original buffer").expect("write fixture");
    state.open_file(path.clone());
    view()
        .w_full()
        .h(relative(1.0))
        .child(control("probe-conflict", &state, move |state| {
            let _keep_file = &dir;
            std::fs::write(&path, "Updated disk contents").expect("external write");
            state.active_tab().expect("file tab").conflict.set(true);
        }))
        .child(control("probe-switch-tab", &state, move |state| {
            let next = if state.active.get() == Some(other) {
                state.tabs.get().last().expect("file tab").id
            } else {
                other
            };
            state.set_active(next);
        }))
        .child(control("probe-close-other-tab", &state, move |state| {
            state.request_close_tab(other);
        }))
        .child(control("probe-preview", &state, |state| {
            if let Some(tab) = state.active_tab() {
                state.set_pane(tab.id, Pane::Preview);
            }
        }))
        .child(control("probe-web", &state, |state| {
            if let Some(tab) = state.active_tab() {
                state.set_pane(tab.id, Pane::Web);
            }
        }))
        .child(control("probe-rail-switch", &state, move |state| {
            let next = if state.active.get() == Some(other) {
                state.tabs.get().last().expect("file tab").id
            } else {
                other
            };
            state.set_active(next);
            state.focus_editor();
        }))
        .child(focus_trace_text(&state))
        .child(shell(state, Language::English, Layout::Wide))
}

fn present_revision_over_probe(state: &AppState) {
    use mt_core::review::{
        ByteRange, SourceSnapshot,
        revision::{RevisionChange, RevisionEdit, RevisionLimits, RevisionProposal},
    };
    let text = state
        .active_tab()
        .expect("the probe document")
        .text
        .get()
        .to_string();
    let before = "Describe the next release.";
    let start = text.find(before).expect("the probe's paragraph") as u64;
    let range = ByteRange::new(start, start + before.len() as u64).expect("a range");
    let proposal = RevisionProposal::validate(
        &text,
        SourceSnapshot::new(0, 0),
        vec![RevisionChange::new(
            "Name the first release.",
            vec![RevisionEdit::new(
                range,
                before,
                "Describe the first release.",
            )],
        )],
        RevisionLimits::default(),
    )
    .expect("a valid proposal");
    state.present_revision(proposal);
}

fn assert_action_whole(app: &Headless, action: &str) {
    assert_action_whole_in(app, "field", action);
}

fn assert_action_whole_in(app: &Headless, container: &str, action: &str) {
    let field = node(app, container).bounds;
    let selector = format!("id:{action}");
    let target = app
        .screen()
        .press_target(&selector)
        .expect("a selector")
        .unwrap_or_else(|| panic!("`{action}` is not pressable in `{container}`"));
    let control = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.id == target)
        .expect("the press target is laid out");
    assert!(
        control.bounds.origin.x.0 >= field.origin.x.0
            && control.bounds.origin.x.0 + control.bounds.size.width.0
                <= field.origin.x.0 + field.size.width.0,
        "`{action}` at {:?} is not whole inside `{container}` {field:?}",
        control.bounds
    );
}

fn assert_text_whole_in(app: &Headless, container: &str, label: &str) {
    let field = node(app, container).bounds;
    let nodes = app.screen().layout_nodes();
    let matching: Vec<_> = nodes
        .iter()
        .filter(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.text.as_str() == label)
        })
        .collect();
    assert!(!matching.is_empty(), "no `{label}` text on screen");
    for control in matching {
        assert!(
            control.bounds.origin.x.0 >= field.origin.x.0
                && control.bounds.origin.x.0 + control.bounds.size.width.0
                    <= field.origin.x.0 + field.size.width.0,
            "`{label}` at {:?} is not whole inside `{container}` {field:?}",
            control.bounds
        );
    }
}

fn file_probe() -> Headless {
    let mut config = EngineConfig::new(
        nsh_testing::windowed_root::<ConflictBannerProbe>().tokens(tokens::theme()),
    );
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(config).expect("start the probe");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("the probe's window");
    app.wait_for_within("text:Original buffer", std::time::Duration::from_secs(20))
        .expect("file loaded");
    app
}

fn conflict_probe() -> Headless {
    let mut app = file_probe();
    press_and_catch_up(&mut app, "id:probe-conflict");
    app.wait_for_within("id:conflict-banner", std::time::Duration::from_secs(20))
        .expect("conflict banner");
    app
}

fn start(root: Root, width: f32) -> Headless {
    let mut app = Headless::start(EngineConfig::new(root.tokens(tokens::theme()))).expect("start");
    app.set_viewport(nsh_core::Size::new(Points(width), Points(900.0)))
        .expect("the probe's window");
    app.wait_for("label:Markdown source")
        .expect("the source editor");
    press(&mut app, "probe-source");
    app
}

fn press(app: &mut Headless, id: &str) {
    app.press(&format!("id:{id}"))
        .unwrap_or_else(|why| panic!("press `{id}`: {why}"));
    app.settle();
}

/// The first view with test id `id`, as laid out.
fn node(app: &Headless, id: &str) -> LayoutNode {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no `{id}` on screen: {:?}", app.screen().texts()))
}

fn recovery_probe() -> Headless {
    let mut config = EngineConfig::new(
        nsh_testing::windowed_root::<RecoveryBannerProbe>().tokens(tokens::theme()),
    );
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(config).expect("start the probe");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("the probe's window");
    app
}

fn capture_batches(app: &mut Headless) -> std::sync::mpsc::Receiver<Vec<nsh_core::MountItem>> {
    let (send, receive) = std::sync::mpsc::channel();
    app.observe(move |_, batch| {
        let _ = send.send(batch.items.clone());
    });
    receive
}

/// Waits until the conflict banner slot's height follows the tab the
/// press switched to, applying the switch's own batches.
fn wait_for_banner_open(app: &mut Headless, expected_open: bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        app.catch_up();
        let open = app
            .screen()
            .layout_nodes()
            .iter()
            .find(|node| node.test_id.as_deref() == Some("conflict-banner-slot"))
            .is_some_and(|node| node.bounds.size.height.0 > 0.0);
        if open == expected_open {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the conflict banner never followed the tab: {:?}",
            app.screen().texts()
        );
        app.next_change(std::time::Duration::from_millis(25))
            .expect("pump the switch");
    }
}

fn binding_nodes(items: &[nsh_core::MountItem], id: nsh_core::NodeId) -> Vec<u32> {
    items
        .iter()
        .find_map(|item| match item {
            nsh_core::MountItem::AnimationBindings { id: view, bindings } if *view == id => {
                Some(bindings.iter().map(|(_, node)| *node).collect())
            }
            _ => None,
        })
        .expect("animation bindings")
}

fn transitioned_frames(items: &[nsh_core::MountItem], ms: f32) -> Vec<nsh_core::NodeId> {
    use nsh_core::MountItem;
    let mut update = None;
    items
        .iter()
        .filter_map(|item| match item {
            MountItem::LayoutAnimation(animation) => {
                update = animation.update;
                None
            }
            MountItem::Frame { id, .. } if update == Some(motion::ease_out_layout(ms)) => Some(*id),
            _ => None,
        })
        .collect()
}
