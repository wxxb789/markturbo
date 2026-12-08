use std::sync::Arc;
use std::time::Duration;

use mt_core::credentials::CredentialVault;
use mt_core::review::{ClarificationPriority, SourceLocation, provider::REVIEW_REQUEST_TIMEOUT};
use mt_core::settings::Language;
use nsh_engine::EngineConfig;
use nsh_testing::Headless;

use super::questions::{current_question, priority_order};
use super::states::{failure_block, findings_stepper};
use super::*;
use crate::i18n::{self, Key};
use crate::state::{
    AppState, RequestKind, ReviewFailure, ReviewFindingView, ReviewQuestionView, ReviewUnavailable,
    ReviewView,
};
use crate::test_vault::NoStore;
use crate::ui::{glow, prims, tokens};

mod arrival_and_lifecycle;
mod camera_and_stepper;
mod layout_and_spacing;
mod states_and_copy;

fn question(priority: ClarificationPriority, text: &str) -> ReviewQuestionView {
    ReviewQuestionView {
        priority,
        question: text.to_owned(),
        impact: None,
    }
}

/// The document the camera probes review: three known lines.
fn camera_fixture() -> &'static std::path::Path {
    static FIXTURE: std::sync::LazyLock<(tempfile::TempDir, std::path::PathBuf)> =
        std::sync::LazyLock::new(|| {
            let dir = tempfile::tempdir().expect("temp dir");
            let path = dir.path().join("camera.md");
            let mut text = String::from("alpha\nbeta\ngamma\n");
            for line in 3..64 {
                text.push_str(&format!("line {line}\n"));
            }
            std::fs::write(&path, text).expect("write the fixture");
            (dir, path)
        });
    FIXTURE.1.as_path()
}

/// A result whose findings are anchored to the fixture's first and second
/// lines (the 1-based `lines` the model writes).
fn camera_view(tab_id: u64) -> ReviewView {
    ReviewView {
        findings_anchored: vec![
            ReviewFindingView {
                stated: false,
                text: "the first".to_owned(),
                location: Some(SourceLocation::lines(1, 1)),
            },
            ReviewFindingView {
                stated: false,
                text: "the second".to_owned(),
                location: Some(SourceLocation::lines(2, 2)),
            },
        ],
        tab_id: Some(tab_id),
        ..ReviewView::default()
    }
}

fn layout_review() -> ReviewView {
    ReviewView {
        status: "Review ready".to_owned(),
        sections: vec![
            crate::state::ReviewSection {
                title: "Intent".to_owned(),
                items: vec!["The document's intent".to_owned()],
            },
            crate::state::ReviewSection {
                title: "Scope".to_owned(),
                items: vec!["A detail".to_owned()],
            },
        ],
        findings_anchored: vec![ReviewFindingView {
            stated: false,
            text: "One finding".to_owned(),
            location: None,
        }],
        ..ReviewView::default()
    }
}

fn spacing_review(partial: bool, stale: bool, with_findings: bool) -> ReviewView {
    let mut review = layout_review();
    review.partial = partial;
    review.stale = stale;
    if !with_findings {
        review.findings_anchored.clear();
    }
    review
}

fn with_question(mut review: ReviewView) -> ReviewView {
    review.questions_detail.push(question(
        ClarificationPriority::Critical,
        "Clarify the expected outcome",
    ));
    review
}

fn review_spacing_control(
    id: &'static str,
    state: &AppState,
    partial: bool,
    stale: bool,
    with_findings: bool,
) -> impl IntoElement {
    let state = state.clone();
    view().test_id(id).w(px(8.0)).h(px(8.0)).on_press(move || {
        state
            .review_view
            .set(Some(spacing_review(partial, stale, with_findings)))
    })
}

fn review_state_control(
    id: &'static str,
    state: &AppState,
    review: ReviewView,
) -> impl IntoElement {
    let state = state.clone();
    view()
        .test_id(id)
        .w(px(8.0))
        .h(px(8.0))
        .on_press(move || state.review_view.set(Some(review.clone())))
}

#[derive(Clone, Copy)]
enum VisibleContent<'a> {
    Text(&'a str),
    Control(&'a str),
}

fn section_gaps_fit(app: &Headless, ids: &[&str]) -> bool {
    let nodes = app.screen().layout_nodes();
    let mut sections = Vec::new();
    for id in ids {
        let Some(bounds) = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .map(|node| node.bounds)
        else {
            return false;
        };
        sections.push((bounds.origin.y.0, bounds.size.height.0));
    }
    sections
        .windows(2)
        .all(|pair| pair[1].0 - pair[0].0 - pair[0].1 <= SPACE_XL)
}

fn content_lefts(app: &Headless, contents: &[VisibleContent<'_>]) -> Vec<Option<f32>> {
    contents
        .iter()
        .map(|content| content_position(app, *content).map(|position| position.0))
        .collect()
}

fn content_lefts_align(positions: &[Option<f32>]) -> bool {
    let Some(Some(left)) = positions.first() else {
        return false;
    };
    positions.len() >= 2
        && positions
            .iter()
            .all(|x| x.as_ref().is_some_and(|x| (*x - *left).abs() <= 0.5))
}

fn content_position(app: &Headless, content: VisibleContent<'_>) -> Option<(f32, f32)> {
    let nodes = app.screen().layout_nodes();
    let node = match content {
        VisibleContent::Text(content) => nodes.iter().find(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.text == content)
        }),
        VisibleContent::Control(id) => nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id)),
    }?;
    Some((node.bounds.origin.x.0, node.bounds.origin.y.0))
}

fn text_position(app: &Headless, content: &str) -> Option<(f32, f32)> {
    content_position(app, VisibleContent::Text(content))
}

fn section_extent(app: &Headless, id: &str) -> (f32, f32) {
    let nodes = app.screen().layout_nodes();
    let bounds = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("the `{id}` section is laid out"))
        .bounds;
    (bounds.origin.y.0, bounds.origin.y.0 + bounds.size.height.0)
}

fn text_extent(app: &Headless, content: &str) -> (f32, f32) {
    let nodes = app.screen().layout_nodes();
    let bounds = nodes
        .iter()
        .find(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.text == content)
        })
        .unwrap_or_else(|| panic!("the text `{content}` is laid out"))
        .bounds;
    (bounds.origin.y.0, bounds.origin.y.0 + bounds.size.height.0)
}

fn vertical_gap(after: (f32, f32), before: (f32, f32)) -> f32 {
    before.0 - after.1
}

/// The camera request the state holds, drawn as `<tab>:<line>`: a signal
/// is not readable from the test thread, its render is.
fn camera_request(state: &AppState) -> impl IntoElement {
    let state = state.clone();
    text(move || {
        let focus = state.document_focus.get();
        format!("{}:{}", focus.tab, focus.line)
    })
    .test_id("camera-request")
}

/// The reviewed tab's id, drawn so a request can be checked against it.
fn camera_tab(state: &AppState) -> impl IntoElement {
    let state = state.clone();
    text(move || {
        state
            .active_tab()
            .map(|tab| tab.id.to_string())
            .unwrap_or_default()
    })
    .test_id("camera-tab")
}

/// Hand the fixture's tab to `glow` and to the state once it lands, as
/// the field's own result watcher does.
fn load_result(state: AppState) {
    effect(move || {
        if state.review_view.get_untracked().is_some() {
            return;
        }
        let Some(tab) = state.active_tab() else {
            return;
        };
        let view = camera_view(tab.id);
        glow::observe(Some(&view), Some(&tab));
        state.review_view.set(Some(view));
    });
}

/// The text of the node `id` on `screen`, if it is drawn.
fn text_on(screen: &nsh_testing::Screen, id: &str) -> Option<String> {
    screen
        .layout_nodes()
        .iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .and_then(|node| node.text.as_ref().map(|text| text.text.text.to_string()))
}

/// The text of the node `id`, once the probe renders it.
fn text_of(app: &Headless, id: &str) -> String {
    text_on(app.screen(), id)
        .unwrap_or_else(|| panic!("no `{id}` text on screen: {:?}", app.screen().texts()))
}

/// Waits until the node `id` reads a text that `holds`: the fixture's
/// file loads on a blocking thread, in its own time.
fn wait_for_text(app: &mut Headless, id: &str, what: &str, holds: impl Fn(&str) -> bool) {
    app.wait_until(what, Duration::from_secs(5), |screen| {
        text_on(screen, id).is_some_and(|text| holds(&text))
    })
    .expect(what);
}
