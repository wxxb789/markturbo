use std::time::Duration;

use nsh_engine::EngineConfig;
use nsh_testing::Headless;

use super::super::*;
use super::{
    ManyHunksProbe, PROBE_TEXT, SCRIPT_LINE, TWO_CHANGES, TallHunkProbe, bounds_of, manual_config,
    open_probe_document, present,
};

const WRAPPING_RATIONALE: &str = "Make the promise keep its subject and its verb: the first clause reads as two \
     sentences joined without a mark, so name the condition the compile relies on and \
     keep the promise to one line for a reader who arrives without the diff in front of \
     them.";

#[component]
fn LongRationaleProbe() -> impl IntoElement {
    let state = AppState::new();
    open_probe_document(&state, PROBE_TEXT);
    present(
        &state,
        PROBE_TEXT,
        &[(WRAPPING_RATIONALE, "compiles but", "compiles, but")],
    );
    field(state, Language::English)
}

#[test]
fn a_long_revision_rationale_wraps_instead_of_clipping() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        LongRationaleProbe,
    >()))
    .expect("start the long rationale probe");
    app.wait_for("id:revision-proposal")
        .expect("the docked proposal");
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.text == WRAPPING_RATIONALE)
        })
        .expect("the rationale's line");
    assert!(
        node.bounds.size.height.0 >= 2.0 * tokens::TYPE_UI_LINE,
        "the rationale lays out at least two lines: {:?}",
        node.bounds
    );
}

#[component]
fn ShellProbe() -> impl IntoElement {
    let state = AppState::new();
    open_probe_document(&state, PROBE_TEXT);
    present(&state, PROBE_TEXT, TWO_CHANGES);
    crate::ui::shell(state, Language::English, crate::ui::tokens::Layout::Wide)
}

#[test]
fn the_docked_proposal_sits_near_the_fields_middle_with_the_rows_around_it() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<ShellProbe>()))
        .expect("start the room");
    app.set_viewport(Size {
        width: Points(1440.0),
        height: Points(900.0),
    })
    .expect("a 1440x900 window");
    app.first_render().expect("first render");
    app.wait_for("id:revision-proposal")
        .expect("the docked proposal");

    let screen = app.screen();
    let field = bounds_of(screen, "revision-field");
    let proposal = bounds_of(screen, "revision-proposal");
    let rows = bounds_of(screen, "revision-rows");
    let decisions = bounds_of(screen, "revision-decisions");
    let keys = bounds_of(screen, "revision-keys");

    let status_height = tokens::SPACE_3 + tokens::TYPE_UI_LINE;
    let expected = 900.0 - tokens::TITLE_ROW_H - status_height;
    assert!(
        (field.size.height.0 - expected).abs() < 2.0,
        "field height {} instead of {expected}",
        field.size.height.0
    );
    assert!(
        field.size.width.0 <= tokens::FIELD_READING_MAX_W + 1.0,
        "field width {}",
        field.size.width.0
    );

    let middle = |b: &Bounds<Points>| b.origin.y.0 + b.size.height.0 / 2.0;
    assert!(
        (middle(&proposal) - middle(&field)).abs() < 80.0,
        "docked at {} of the field's {}",
        middle(&proposal),
        middle(&field)
    );
    assert!(rows.origin.y.0 <= proposal.origin.y.0);
    assert!(
        decisions.origin.y.0 > proposal.origin.y.0,
        "the pips and Done are under the docked proposal"
    );
    assert!(keys.origin.y.0 > decisions.origin.y.0);
    assert!(
        decisions.origin.y.0 + decisions.size.height.0 <= field.origin.y.0 + field.size.height.0
    );
}

#[test]
fn a_tall_hunk_shows_every_line() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<TallHunkProbe>(),
    ))
    .expect("start the field");
    app.wait_for("id:revision-proposal-text")
        .expect("the docked text region");
    for line in ["old line 1", "old line 20", "new line 1", "new line 20"] {
        assert!(
            app.shows(line),
            "{line} is on screen: {:?}",
            app.screen().texts()
        );
    }
}

#[test]
fn a_huge_proposal_keeps_the_decision_row_in_the_field() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        ManyHunksProbe,
    >()))
    .expect("start the field");
    app.set_viewport(Size {
        width: Points(1440.0),
        height: Points(900.0),
    })
    .expect("a 1440x900 window");
    app.first_render().expect("first render");
    app.wait_for("id:revision-decisions")
        .expect("the decision row");

    let screen = app.screen();
    let field = bounds_of(screen, "revision-field");
    let decisions = bounds_of(screen, "revision-decisions");
    let keys = bounds_of(screen, "revision-keys");
    let rows = bounds_of(screen, "revision-rows");
    assert!(
        rows.size.height.0 > 0.0,
        "the rows get the room left: {:?}",
        rows.size
    );
    assert!(
        decisions.origin.y.0 >= field.origin.y.0
            && decisions.origin.y.0 + decisions.size.height.0
                <= field.origin.y.0 + field.size.height.0,
        "the pips and Done stay inside the field: {decisions:?} in {field:?}"
    );
    assert!(
        keys.origin.y.0 + keys.size.height.0 <= field.origin.y.0 + field.size.height.0,
        "and so do the key hints: {keys:?}"
    );

    for _ in 0..39 {
        app.press_key("j").expect("press J");
    }
    app.wait_for("text:Reason 39.")
        .expect("the last hunk docks");
    let screen = app.screen();
    let rows = bounds_of(screen, "revision-rows");
    let docked = bounds_of(screen, "revision-proposal");
    assert!(
        docked.origin.y.0 >= rows.origin.y.0
            && docked.origin.y.0 + docked.size.height.0 <= rows.origin.y.0 + rows.size.height.0,
        "the docked hunk is kept in view: {docked:?} in {rows:?}"
    );
}

#[test]
fn stepping_a_hunk_puts_the_dock_in_the_reading_position_at_once() {
    use std::sync::{Arc, Mutex};

    use nsh_core::{
        Command, EventKind, EventPayload, MountItem, NodeId, PayloadValue, ROOT_ID,
        keymap::Keystroke, platform::Os,
    };

    let mut app = Headless::start(manual_config::<ManyHunksProbe>()).expect("start the field");
    let keymap = Arc::new(Mutex::new(None));
    let scrolls = Arc::new(Mutex::new(Vec::<(NodeId, bool)>::new()));
    app.observe({
        let keymap = keymap.clone();
        let scrolls = scrolls.clone();
        move |_, batch| {
            for item in &batch.items {
                match item {
                    MountItem::Keymap(mounted) => {
                        *keymap.lock().expect("keymap record") = Some(mounted.clone());
                    }
                    MountItem::Command {
                        id,
                        command: Command::ScrollTo { animated, .. },
                    } => scrolls
                        .lock()
                        .expect("scroll record")
                        .push((*id, *animated)),
                    _ => {}
                }
            }
        }
    });
    app.set_viewport(Size {
        width: Points(1440.0),
        height: Points(900.0),
    })
    .expect("a 1440x900 window");
    app.first_render().expect("first render");
    app.wait_for("id:revision-decisions")
        .expect("the decision row");
    let rows = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("revision-rows"))
        .expect("the rows' scroll view")
        .id;
    scrolls.lock().expect("scroll record").clear();
    for _ in 0..12 {
        app.press_key("j").expect("press J");
    }

    let off_center = |screen: &nsh_testing::Screen| {
        let middle =
            |bounds: nsh_core::Bounds<Points>| bounds.origin.y.0 + bounds.size.height.0 / 2.0;
        (middle(bounds_of(screen, "revision-proposal"))
            - middle(bounds_of(screen, "revision-rows")))
        .abs()
    };

    let stroke = Keystroke::parse("j", Os::Windows).expect("the J keystroke");
    let command = keymap
        .lock()
        .expect("keymap record")
        .as_ref()
        .expect("the mounted keymap")
        .bindings()
        .iter()
        .rev()
        .find(|binding| binding.keystroke == stroke)
        .expect("the J binding")
        .id;
    let engine = app.engine().control();
    engine.dispatch_event(
        ROOT_ID,
        EventKind::KeyCommand,
        EventPayload::Value(PayloadValue::Number(f64::from(command))),
    );
    let (sent, received) = std::sync::mpsc::channel();
    engine.flush(move |_| {
        let _ = sent.send(());
    });
    received
        .recv_timeout(Duration::from_secs(5))
        .expect("apply the press");
    app.catch_up();
    assert!(
        app.shows("new 13") && !app.shows("new 12"),
        "the press docked the next hunk: {:?}",
        app.screen().texts()
    );
    let stepped = off_center(app.screen());
    assert!(
        stepped <= 1.0,
        "the docked hunk is centred in the press's own frame: {stepped:.2} points off"
    );
    let issued: Vec<bool> = scrolls
        .lock()
        .expect("scroll record")
        .iter()
        .filter(|(id, _)| *id == rows)
        .map(|(_, animated)| *animated)
        .collect();
    assert!(
        !issued.is_empty() && issued.iter().all(|animated| !animated),
        "the rows' scroll is asked for unanimated: {issued:?}"
    );
    app.settle();
    assert_eq!(
        off_center(app.screen()),
        stepped,
        "the rows do not move after the press frame"
    );
}

#[test]
fn the_docked_proposal_reads_as_a_labelled_group_of_lines() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<TallHunkProbe>(),
    ))
    .expect("start the field");
    app.wait_for("id:revision-proposal-after")
        .expect("the proposal's lines");
    let screen = app.screen();
    assert_eq!(
        screen.count("label:Proposed text").expect("the selector"),
        1,
        "one labelled proposal: {:?}",
        screen.texts()
    );
    for group in ["label:Proposed text", "id:revision-proposal-after"] {
        assert_eq!(
            screen
                .count(&format!("{group} >> text:/^new line [0-9]+$/"))
                .expect("the selector"),
            20,
            "every proposed line is a text of {group}: {:?}",
            screen.texts()
        );
        assert!(
            !screen
                .matches(&format!("{group} >> text:old line 1"))
                .expect("the selector"),
            "the old text is not part of the proposal"
        );
    }
    assert_eq!(
        screen
            .count(&format!("id:revision-proposal-after >> text:{SCRIPT_LINE}"))
            .expect("the selector"),
        1,
        "the script reads as text: {:?}",
        screen.texts()
    );
    assert!(
        screen
            .layout_nodes()
            .iter()
            .all(|node| node.kind != nsh_core::ViewKind::WebView),
        "the field holds no web view"
    );
}
