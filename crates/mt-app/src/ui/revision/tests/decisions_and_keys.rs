use std::time::Duration;

use nsh_engine::EngineConfig;
use nsh_testing::Headless;

use super::super::{
    copy::S,
    proposal::{digest, hunk_lines},
    *,
};
use super::{
    PROBE_TEXT, ProposalProbe, TWO_CHANGES, advance_frames, manual_config, open_probe_document,
    present,
};

#[component]
fn ChangedBaseProbe() -> impl IntoElement {
    let state = AppState::new();
    open_probe_document(&state, PROBE_TEXT);
    present(&state, PROBE_TEXT, TWO_CHANGES);
    if let Some(tab) = state.active_tab() {
        tab.text.set(SharedString::from("compiles, yet no check\n"));
        tab.revision.update(|revision| *revision += 1);
        state.note_edit(tab.id);
    }
    field(state, Language::English)
}

#[test]
fn a_changed_base_refuses_the_hunk() {
    let mut app = Headless::start(manual_config::<ChangedBaseProbe>()).expect("start the field");
    app.wait_for("id:revision-proposal-blocked")
        .expect("the edited hunk says it cannot apply");
    assert!(app.shows(&S::CannotApply.text(Language::English)));
    assert!(
        app.screen()
            .matches("id:revision-accept")
            .expect("the selector"),
        "Accept stays in the row: {:?}",
        app.screen().texts()
    );
    assert!(
        app.press("id:revision-accept").is_err(),
        "the unavailable Accept cannot be pressed"
    );
    app.press_key("a").expect("press A");
    advance_frames(&mut app, 200);
    assert!(app.shows("0 of 2 decided"), "A decided nothing");

    app.press_key("j").expect("press J");
    app.wait_for("id:revision-accept")
        .expect("the untouched hunk can be accepted");
    assert!(!app.shows(&S::CannotApply.text(Language::English)));
}

#[component]
fn ConsentGatedKeysProbe() -> impl IntoElement {
    let state = AppState::new();
    open_probe_document(&state, PROBE_TEXT);
    present(&state, PROBE_TEXT, TWO_CHANGES);
    let open_state = state.clone();
    let clear_state = state.clone();
    let field_state = state.clone();
    view()
        .flex_col()
        .w(px(760.0))
        .h(px(720.0))
        .child(
            view()
                .test_id("probe-waiting-consent")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    open_state.show_bare_consent_for_test(
                        crate::state::RequestKind::Translation,
                        "disclosure text",
                    );
                })
                .child(prims::rest("Wait for consent")),
        )
        .child(
            view()
                .test_id("probe-consent-gone")
                .focusable(false)
                .on_press(move |_: &PressEvent| clear_state.clear_consent_for_test())
                .child(prims::rest("Drop consent")),
        )
        .child(field(field_state, Language::English))
}

#[test]
fn revision_keys_wait_for_a_consent_card_and_come_back() {
    let mut app =
        Headless::start(manual_config::<ConsentGatedKeysProbe>()).expect("start the probe");
    app.wait_for("id:revision-field").expect("the field");
    app.wait_for("text:0 of 2 decided").expect("the hunks");

    app.press_key("a").expect("accept the docked hunk");
    app.wait_for("text:1 of 2 decided").expect("one decided");
    app.next_frame(Duration::from_millis(16))
        .expect("the advance settles");

    app.press("id:probe-waiting-consent")
        .expect("wait for consent");
    app.press_key("a").expect("A under the card");
    advance_frames(&mut app, 200);
    assert!(
        app.shows("1 of 2 decided"),
        "A under the card decided the second hunk"
    );
    app.press_key("ctrl+z").expect("Undo under the card");
    advance_frames(&mut app, 200);
    assert!(
        app.shows("1 of 2 decided"),
        "Undo under the card took the first decision back"
    );

    app.press("id:probe-consent-gone")
        .expect("drop the consent");
    app.press_key("a").expect("accept with the card gone");
    app.wait_for("text:2 of 2 decided")
        .expect("the keys came back");
    app.press_key("ctrl+z").expect("undo with the card gone");
    app.wait_for("text:1 of 2 decided").expect("Undo came back");
}

#[test]
fn digests_stay_one_line() {
    assert_eq!(digest("First line.\nSecond line.", 72), "First line.");
    assert_eq!(digest("  padded  ", 72), "padded");
    let long = "x".repeat(100);
    let cut = digest(&long, 10);
    assert_eq!(cut.chars().count(), 10);
    assert!(cut.ends_with('…'));
}

#[test]
fn hunk_lines_keep_every_line() {
    assert!(hunk_lines("").is_empty());
    assert_eq!(hunk_lines("one\ntwo").len(), 2);
    let many = (0..20)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let lines = hunk_lines(&many);
    assert_eq!(lines.len(), 20);
    assert_eq!(lines.last().unwrap().as_str(), "19");
}

#[test]
fn the_keys_decide_the_docked_hunk_and_advance() {
    let mut app = Headless::start(manual_config::<ProposalProbe>()).expect("start the field");
    app.wait_for("id:revision-field").expect("the field");
    app.wait_for("text:Accept").expect("the docked proposal");

    assert!(app.shows("0 of 2 decided"));
    assert!(app.shows("compiles but"), "the old text is on screen");
    assert!(app.shows("compiles, but"), "the new text is on screen");
    assert!(app.shows("Tighten the promise."));

    app.next_frame(Duration::from_millis(250))
        .expect("the ignition");
    let strike = app
        .screen()
        .span_style("text:compiles but")
        .expect("the old text's span");
    let added = app
        .screen()
        .span_style("text:compiles, but")
        .expect("the new text's span");
    assert!(strike.decoration.line_through, "struck: {strike:?}");
    assert!(strike.decoration.underline, "and underlined: {strike:?}");
    assert_eq!(
        strike.decoration_color,
        Some(strike.color),
        "the strike and its underline are the cold colour"
    );
    let dark = strike.color == tokens::DARK.removed;
    assert!(
        dark || strike.color == tokens::LIGHT.removed,
        "the cold strike is the palette's removed: {:?}",
        strike.color
    );
    assert_eq!(
        added.color,
        if dark {
            tokens::DARK.added
        } else {
            tokens::LIGHT.added
        },
        "the proposal's colour is the same appearance's added one"
    );
    let done = app
        .screen()
        .span_style("text:Done")
        .expect("the Done label");
    assert_eq!(
        done.color,
        if dark {
            tokens::DARK.ink_rest
        } else {
            tokens::LIGHT.ink_rest
        },
        "Done is the quiet action while hunks wait"
    );

    app.press_key("a").expect("press A");
    app.wait_for("text:1 of 2 decided")
        .expect("the decision is recorded");
    app.wait_for("text:no check")
        .expect("the next undecided hunk is docked");
    assert!(
        !app.shows("compiles but"),
        "the decided hunk left the reading position"
    );
    assert!(
        app.shows("1 not applied"),
        "the undecided hunk is counted: {:?}",
        app.screen().texts()
    );

    app.press_key("r").expect("press R");
    app.wait_for("text:2 of 2 decided").expect("both decided");
    assert!(
        app.shows("no check") && app.shows("Rejected"),
        "the decided hunk stays docked: {:?}",
        app.screen().texts()
    );
    assert!(
        app.screen()
            .matches("id:revision-accept")
            .expect("the selector"),
        "it can be decided again: {:?}",
        app.screen().texts()
    );
    let done = app
        .screen()
        .span_style("text:Done")
        .expect("the Done label");
    assert_eq!(
        done.color,
        if dark {
            tokens::DARK.ink
        } else {
            tokens::LIGHT.ink
        },
        "Done is the primary action once every hunk is decided"
    );

    app.press_key("ctrl+z").expect("undo");
    app.wait_for("text:1 of 2 decided")
        .expect("the decision is back");
    assert!(
        app.screen()
            .matches("id:revision-accept")
            .expect("the selector"),
        "the docked proposal is back: {:?}",
        app.screen().texts()
    );

    app.press("label:Revision hunk 1").expect("press the row");
    app.wait_for("text:compiles but")
        .expect("the first hunk docks on the mouse press");

    app.press_key("ctrl+enter").expect("press Ctrl+Enter");
    app.wait_for("text:/^Approved changes applied to the document/")
        .expect("Done ran from the keyboard");
    app.wait_for("text:1 not applied")
        .expect("the undecided hunk was discarded, not written");
}

#[component]
fn CopyStatusProbe() -> impl IntoElement {
    let state = AppState::new();
    open_probe_document(&state, PROBE_TEXT);
    present(&state, PROBE_TEXT, TWO_CHANGES);
    let status_state = state.clone();
    view()
        .flex_col()
        .child(text(move || status_state.status.get().text.clone()).test_id("status-line"))
        .child(field(state, Language::English))
}

#[test]
fn copy_reports_its_status() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        CopyStatusProbe,
    >()))
    .expect("start the probe");
    app.wait_for("id:revision-copy").expect("the copy action");
    app.press("id:revision-copy").expect("press Copy");
    app.wait_for("text:Approved result copied to the clipboard.")
        .expect("Copy reports its status");
}

#[component]
fn ColumnMarksProbe() -> impl IntoElement {
    let state = AppState::new();
    open_probe_document(&state, PROBE_TEXT);
    present(&state, PROBE_TEXT, TWO_CHANGES);
    let marks_state = state.clone();
    let edit_state = state.clone();
    let other_state = state.clone();
    view()
        .child(text(move || {
            marks_state.active_tab().map_or_else(
                || "marks: no tab".to_owned(),
                |tab| describe_marks(&column_decorations(&marks_state, &tab)),
            )
        }))
        .child(text("edit-first").on_press(move || {
            if let Some(tab) = edit_state.active_tab() {
                let edited = tab.text.get().replacen("compiles but", "compiles, yet", 1);
                tab.text.set(SharedString::from(edited));
                tab.revision.update(|revision| *revision += 1);
                edit_state.note_edit(tab.id);
            }
        }))
        .child(text("other-document").on_press(move || other_state.new_document()))
        .child(field(state, Language::English))
}

fn describe_marks(decorations: &[EditorDecoration]) -> String {
    use nsh_core::StyleDecl;
    let cold = [
        StyleDecl::Set(
            StyleKey::TextDecorationLine,
            PropertyValue::TextDecoration(Some(TextDecoration {
                underline: true,
                line_through: true,
            })),
        ),
        StyleDecl::Set(
            StyleKey::TextDecorationColor,
            PropertyValue::Color(Some(tokens::palette().removed)),
        ),
        StyleDecl::Set(
            StyleKey::TextDecorationThickness,
            PropertyValue::OptPoints(Some(px(1.0))),
        ),
    ];
    let marks: Vec<String> = decorations
        .iter()
        .map(|decoration| {
            let struck_cold = decoration
                .style
                .as_ref()
                .is_some_and(|style| style.decls() == &cold[..])
                && decoration.line_style.is_none()
                && decoration.gutter.is_none()
                && decoration.class.is_none();
            let range = decoration.range;
            format!(
                "{}:{}-{}:{}{}",
                range.start.line,
                range.start.column,
                range.end.line,
                range.end.column,
                if struck_cold { "" } else { " (not cold)" }
            )
        })
        .collect();
    if marks.is_empty() {
        "marks: none".to_owned()
    } else {
        format!("marks: {}", marks.join(" "))
    }
}

#[test]
fn the_column_strikes_the_undecided_hunks_old_words_cold() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        ColumnMarksProbe,
    >()))
    .expect("start the probe");
    app.wait_for("text:marks: 0:0-0:12 0:13-0:21")
        .expect("each undecided hunk's old words are struck cold");

    app.press_key("a").expect("accept the first hunk");
    app.wait_for("text:marks: 0:14-0:22")
        .expect("the accepted hunk loses its mark, the other one moves");
    app.wait_for("text:Tighten the promise. · Accepted")
        .expect("the second hunk is docked");

    app.press_key("r").expect("reject the second hunk");
    app.wait_for("text:marks: none")
        .expect("a rejected hunk loses its marks");

    app.press_key("ctrl+z").expect("undo the rejection");
    app.wait_for("text:marks: 0:14-0:22")
        .expect("the undecided hunk is struck again");
    app.press_key("ctrl+z").expect("undo the accept");
    app.wait_for("text:marks: 0:0-0:12 0:13-0:21")
        .expect("the reviewed words are back, and struck");

    app.press("text:edit-first")
        .expect("edit inside the first hunk");
    app.wait_for("text:marks: 0:14-0:22")
        .expect("only the untouched hunk is marked, where it moved");

    app.press("text:other-document")
        .expect("open another document");
    app.wait_for("text:marks: none")
        .expect("another document carries no marks");
}
