use super::layout_and_spacing::ReviewLayoutProbe;
use super::*;

#[test]
fn questions_are_ordered_critical_first() {
    let questions = vec![
        question(ClarificationPriority::Low, "third"),
        question(ClarificationPriority::Critical, "first"),
        question(ClarificationPriority::Medium, "second"),
    ];
    assert_eq!(priority_order(&questions), vec![1, 2, 0]);
}

#[test]
fn the_current_question_is_the_first_unanswered_and_unskipped() {
    let questions = vec![
        question(ClarificationPriority::Critical, "first"),
        question(ClarificationPriority::High, "second"),
    ];
    let order = priority_order(&questions);
    let mut session = Session::default();
    assert_eq!(current_question(&session, &order), Some(0));
    session.answered.push(0);
    assert_eq!(current_question(&session, &order), Some(1));
    session.skipped.push(1);
    assert_eq!(current_question(&session, &order), None);
}

#[test]
fn every_copy_key_is_translated() {
    for key in [
        S::Lens,
        S::Understood,
        S::AllFields,
        S::WhyItMatters,
        S::Answer,
        S::Skip,
        S::Answered,
        S::Skipped,
        S::PrepareRevision,
        S::ReviewAgain,
        S::Close,
        S::Cancel,
        S::ReviewingWith,
        S::UsuallySeconds,
        S::Cancelled,
        S::Stale,
        S::NoModelSetUp,
        S::NoModelHint,
        S::OpenSettings,
        S::CouldNotPrepare,
        S::CouldNotPrepareHint,
        S::TryAgain,
        S::StatedInTheText,
        S::InferredLegend,
        S::WordsSwatch,
        S::TypeYourAnswer,
        S::StepThrough,
        S::StepFindings,
        S::StepFindingsBack,
        S::CouldNotRead,
        S::PartialHint,
        S::Empty,
    ] {
        assert!(!s(key, Language::English).is_empty());
        assert!(!s(key, Language::Chinese).is_empty());
    }
}

#[test]
fn the_line_label_reads_as_the_spec_writes_it() {
    assert_eq!(lines_label(14, 16), "lines 14–16");
    assert_eq!(lines_label(7, 7), "line 7");
}

#[test]
fn the_timeout_copy_is_the_core_request_timeout() {
    let seconds = REVIEW_REQUEST_TIMEOUT.as_secs().to_string();
    for language in [Language::English, Language::Chinese] {
        let copy = timed_out(language);
        assert!(copy.contains(&seconds), "{copy} names the timeout");
        // `Try again` is the button under it, not a second invitation.
        assert!(
            !copy.contains("Try again") && !copy.contains("重试"),
            "{copy}"
        );
    }
}

#[test]
fn the_step_hint_counts_findings() {
    assert_eq!(step_hint(0, Language::English), "No findings");
    assert_eq!(step_hint(1, Language::English), "1 finding");
    assert_eq!(step_hint(4, Language::English), "4 findings");
}

#[test]
fn an_idle_review_field_has_an_empty_state() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        EmptyReviewProbe,
    >()))
    .expect("start the empty review probe");
    app.wait_for("id:review-empty-copy")
        .expect("the empty state copy");
    let nodes = app.screen().layout_nodes();
    assert!(
        nodes
            .iter()
            .any(|node| node.test_id.as_deref() == Some("review-empty"))
            && nodes.iter().any(|node| {
                node.text
                    .as_ref()
                    .is_some_and(|text| text.text.text == s(S::Empty, Language::English))
            }),
        "the idle review field names its empty state"
    );
}

#[test]
fn only_a_waiting_review_shows_the_review_waiting_line() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        PendingConsentKindProbe,
    >()))
    .expect("start the pending-consent probe");
    app.first_render().expect("render the probe");
    let waiting = i18n::t(Language::English, Key::ReviewWaiting);

    app.press("id:pending-consent-translation")
        .expect("show a Translation consent");
    app.wait_for("text:kind:Translation")
        .expect("the Translation consent is pending");
    assert!(
        !app.shows(waiting),
        "a Translation consent showed the Review waiting line: {:?}",
        app.screen().texts()
    );

    app.press("id:pending-consent-revision")
        .expect("show a Revision consent");
    app.wait_for("text:kind:Revision")
        .expect("the Revision consent is pending");
    assert!(
        !app.shows(waiting),
        "a Revision consent showed the Review waiting line: {:?}",
        app.screen().texts()
    );

    app.press("id:pending-consent-review")
        .expect("show a Review consent");
    app.wait_for("text:kind:Review")
        .expect("the Review consent is pending");
    assert!(
        app.shows(waiting),
        "a waiting Review lost its waiting line: {:?}",
        app.screen().texts()
    );
}

#[test]
fn an_empty_review_result_uses_the_empty_state() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        EmptyReviewResultProbe,
    >()))
    .expect("start the empty result probe");
    app.wait_for("id:review-empty-copy")
        .expect("the empty state copy");
    let nodes = app.screen().layout_nodes();
    assert!(
        nodes
            .iter()
            .any(|node| node.test_id.as_deref() == Some("review-empty"))
            && nodes.iter().any(|node| {
                node.text
                    .as_ref()
                    .is_some_and(|text| text.text.text == s(S::Empty, Language::English))
            })
            && !nodes
                .iter()
                .any(|node| node.test_id.as_deref() == Some("review-prepare")),
        "a content-free result shows the empty state without revision actions"
    );
}

#[test]
fn zero_findings_hide_the_step_hint_and_controls() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        ZeroFindingsStepperProbe,
    >()))
    .expect("start the zero-findings probe");
    app.wait_for("id:review-findings-count")
        .expect("the zero count");
    let nodes = app.screen().layout_nodes();
    assert!(
        nodes.iter().any(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.text == "No findings")
        }) && !nodes.iter().any(|node| {
            matches!(
                node.test_id.as_deref(),
                Some("review-findings-step" | "review-findings-back")
            ) || node
                .text
                .as_ref()
                .is_some_and(|text| text.text.text == "to step through")
        }),
        "zero findings keep the count and hide J/K stepping"
    );
}

#[test]
fn findings_count_uses_the_mono_family() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        ReviewLayoutProbe,
    >()))
    .expect("start the review layout probe");
    app.wait_for("id:review-findings-count")
        .expect("the findings count");
    assert_eq!(
        app.screen()
            .span_style("id:review-findings-count >> text:1 finding")
            .expect("the count text")
            .font_family
            .expect("the count font")
            .name()
            .as_ref(),
        tokens::FONT_SOURCE
    );
}

#[test]
fn review_voice_emits_model_styles_for_latin_and_cjk() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<ReviewVoiceProbe>().tokens(tokens::theme()),
    ))
    .expect("start the Review voice probe");
    app.wait_for("text:Review voice: Latin, 中文.")
        .expect("the mixed-script model voice");

    for (selector, expected) in [
        (
            "text:Latin",
            (
                TYPE_MODEL,
                TYPE_MODEL_LINE,
                WEIGHT_MODEL.0,
                tokens::FONT_MODEL,
            ),
        ),
        (
            "text:中文",
            (
                TYPE_MODEL + 1.0,
                TYPE_MODEL_LINE,
                WEIGHT_MODEL.0 + 100,
                tokens::FONT_UI,
            ),
        ),
    ] {
        let style = app.screen().span_style(selector).expect(selector);
        assert_eq!(
            (
                style.font_size.0,
                style.line_height.0,
                style.font_weight,
                style.font_family.unwrap().name().to_string(),
            ),
            (expected.0, expected.1, expected.2, expected.3.to_owned(),),
            "{selector}"
        );
    }
}

#[test]
fn a_long_all_fields_entry_wraps_instead_of_clipping() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        ReviewFieldsWrapProbe,
    >()))
    .expect("start the Review fields probe");
    app.wait_for("id:review-all-fields")
        .expect("the All fields control");
    app.press("id:review-all-fields").expect("open All fields");
    app.wait_for("id:review-fields").expect("the fields scroll");
    let (top, bottom) = text_extent(&app, WRAPPING_FIELD_ITEM);
    assert!(
        bottom - top >= 2.0 * TYPE_UI_LINE,
        "the long entry lays out at least two lines: {:.1}pt",
        bottom - top
    );
}

#[test]
fn production_cjk_optics_step_the_size_and_weight_of_cjk_only() {
    let optics = tokens::CJK_OPTICS;
    assert_eq!(optics.size(TYPE_MODEL, false), TYPE_MODEL);
    assert_eq!(optics.weight(WEIGHT_MODEL, false), WEIGHT_MODEL);
    assert_eq!(optics.size(TYPE_MODEL, true), TYPE_MODEL + 1.0);
    assert_eq!(optics.weight(WEIGHT_MODEL, true).0, WEIGHT_MODEL.0 + 100);
    assert!(optics.changes_weight());
}

#[test]
fn review_failures_use_danger_while_cancellation_stays_neutral() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        FailureColorProbe,
    >()))
    .expect("start the review failure probe");
    app.set_environment("light mode", |env| {
        env.color_scheme = nsh_core::platform::ColorScheme::Light
    })
    .expect("light mode");
    app.wait_for("text:Provider failed")
        .expect("the provider failure");
    for (selector, color) in [
        ("text:/^Provider failed$/", tokens::LIGHT.danger),
        ("text:/^Cancelled — nothing changed\\.$/", tokens::LIGHT.ink),
    ] {
        assert_eq!(
            app.screen().span_style(selector).expect(selector).color,
            color
        );
    }
}

#[component]
fn ReviewVoiceProbe() -> impl IntoElement {
    global::<Option<tokens::CjkOptics>>().set(Some(tokens::CJK_OPTICS_CAPTURE_VARIANTS[2].optics));
    let state = AppState::new();
    state.review_view.set(Some(ReviewView {
        sections: vec![crate::state::ReviewSection {
            title: "Intent".to_owned(),
            items: vec!["Review voice: Latin, 中文.".to_owned()],
        }],
        ..ReviewView::default()
    }));
    view()
        .w(px(760.0))
        .h(px(720.0))
        .child(field(state, Language::English))
}

/// One Review section's entry long enough to wrap in the field's column.
const WRAPPING_FIELD_ITEM: &str = "The scope covers the endpoint, the credential, the request body, the response body, \
     the retry policy, and every header the client sends; each stays inside the line of \
     responsibility its own review names, and none of it reaches the document.";

#[component]
fn ReviewFieldsWrapProbe() -> impl IntoElement {
    let state = AppState::new();
    state.review_view.set(Some(ReviewView {
        status: "Review ready".to_owned(),
        sections: vec![
            crate::state::ReviewSection {
                title: "Intent".to_owned(),
                items: vec!["The document's intent".to_owned()],
            },
            crate::state::ReviewSection {
                title: "Scope".to_owned(),
                items: vec![WRAPPING_FIELD_ITEM.to_owned()],
            },
        ],
        ..ReviewView::default()
    }));
    view()
        .w(px(760.0))
        .h(px(720.0))
        .child(field(state, Language::English))
}

#[component]
fn EmptyReviewProbe() -> impl IntoElement {
    let state = AppState::new();
    state.review_open.set(true);
    view()
        .flex_col()
        .w(px(760.0))
        .h(px(720.0))
        .child(field(state, Language::English))
}

#[component]
fn PendingConsentKindProbe() -> impl IntoElement {
    let state = AppState::new();
    state.review_open.set(true);
    let translation = state.clone();
    let revision = state.clone();
    let review = state.clone();
    let kind = state.clone();
    view()
        .flex_col()
        .w(px(760.0))
        .h(px(720.0))
        .child(
            text(move || match kind.pending_consent_kind() {
                Some(kind) => format!("kind:{kind:?}"),
                None => "kind:none".to_owned(),
            })
            .test_id("pending-consent-kind"),
        )
        .child(
            text("translation")
                .test_id("pending-consent-translation")
                .on_press(move || {
                    translation.clear_consent_for_test();
                    translation.show_bare_consent_for_test(RequestKind::Translation, "translation");
                }),
        )
        .child(
            text("revision")
                .test_id("pending-consent-revision")
                .on_press(move || {
                    revision.clear_consent_for_test();
                    revision.show_bare_consent_for_test(RequestKind::Revision, "revision");
                }),
        )
        .child(
            text("review")
                .test_id("pending-consent-review")
                .on_press(move || {
                    review.clear_consent_for_test();
                    review.show_bare_consent_for_test(RequestKind::Review, "review");
                }),
        )
        .child(field(state, Language::English))
}

#[component]
fn EmptyReviewResultProbe() -> impl IntoElement {
    let state = AppState::new();
    state.review_view.set(Some(ReviewView::default()));
    view()
        .flex_col()
        .w(px(760.0))
        .h(px(720.0))
        .child(field(state, Language::English))
}

#[component]
fn ZeroFindingsStepperProbe() -> impl IntoElement {
    let state = AppState::new();
    view()
        .test_id("zero-findings-stepper-probe")
        .child(findings_stepper(&state, session(), Language::English, 0))
}

#[component]
fn FailureColorProbe() -> impl IntoElement {
    let state = AppState::new();
    let failed = ReviewView {
        status: "Provider failed".to_owned(),
        diagnostic: Some("The request failed.".to_owned()),
        failure: Some(ReviewFailure::Other),
        ..ReviewView::default()
    };
    let cancelled = ReviewView {
        failure: Some(ReviewFailure::Cancelled),
        ..ReviewView::default()
    };
    view()
        .flex_col()
        .w(px(760.0))
        .h(px(720.0))
        .child(failure_block(state.clone(), Language::English, &failed))
        .child(failure_block(state, Language::English, &cancelled))
}
