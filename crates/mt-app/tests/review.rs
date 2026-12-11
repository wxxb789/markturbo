//! Review results are kept work: a result belongs to the tab that asked,
//! reopens after the field closes, goes stale when the document moves, and a
//! newer Review supersedes the loading one; the hint and glow timers step
//! independently.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use mt_core::recovery::RecoveryKey;
use mt_core::test_support::loopback::{CannedResponse, serve};
use nsh_testing::Headless;

mod support;

const SKILL: &str = "---\nname: tool\ndescription: Runs the tool.\n---\n# Tool\n\nFollow [the guide](references/guide.md).\n";
const DOCUMENT: &str = "# Plan\n\nIntro OUTSIDE-BEFORE-SENTINEL.\n\nSELECTED-SENTINEL keep the target words.\n\nAfter OUTSIDE-AFTER-SENTINEL.\n";
const SELECTED: &str = "SELECTED-SENTINEL keep the target words.";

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

const RESULT: &str = "keep the document intent";

// Whether the cancelled Review's task evaluated its generation check, set by
// the test-vault hook (`test_vault::on_review_generation_checked`) the task
// runs right after the check — the synchronization point the assertions
// need, instead of the transport's EOF.
static LATE_GENERATION_CHECKED: AtomicBool = AtomicBool::new(false);

/// The document as it is on disk after an external write: two lines above
/// the selection, so its old line and column now point at the intro line.
const RELOADED: &str = "# Plan\n\nINSERTED-LINE-SENTINEL.\n\nIntro OUTSIDE-BEFORE-SENTINEL.\n\nSELECTED-SENTINEL keep the target words.\n\nAfter OUTSIDE-AFTER-SENTINEL.\n";
const NO_SELECTION: &str = "Select text in the source to review a selection.";

/// Select the document's fifth line (from 0: line 4) in the source editor.
fn select_line_five(app: &mut Headless) {
    app.type_text("label:Markdown source", "")
        .expect("focus the editor");
    app.press_key("ctrl+home").expect("to the start");
    for _ in 0..4 {
        app.press_key("down").expect("down a line");
    }
    app.press_key("shift+end").expect("select the line");
}

fn menu(app: &mut Headless, row: &str) {
    app.press("id:title-settings").expect("open the menu");
    app.press(&format!("id:{row}")).expect("the menu row");
}

/// `Review selection` prepares nothing and says so; a plain Review offers no
/// Selection scope.
fn assert_no_selection_review(app: &mut Headless, after: &str) {
    menu(app, "title-menu-review-selection");
    app.wait_for(&format!("text:{NO_SELECTION}"))
        .unwrap_or_else(|_| panic!("after {after}, Review selection asks for a selection"));
    assert!(
        !app.screen()
            .matches("id:consent-card")
            .expect("the selector"),
        "after {after}, no consent card for a selection nobody sees"
    );
    app.press("id:title-review").expect("open Review");
    app.wait_for("id:consent-card")
        .expect("document disclosure");
    assert!(
        app.wait_for_gone("id:consent-scope-selection", Duration::from_secs(1))
            .is_ok(),
        "after {after}, the card offers no Selection scope"
    );
    assert!(
        !app.shows("selected text only"),
        "after {after}, nothing says only a selection leaves"
    );
    app.press("id:consent-cancel-button").expect("cancel");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the card closed");
}

/// `Ctrl+P`, the file's name, Return: the palette opens the file in a normal
/// tab (or activates the tab already holding it).
fn open_from_palette(app: &mut Headless, name: &str) {
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input")
        .expect("the palette's line");
    app.type_text("id:palette-input", name)
        .expect("filter to the file");
    app.submit("id:palette-input").expect("open the file");
}

#[path = "review/lifecycle.rs"]
mod lifecycle;
#[path = "review/staleness_and_timers.rs"]
mod staleness_and_timers;
