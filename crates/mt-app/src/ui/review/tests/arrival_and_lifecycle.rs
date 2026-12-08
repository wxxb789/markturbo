use nsh_core::Points;

use super::*;

#[component]
fn BusyProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let tab = state.active.get().expect("the probe document");
    let arm_state = state.clone();
    let start_state = state.clone();
    view()
        .test_id("busy-probe")
        .flex_col()
        .w(px(400.0))
        .h(px(200.0))
        .child(
            text({
                let state = state.clone();
                move || {
                    format!(
                        "{}:{}",
                        state.review_busy(),
                        state.request_ticket_for_test(RequestKind::Review)
                    )
                }
            })
            .test_id("busy-state"),
        )
        .child(
            view()
                .test_id("busy-arm")
                .w_full()
                .h(px(24.0))
                .on_press(move || arm_state.arm_request_for_test(RequestKind::Review, tab)),
        )
        .child(
            view()
                .test_id("busy-start")
                .w_full()
                .h(px(24.0))
                .on_press(move || start_state.start_review()),
        )
}

fn questioned_view() -> ReviewView {
    ReviewView {
        sections: vec![crate::state::ReviewSection {
            title: "Stated goal".to_owned(),
            items: vec!["one".to_owned()],
        }],
        questions_detail: vec![ReviewQuestionView {
            priority: ClarificationPriority::High,
            question: "Which one?".to_owned(),
            impact: None,
        }],
        ..ReviewView::default()
    }
}

/// The whole room over a document; the result arrives the moment the
/// source editor takes the keyboard, as a slow provider's answer would.
#[component]
fn ArrivalDuringTypingProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    if let Some(tab) = state.active_tab() {
        tab.text.set(SharedString::from(
            "probe
",
        ));
    }
    state.review_open.set(true);
    state
        .revision_questions
        .set(vec![crate::state::RevisionQuestionView {
            ordinal: 0,
            question: "Which one?".to_owned(),
            priority: format!("{:?}", ClarificationPriority::High),
            answer: signal(String::new()),
        }]);
    let arrive = state.clone();
    effect(move || {
        if arrive.source_editor_focused.get() {
            arrive.review_view.set(Some(questioned_view()));
        }
    });
    let text_state = state.clone();
    view()
        .flex_col()
        .h(relative(1.0))
        .child(
            text(move || {
                if text_state
                    .active_tab()
                    .is_some_and(|tab| tab.text.get().contains('q'))
                {
                    "typed"
                } else {
                    "untouched"
                }
            })
            .test_id("editor-state"),
        )
        .child(crate::ui::shell::shell(
            state,
            Language::English,
            crate::ui::tokens::Layout::Wide,
        ))
}

#[test]
fn an_arriving_result_does_not_steal_the_keyboard_from_the_editor() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        ArrivalDuringTypingProbe,
    >()))
    .expect("start the shell");
    app.set_viewport(Size {
        width: Points(1440.0),
        height: Points(900.0),
    })
    .expect("a 1440x900 window");
    app.first_render().expect("first render");
    app.wait_for("label:Markdown source").expect("the editor");
    app.type_text("label:Markdown source", "x")
        .expect("type in the editor");
    app.wait_for("id:review-question")
        .expect("the result arrives while the editor holds the keyboard");
    app.settle();
    app.press_key("q").expect("keep typing");
    app.wait_for("text:typed")
        .expect("the editor kept the keyboard");
    let answer = app
        .screen()
        .input_text("id:review-answer-input")
        .expect("the answer input")
        .expect("the answer field is on screen");
    assert!(
        answer.is_empty(),
        "the question did not take the character: {answer:?}"
    );
}

// The room during the reported sequence: a Revision is busy, a Review
// consent card waits, and then the Revision's answer arrives, so the
// Review field mounts after the card with a newer Escape binding.
#[component]
fn EscapeAfterTheCardProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let tab = state.active_tab().expect("the tab");
    state.review_view.set(Some(ReviewView {
        status: "kept".to_owned(),
        tab_id: Some(tab.id),
        ..ReviewView::default()
    }));
    state.review_open.set(true);
    state.arm_request_for_test(RequestKind::Revision, tab.id);
    state.show_bare_consent_for_test(RequestKind::Review, "disclosure text");
    let arrive = state.clone();
    effect(move || {
        let arrive = arrive.clone();
        let _timer = set_timeout(Duration::from_millis(50), move || {
            arrive.finish_request_for_test(RequestKind::Revision, tab.id);
        });
    });
    crate::ui::shell::shell(state, Language::English, crate::ui::tokens::Layout::Wide)
}

#[test]
fn escape_cancels_the_card_after_the_review_field_mounts() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        EscapeAfterTheCardProbe,
    >()))
    .expect("start the shell");
    app.set_viewport(Size {
        width: Points(1440.0),
        height: Points(900.0),
    })
    .expect("a 1440x900 window");
    app.first_render().expect("first render");
    app.wait_for("id:consent-card").expect("the card");
    // The Revision's answer arrives and the tab shows no proposal: the
    // Review field mounts after the card, its Escape binding newer.
    app.wait_for("id:review-field")
        .expect("the Review field mounted over the waiting card");
    app.press_key("escape").expect("escape");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the card's cancel ran");
}

/// The whole room over a document; a result with no questions arrives the
/// moment the source editor takes the keyboard.
#[component]
fn ArrivalWithoutQuestionsProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    if let Some(tab) = state.active_tab() {
        tab.text.set(SharedString::from("probe\n"));
    }
    state.review_open.set(true);
    let arrive = state.clone();
    effect(move || {
        if arrive.source_editor_focused.get() {
            arrive.review_view.set(Some(ReviewView {
                sections: vec![crate::state::ReviewSection {
                    title: "Stated goal".to_owned(),
                    items: vec!["one".to_owned()],
                }],
                ..ReviewView::default()
            }));
        }
    });
    let text_state = state.clone();
    view()
        .flex_col()
        .h(relative(1.0))
        .child(
            text(move || {
                if text_state
                    .active_tab()
                    .is_some_and(|tab| tab.text.get().contains('q'))
                {
                    "typed"
                } else {
                    "untouched"
                }
            })
            .test_id("editor-state"),
        )
        .child(crate::ui::shell::shell(
            state,
            Language::English,
            crate::ui::tokens::Layout::Wide,
        ))
}

#[test]
fn an_arriving_result_without_questions_does_not_steal_the_keyboard() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        ArrivalWithoutQuestionsProbe,
    >()))
    .expect("start the shell");
    app.set_viewport(Size {
        width: Points(1440.0),
        height: Points(900.0),
    })
    .expect("a 1440x900 window");
    app.first_render().expect("first render");
    app.wait_for("label:Markdown source").expect("the editor");
    app.type_text("label:Markdown source", "x")
        .expect("type in the editor");
    app.wait_for("id:review-prepare")
        .expect("the result arrives while the editor holds the keyboard");
    app.settle();
    app.press_key("q").expect("keep typing");
    app.wait_for("text:typed")
        .expect("the editor kept the keyboard");
    assert!(
        app.screen().matches("id:review-answer-input") == Ok(false),
        "no question input exists to take the keyboard"
    );
}

#[test]
fn arrival_focus_never_takes_the_keyboard_from_the_editor() {
    assert_eq!(arrival_focus(false, Some(2), true, false), None);
    assert_eq!(
        arrival_focus(false, Some(2), false, false),
        Some(Focus::Answer(2))
    );
    assert_eq!(
        arrival_focus(true, Some(2), true, false),
        None,
        "a stale background result must not take the keyboard either"
    );
    assert_eq!(
        arrival_focus(true, Some(2), false, false),
        Some(Focus::ReviewAgain),
        "a stale result focuses Review again only without the editor"
    );
    assert_eq!(
        arrival_focus(false, None, true, false),
        None,
        "a background result with no questions must not take the keyboard"
    );
    assert_eq!(
        arrival_focus(false, None, false, false),
        Some(Focus::Prepare)
    );
    assert_eq!(
        arrival_focus(false, Some(2), false, true),
        None,
        "an open consent card keeps the keyboard from every arrival"
    );
    assert_eq!(
        arrival_focus(true, Some(2), false, true),
        None,
        "a card keeps the keyboard from a stale arrival too"
    );
    assert_eq!(
        arrival_focus(false, None, false, true),
        None,
        "a card keeps the keyboard from the Prepare action too"
    );
}

/// Preparing a review supersedes whatever was in flight: the loading flag
/// its task would have cleared goes straight away, so an early return
/// (no request can be prepared in this probe) cannot leave the field
/// saying `Reviewing…` with nothing in flight.
#[test]
fn preparing_a_review_clears_the_loading_state_it_supersedes() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<BusyProbe>()))
        .expect("start the probe");
    app.wait_for("id:busy-state").expect("the probe renders");
    app.settle();
    assert_eq!(text_of(&app, "busy-state"), "false:0");
    app.press("id:busy-arm").expect("arm the loading state");
    app.settle();
    assert_eq!(text_of(&app, "busy-state"), "true:1");
    app.press("id:busy-start").expect("prepare another review");
    app.settle();
    assert_eq!(
        text_of(&app, "busy-state"),
        "false:2",
        "the superseded loading state must go with its request"
    );
}

/// The unavailable state with no configured model: Settings leads, and
/// `Try again` stays reachable beside it.
#[component]
fn NotSetUpReviewProbe() -> impl IntoElement {
    let state = AppState::new();
    state.review_open.set(true);
    state
        .review_unavailable
        .set(Some(ReviewUnavailable::NotSetUp));
    view()
        .flex_col()
        .w(px(760.0))
        .h(px(720.0))
        .child(field(state, Language::English))
}

#[test]
fn no_model_set_up_offers_try_again_and_settings() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        NotSetUpReviewProbe,
    >()))
    .expect("start the probe");
    app.wait_for("id:review-open-settings")
        .expect("the Settings action");
    app.wait_for("id:review-again")
        .expect("the Try again action");
    assert!(
        app.shows(s(S::TryAgain, Language::English)),
        "Try again is rendered"
    );
}

/// The whole room over a review result, for the Escape focus round-trip.
#[component]
fn EscapeFocusProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    if let Some(tab) = state.active_tab() {
        tab.text.set(SharedString::from("probe\n"));
    }
    state.review_view.set(Some(ReviewView::default()));
    state.review_open.set(true);
    let text_state = state.clone();
    view()
        .flex_col()
        .h(relative(1.0))
        .child(
            text(move || {
                if text_state
                    .active_tab()
                    .is_some_and(|tab| tab.text.get().contains('q'))
                {
                    "typed"
                } else {
                    "untouched"
                }
            })
            .test_id("escape-editor-state"),
        )
        .child(crate::ui::shell::shell(
            state,
            Language::English,
            crate::ui::tokens::Layout::Wide,
        ))
}

#[test]
fn escape_closes_the_result_and_returns_focus_to_the_editor() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        EscapeFocusProbe,
    >()))
    .expect("start the shell");
    app.set_viewport(Size {
        width: Points(1440.0),
        height: Points(900.0),
    })
    .expect("a 1440x900 window");
    app.first_render().expect("first render");
    app.wait_for("id:review-empty").expect("the result field");
    app.press_key("escape").expect("close the review");
    app.wait_for_gone("id:review-field", Duration::from_secs(2))
        .expect("the field closed");
    app.press_key("q").expect("type into the focused editor");
    app.wait_for("text:typed")
        .expect("the source buffer receives the character");
}

const UNSET_SOURCE: &str = "# Plan\n\nKeep this text.\n";

/// The whole room over one clean document, on an endpoint no environment
/// key is allowed for and an empty credential store: no model is set up,
/// and nothing can reach the platform's secure store or the network.
/// Beside the room, the document's exact text and dirty flag.
fn not_set_up_room(language: Language) -> impl IntoElement {
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    state.settings.update(|settings| {
        settings.language = language;
        settings.model_provider = mt_core::model::Provider::OpenAiResponses.key().to_owned();
        settings.model_base_url = "https://review.markturbo-test.invalid/v1/".to_owned();
        settings.model_environment_key_identity = String::new();
    });
    state.new_document();
    let tab = state.active_tab().expect("the new document");
    tab.text.set(SharedString::from(UNSET_SOURCE));
    let (source, dirty) = (tab.text, tab.dirty);
    view()
        .flex_1()
        .w_full()
        .h(relative(1.0))
        .child(text(move || {
            format!("Probe: {:?} dirty={}", source.get(), dirty.get())
        }))
        .child(crate::ui::shell::shell(
            state,
            language,
            crate::ui::tokens::Layout::Wide,
        ))
}

#[component]
fn NotSetUpProbe() -> impl IntoElement {
    not_set_up_room(Language::English)
}

#[component]
fn NotSetUpChineseProbe() -> impl IntoElement {
    not_set_up_room(Language::Chinese)
}

/// `Ctrl+Enter` from the focused source editor with no model set up:
/// the field says so, with the way to Settings, and the document's text
/// and dirty flag are as they were. Returns the app with the diagnostic
/// on screen.
fn review_says_not_set_up<P: Component>(
    headline: &str,
    open_settings: &str,
) -> nsh_testing::Headless
where
    P::Props: Default,
{
    let mut engine = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<P>());
    engine.environment.os = nsh_core::platform::Os::Windows;
    engine.environment.idiom = nsh_core::platform::Idiom::Desktop;
    // The viewport before the window opens: the declared window sizes
    // itself from it, so the probe lays out at this size.
    engine.viewport = nsh_core::Size::new(nsh_engine::Points(1440.0), nsh_engine::Points(900.0));
    let mut app = nsh_testing::Headless::start(engine).expect("start the probe");
    let probe = format!("Probe: {UNSET_SOURCE:?} dirty=false");
    app.wait_for(&format!("text:{probe}"))
        .expect("the clean document");
    app.wait_for("label:Markdown source")
        .expect("the source editor");
    app.type_text("label:Markdown source", "")
        .expect("focus the editor");
    assert_eq!(
        app.screen()
            .count("id:review-unavailable")
            .expect("the selector"),
        0,
        "nothing says so before Review is asked for"
    );
    app.press_key("ctrl+enter").expect("press Ctrl+Enter");
    // Review prepares off the UI thread; under a loaded parallel suite
    // that can outlast the default wait, as in the other Review tests.
    app.wait_for_within("id:review-unavailable", std::time::Duration::from_secs(20))
        .expect("Review says why it cannot run");
    let screen = app.screen();
    for (what, copy) in [("headline", headline), ("way forward", open_settings)] {
        assert!(
            screen
                .matches(&format!("id:review-unavailable >> text:{copy}"))
                .expect("the selector"),
            "the {what} `{copy}`: {:?}",
            screen.texts()
        );
    }
    assert!(
        app.shows(&probe),
        "the text and dirty flag are unchanged: {:?}",
        app.screen().texts()
    );
    app
}

#[test]
fn review_without_a_model_says_no_model_set_up() {
    review_says_not_set_up::<NotSetUpProbe>("No model set up", "Open settings");
}

#[test]
fn review_without_a_model_says_so_in_chinese() {
    review_says_not_set_up::<NotSetUpChineseProbe>("未配置模型", "打开设置");
}

/// With no model set up, the field's Close takes the diagnostic away,
/// and the title menu's Review row brings it back; neither touches the
/// document's text or dirty flag.
#[test]
fn review_without_a_model_closes_and_the_menu_row_shows_it_again() {
    let mut app = review_says_not_set_up::<NotSetUpProbe>("No model set up", "Open settings");
    let probe = format!("Probe: {UNSET_SOURCE:?} dirty=false");

    app.press("id:review-close").expect("close the field");
    app.wait_for_gone("id:review-unavailable", std::time::Duration::from_secs(5))
        .expect("Close takes the diagnostic away");

    app.press("id:title-settings").expect("open the title menu");
    app.press("id:title-menu-review-selection")
        .expect("the menu's Review row");
    app.wait_for_within("id:review-unavailable", std::time::Duration::from_secs(20))
        .expect("the menu row says why Review cannot run");
    assert!(
        app.shows(&probe),
        "the text and dirty flag are unchanged: {:?}",
        app.screen().texts()
    );
}
