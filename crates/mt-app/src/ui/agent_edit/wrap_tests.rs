//! Headless layout regression tests for the inline agent-edit docked field.
//!
//! Covers wrapping and zero right-edge overflow for the prompt bar rows,
//! proposal status text, and keyboard hints at narrow docked widths (`352` pt
//! `FIELD_MIN_W` and a `200` pt tight stress width) in both Light and Dark
//! schemes.

use std::time::Duration;

use mt_core::agent_edit::{AgentEditAction, RunLimits};
use nsh_core::{Bounds, Points};
use nsh_engine::EngineConfig;
use nsh_testing::Headless;

use super::*;
use crate::state::{AppState, RequestKind};

const TEXT: &str = "Title\n\n  alpha\tbeta  \n\nEnding\n";
const SELECTION: &str = "  alpha\tbeta  \n";

fn assert_within_field(
    nodes: &[nsh_testing::LayoutNode],
    field: Bounds<Points>,
    ids: &[&str],
    context: &str,
) {
    let field_right = field.origin.x.0 + field.size.width.0;
    for id in ids {
        let node = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(*id))
            .unwrap_or_else(|| panic!("{context}: missing {id}"));
        let b = node.bounds;
        let right = b.origin.x.0 + b.size.width.0;
        assert!(
            b.size.width.0 > 0.0 && b.size.height.0 > 0.0,
            "{context}: {id} must have non-zero bounds, got {b:?}",
        );
        assert!(
            b.origin.x.0 >= field.origin.x.0 - 1.0,
            "{context}: {id} left edge ({:.1}) precedes field ({:.1})",
            b.origin.x.0,
            field.origin.x.0,
        );
        assert!(
            right <= field_right + 1.0,
            "{context}: {id} right edge ({:.1}) overflows field ({:.1})",
            right,
            field_right,
        );
    }
}

#[component]
fn NarrowBarProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    if let Some(tab) = state.active_tab() {
        tab.text.set(SharedString::from(TEXT));
    }
    state.open_agent_edit();
    state.agent_edit_status.set(Some(SharedString::from(
        "Proposed change ready — accept it into the buffer or reject it. Nothing is saved.",
    )));
    view()
        .w(px(tokens::FIELD_MIN_W))
        .h(px(480.0))
        .child(field(state, Language::English))
}

#[component]
fn NarrowProposalProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    if let Some(tab) = state.active_tab() {
        tab.text.set(SharedString::from(TEXT));
    }
    let directory = tempfile::tempdir().expect("a stub directory");
    let copy =
        mt_core::agent_edit::test_support::stub_copy(directory.path(), "echo").expect("stub");
    let image = mt_core::agent_edit::test_support::trusted_image(&copy).expect("digest");
    let runtime = mt_core::agent_edit::test_support::runtime(
        copy,
        vec![image],
        RunLimits {
            timeout: Duration::from_secs(20),
            ..RunLimits::default()
        },
    );
    state.install_agent_edit_runtime_for_test(runtime);
    // Keep the temp dir alive for the lifetime of this probe component.
    std::mem::forget(directory);

    let begin = state.clone();
    let started = signal(false);
    effect(move || {
        if begin.active_tab().is_some() && !started.get() {
            started.set(true);
            let start = TEXT.find(SELECTION).expect("selection");
            begin.begin_agent_edit_for_test(
                start,
                start + SELECTION.len(),
                AgentEditAction::Rewrite,
            );
        }
    });
    let send = state.clone();
    effect(move || {
        if send.pending_consent_kind() == Some(RequestKind::AgentEdit) {
            send.send_agent_edit();
        }
    });

    view()
        .w(px(200.0))
        .h(px(480.0))
        .child(field(state, Language::English))
}

#[test]
fn prompt_bar_and_status_wrap_without_overflow_at_narrow_dock_width() {
    for scheme in [
        nsh_core::platform::ColorScheme::Light,
        nsh_core::platform::ColorScheme::Dark,
    ] {
        let mut config = EngineConfig::new(
            nsh_testing::windowed_root::<NarrowBarProbe>().tokens(tokens::theme()),
        );
        config.environment.color_scheme = scheme;
        let mut app = Headless::start(config).expect("start bar probe");
        app.set_viewport(nsh_core::Size::new(px(720.0), px(480.0)))
            .expect("viewport 720x480");
        app.first_render().expect("first render");
        app.wait_for("id:agent-edit-bar")
            .expect("prompt bar rendered");

        let nodes = app.screen().layout_nodes();
        let field_bounds = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some("agent-edit-field"))
            .expect("agent-edit-field")
            .bounds;

        let ctx = format!("{scheme:?} narrow bar (352pt)");
        assert_within_field(
            &nodes,
            field_bounds,
            &[
                "agent-edit-status",
                "agent-edit-actions",
                "agent-edit-tighten",
                "agent-edit-rewrite",
                "agent-edit-translate",
                "agent-edit-context",
                "agent-edit-run-row",
                "agent-edit-run",
                "agent-edit-scope-hint",
            ],
            &ctx,
        );

        let tighten = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some("agent-edit-tighten"))
            .expect("tighten")
            .bounds;
        let context = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some("agent-edit-context"))
            .expect("context")
            .bounds;
        assert!(
            context.origin.y.0 >= tighten.origin.y.0 + tighten.size.height.0 - 1.0,
            "{ctx}: expected context toggle to wrap below tighten (tighten={tighten:?}, context={context:?})",
        );
    }
}

#[test]
fn proposal_status_and_hints_wrap_without_overflow_at_narrow_width() {
    for scheme in [
        nsh_core::platform::ColorScheme::Light,
        nsh_core::platform::ColorScheme::Dark,
    ] {
        let mut config = EngineConfig::new(
            nsh_testing::windowed_root::<NarrowProposalProbe>().tokens(tokens::theme()),
        );
        config.environment.color_scheme = scheme;
        let mut app = Headless::start(config).expect("start proposal probe");
        app.set_viewport(nsh_core::Size::new(px(720.0), px(480.0)))
            .expect("viewport 720x480");
        app.first_render().expect("first render");
        app.wait_for_within("id:agent-edit-proposal", Duration::from_secs(30))
            .expect("proposal rendered");
        app.wait_for("id:agent-edit-hints").expect("hints rendered");

        let nodes = app.screen().layout_nodes();
        let field_bounds = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some("agent-edit-field"))
            .expect("agent-edit-field")
            .bounds;

        let ctx = format!("{scheme:?} narrow proposal (200pt)");
        assert_within_field(
            &nodes,
            field_bounds,
            &[
                "agent-edit-status",
                "agent-edit-proposal",
                "agent-edit-accept",
                "agent-edit-reject",
                "agent-edit-hints",
                "agent-edit-hint-accept",
                "agent-edit-hint-reject",
                "agent-edit-hint-dismiss",
            ],
            &ctx,
        );

        let accept_hint = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some("agent-edit-hint-accept"))
            .expect("hint accept")
            .bounds;
        let dismiss_hint = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some("agent-edit-hint-dismiss"))
            .expect("hint dismiss")
            .bounds;
        assert!(
            dismiss_hint.origin.y.0 >= accept_hint.origin.y.0 + accept_hint.size.height.0 - 1.0,
            "{ctx}: expected hints row to wrap at 200pt (accept={accept_hint:?}, dismiss={dismiss_hint:?})",
        );
    }
}
