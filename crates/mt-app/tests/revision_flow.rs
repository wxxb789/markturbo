//! End-to-end Review -> Revision consent and application through a loopback
//! provider. The server returns a fixed Review and a streaming Revision so the
//! app's real transport, disclosure, approval and apply paths run.

use std::time::Duration;

use mt_core::settings::Language;
use mt_core::test_support::loopback::{CannedResponse, HoldOutcome, LoopbackEndpoint, serve};
use nsh_core::prelude::*;
use nsh_testing::Headless;

mod support;

const REPLACEMENT: &str = "Typed over everything\n";

/// The revision field over a document the loopback provider reviews, with
/// the buffer on screen: the field's own keys decide, and the text node shows
/// what each decision wrote.
#[component]
fn RevisionFieldOverBuffer() -> impl IntoElement {
    let state = mt_app::state::AppState::new();
    state.open_file(
        std::env::var_os("MARKTURBO_OPEN")
            .expect("document path")
            .into(),
    );
    let review = state.clone();
    let send_review = state.clone();
    let revision = state.clone();
    let send_revision = state.clone();
    let edit = state.clone();
    let replace = state.clone();
    let review_view = state.review_view;
    let tabs = state.tabs;
    let open_state = state.clone();
    let field_state = state.clone();
    // The controls beside the field, which takes the window's height.
    let controls = view()
        .flex_col()
        .w(px(320.0))
        .child(text("Review").on_press(move || review.start_review()))
        .child(text("Send Review").on_press(move || send_review.send_review()))
        .child(text("Prepare Revision").on_press(move || revision.start_revision()))
        .child(text("Send Revision").on_press(move || send_revision.send_revision()))
        // An edit inside the accepted first word, made as the source editor
        // makes one.
        .child(text("Edit the first line").on_press(move || {
            if let Some(tab) = edit.active_tab() {
                let edited = tab.text.get().replacen("Revised", "Re-vised", 1);
                tab.text.set(SharedString::from(edited));
                tab.dirty.set(true);
                tab.revision.update(|revision| *revision += 1);
                edit.note_edit(tab.id);
            }
        }))
        // The whole buffer typed over, as select-all and typing make it.
        .child(text("Replace the document").on_press(move || {
            if let Some(tab) = replace.active_tab() {
                tab.text.set(SharedString::from(REPLACEMENT));
                tab.dirty.set(true);
                tab.revision.update(|revision| *revision += 1);
                replace.note_edit(tab.id);
            }
        }))
        .child(text(move || {
            review_view
                .get()
                .map(|view| view.status)
                .unwrap_or_default()
        }))
        .child(text(move || {
            format!(
                "Buffer: {}",
                tabs.get()
                    .first()
                    .map(|tab| tab.text.get())
                    .unwrap_or_default()
            )
        }))
        // The buffer escaped, so a selector compares every byte (a text
        // selector ignores the spaces around a text).
        .child(text(move || {
            format!(
                "Bytes: {:?}",
                tabs.get()
                    .first()
                    .map(|tab| tab.text.get().to_string())
                    .unwrap_or_default()
            )
        }))
        .child(text(move || {
            format!(
                "Dirty: {}",
                tabs.get().first().is_some_and(|tab| tab.dirty.get())
            )
        }));
    view()
        .flex_row()
        .child(controls)
        .child(view().flex_1().child(when(
            move || open_state.revision_field_open(),
            move || mt_app::ui::revision::field(field_state.clone(), Language::English),
        )))
}

/// A Review with no findings and a Revision of two changes to `source` that
/// both change length: `Original` (8 bytes) becomes `Revised` (7),
/// `Unchanged` (9) becomes `Changed` (7). Each range is where the word first
/// appears in `source`.
fn two_change_outputs(source: &str) -> (String, String) {
    let range = |word: &str| {
        let start = source.find(word).expect("the word is in the source");
        serde_json::json!({"start": start, "end": start + word.len()})
    };
    let review = serde_json::json!({
        "schema_version": "review-v1",
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": "keep the document intent",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a reviewed document",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [],
        "clarification_questions": []
    });
    let revision = serde_json::json!({
        "schema_version": "revision-v1",
        "groups": [{
            "rationale": "Use the reviewed title.",
            "edits": [{
                "range": range("Original"),
                "expected_source": "Original",
                "replacement": "Revised"
            }]
        }, {
            "rationale": "Change the second line.",
            "edits": [{
                "range": range("Unchanged"),
                "expected_source": "Unchanged",
                "replacement": "Changed"
            }]
        }],
        "question_coverage": []
    });
    (review.to_string(), revision.to_string())
}

/// Serve `review` and `revision` on a loopback provider, write `source` and
/// the settings that point at it, and start `RevisionFieldOverBuffer` up to
/// the moment the hunks arrive. The temporary directories live as long as
/// the returned guards. The buffer holds `source` with `\n` line ends, and
/// the Revision's ranges are in the buffer's text.
fn start_field_over_buffer(
    fixture: &support::AppFixture,
    source: &str,
) -> (
    Headless,
    std::path::PathBuf,
    tempfile::TempDir,
    LoopbackEndpoint,
) {
    let buffer = source.replace("\r\n", "\n");
    let (review_output, revision_output) = two_change_outputs(&buffer);
    let server = serve_review_and_revision(4, review_output, revision_output);
    let (document, directory) = revision_fixture(fixture, source, server.base_url());
    let mut app = fixture.start_root(
        support::Start::new(),
        nsh_testing::windowed_root::<RevisionFieldOverBuffer>(),
    );
    app.wait_for(&format!("text:Buffer: {buffer}"))
        .expect("document loaded");
    app.press("text:Review").expect("prepare Review");
    app.press("text:Send Review").expect("send Review");
    app.wait_for_within("text:Review ready", Duration::from_secs(20))
        .expect("Review ready");
    app.press("text:Prepare Revision")
        .expect("prepare Revision");
    app.press("text:Send Revision").expect("send Revision");
    app.wait_for_within("id:revision-accept", Duration::from_secs(20))
        .expect("the hunks arrive");
    app.wait_for("text:0 of 2 decided")
        .expect("nothing is decided yet");
    (app, document, directory, server)
}

fn revision_fixture(
    fixture: &support::AppFixture,
    source: &str,
    base_url: &str,
) -> (std::path::PathBuf, tempfile::TempDir) {
    let directory = tempfile::tempdir().expect("document dir");
    let document = directory.path().join("plan.md");
    std::fs::write(&document, source).expect("write document");
    settings_pointing_at(fixture, base_url);
    fixture.set_var("MARKTURBO_OPEN", &document);
    fixture.set_var("OPENAI_API_KEY", "loopback-test-key");
    (document, directory)
}

fn settings_pointing_at(fixture: &support::AppFixture, base_url: &str) {
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target();
    std::fs::write(fixture.config().join("settings.toml"), format!(
        "model-provider = \"openai-chat\"\nmodel-name = \"review-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\nusage-metrics-enabled = true\n"
    )).expect("write settings");
}

/// Two documents and the Revision controls: the Revision is prepared for
/// the first, then a Review of the second resets it while the Revision is
/// still out.
#[component]
fn RevisionAcrossDocuments() -> impl IntoElement {
    let state = mt_app::state::AppState::new();
    state.open_file(
        std::env::var_os("MARKTURBO_OPEN")
            .expect("document path")
            .into(),
    );
    let review = state.clone();
    let send_review = state.clone();
    let revision = state.clone();
    let send_revision = state.clone();
    let other = state.clone();
    let first = state.clone();
    let approve = state.clone();
    let review_view = state.review_view;
    let hunks = state.revision_hunks;
    let busy_state = state.clone();
    let tabs = state.tabs;
    let active = state.active;
    view()
        .flex_col()
        .child(text("Review").on_press(move || review.start_review()))
        .child(text("Send Review").on_press(move || send_review.send_review()))
        .child(text("Prepare Revision").on_press(move || revision.start_revision()))
        .child(text("Send Revision").on_press(move || send_revision.send_revision()))
        .child(text("Open other").on_press(move || {
            other.open_file(
                std::env::var_os("MARKTURBO_OTHER")
                    .expect("other document path")
                    .into(),
            )
        }))
        .child(text("Open first").on_press(move || {
            first.open_file(
                std::env::var_os("MARKTURBO_OPEN")
                    .expect("document path")
                    .into(),
            )
        }))
        .child(text("Approve first hunk").on_press(move || approve.toggle_revision_hunk(0)))
        .child(text(move || {
            review_view
                .get()
                .map(|view| view.status)
                .unwrap_or_default()
        }))
        .child(text(move || format!("Hunks: {}", hunks.get().len())))
        .child(text(move || {
            format!("Busy: {}", busy_state.revision_busy())
        }))
        .child(text(move || {
            format!("Busy elsewhere: {}", state.revision_busy_elsewhere())
        }))
        .child(text(move || format!("Tabs: {}", tabs.get().len())))
        .child(text(move || {
            format!("Active: {}", active.get().unwrap_or_default())
        }))
        .child(text(move || {
            tabs.get()
                .iter()
                .map(|tab| format!("[{}]", tab.text.get()))
                .collect::<String>()
        }))
}

fn serve_review_and_revision(
    count: usize,
    review_output: String,
    revision_output: String,
) -> LoopbackEndpoint {
    serve(count, move |_, request| {
        if is_streaming(&request.body) {
            CannedResponse::sse(revision_events(&revision_output))
        } else {
            CannedResponse::json(review_body(&review_output))
        }
    })
}

/// Whether the buffer line reads `text` exactly (`shows` trims the final
/// newline the buffer keeps).
fn buffer_shows(app: &Headless, text: &str) -> bool {
    app.screen()
        .matches(&format!("text:Buffer: {text}"))
        .expect("the buffer selector")
}

fn revision_usage_totals() -> (u64, u64, u64, u64) {
    use mt_core::usage::UsageEventKind;
    mt_core::usage::UsageStore::open(true)
        .inspect(std::time::SystemTime::now())
        .unwrap()
        .days()
        .values()
        .fold((0, 0, 0, 0), |total, day| {
            (
                total.0
                    + day
                        .events
                        .get(&UsageEventKind::RevisionDecision)
                        .copied()
                        .unwrap_or_default(),
                total.1 + day.accepted_hunks,
                total.2 + day.rejected_hunks,
                total.3
                    + day
                        .events
                        .get(&UsageEventKind::RevisionApplied)
                        .copied()
                        .unwrap_or_default(),
            )
        })
}

fn is_streaming(body: &[u8]) -> bool {
    let request: serde_json::Value =
        serde_json::from_slice(body).unwrap_or(serde_json::Value::Null);
    request["stream"].as_bool().unwrap_or(false)
}

fn review_body(output: &str) -> String {
    serde_json::json!({
        "id": "chatcmpl-review",
        "object": "chat.completion",
        "model": "review-model",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": output},
            "finish_reason": "stop"
        }]
    })
    .to_string()
}

fn revision_events(output: &str) -> String {
    let midpoint = output
        .char_indices()
        .nth(output.chars().count() / 2)
        .map_or(output.len(), |(index, _)| index);
    let (first, second) = output.split_at(midpoint);
    let mut events = String::new();
    for delta in [first, second] {
        events.push_str("data: ");
        events.push_str(
            &serde_json::json!({
                "id": "chatcmpl-revision",
                "object": "chat.completion.chunk",
                "model": "review-model",
                "choices": [{"index": 0, "delta": {"content": delta}, "finish_reason": null}]
            })
            .to_string(),
        );
        events.push_str("\n\n");
    }
    events.push_str("data: [DONE]\n\n");
    events
}

#[path = "revision_flow/across_documents.rs"]
mod across_documents;
#[path = "revision_flow/decisions.rs"]
mod decisions;
