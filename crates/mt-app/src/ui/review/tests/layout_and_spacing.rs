use super::*;

#[test]
fn review_sections_share_left_edges_without_large_gaps() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        ReviewLayoutProbe,
    >()))
    .expect("start the review layout probe");
    app.wait_for("id:review-findings-step")
        .expect("the findings stepper");

    let intent_label = s(S::Understood, Language::English);
    let legend_label = s(S::WordsSwatch, Language::English);
    let question_priority = priority_label(ClarificationPriority::Critical, Language::English);
    let action = VisibleContent::Control("review-prepare");
    let initial_sections_fit =
        section_gaps_fit(&app, &["review-intent", "review-legend", "review-actions"]);
    let initial_nodes = app.screen().layout_nodes();
    let legend_wraps_left = match (
        text_position(&app, intent_label),
        text_position(&app, legend_label),
        content_position(
            &app,
            VisibleContent::Control("review-legend-inferred-swatch"),
        ),
    ) {
        (Some((intent_x, _)), Some((stated_x, stated_y)), Some((inferred_x, inferred_y))) => {
            (stated_x - intent_x).abs() <= 0.5
                && (inferred_x - intent_x).abs() <= 0.5
                && inferred_y - stated_y > 0.5
        }
        _ => false,
    };
    let empty_sections_omitted = !initial_nodes.iter().any(|node| {
        matches!(
            node.test_id.as_deref(),
            Some("review-docked" | "review-questions")
        )
    });
    let initial_content_lefts = content_lefts(
        &app,
        &[
            VisibleContent::Text(intent_label),
            VisibleContent::Text(legend_label),
            action,
        ],
    );

    app.press("id:layout-show-questions")
        .expect("show a question section");
    app.wait_for("id:review-questions")
        .expect("the questions section");
    let question_content_lefts = content_lefts(
        &app,
        &[
            VisibleContent::Text(intent_label),
            VisibleContent::Text(question_priority),
            VisibleContent::Text(legend_label),
            action,
        ],
    );
    let question_sections_fit = section_gaps_fit(
        &app,
        &[
            "review-intent",
            "review-questions",
            "review-legend",
            "review-actions",
        ],
    );

    app.press("id:review-findings-step")
        .expect("show the selected finding");
    app.settle();
    let stepped_sections_fit = section_gaps_fit(
        &app,
        &[
            "review-intent",
            "review-docked",
            "review-questions",
            "review-legend",
            "review-actions",
        ],
    );
    let stepped_content_lefts = content_lefts(
        &app,
        &[
            VisibleContent::Text(intent_label),
            VisibleContent::Control("review-finding-kind"),
            VisibleContent::Text(question_priority),
            VisibleContent::Text(legend_label),
            action,
        ],
    );
    let nodes = app.screen().layout_nodes();
    let stepped_sections_present = nodes
        .iter()
        .any(|node| node.test_id.as_deref() == Some("review-docked"))
        && nodes
            .iter()
            .any(|node| node.test_id.as_deref() == Some("review-questions"));
    assert!(
        content_lefts_align(&initial_content_lefts),
        "intent, legend words, and Prepare left edges: {initial_content_lefts:?}"
    );
    assert!(
        content_lefts_align(&question_content_lefts),
        "intent, question, legend words, and Prepare left edges: {question_content_lefts:?}"
    );
    assert!(
        content_lefts_align(&stepped_content_lefts),
        "intent, finding kind, question, legend words, and Prepare left edges: {stepped_content_lefts:?}"
    );
    assert!(
        initial_sections_fit
            && legend_wraps_left
            && empty_sections_omitted
            && question_sections_fit
            && stepped_sections_fit
            && stepped_sections_present,
        "section gaps are at most {SPACE_XL}px; the legend wraps at its visible left edge"
    );
}

#[test]
fn review_section_gaps_include_notice_padding_in_each_state() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        ReviewSpacingProbe,
    >()))
    .expect("start the review spacing probe");
    app.wait_for("id:review-intent")
        .expect("the intent section");
    let intent_label = s(S::Understood, Language::English);
    let partial_label = i18n::t(Language::English, Key::ReviewPartial);
    let partial_hint = s(S::PartialHint, Language::English);
    let legend_label = s(S::StatedInTheText, Language::English);
    let mut gaps = Vec::new();
    gaps.push((
        "empty result: intent to legend",
        vertical_gap(
            section_extent(&app, "review-intent"),
            text_extent(&app, legend_label),
        ),
    ));

    app.press("id:spacing-questions")
        .expect("show a question section");
    app.wait_for("id:review-questions")
        .expect("question section");
    gaps.push((
        "intent to question",
        vertical_gap(
            section_extent(&app, "review-intent"),
            section_extent(&app, "review-questions"),
        ),
    ));
    gaps.push((
        "question to legend",
        vertical_gap(
            section_extent(&app, "review-questions"),
            section_extent(&app, "review-legend"),
        ),
    ));

    app.press("id:spacing-partial").expect("show partial state");
    app.wait_for("id:review-partial")
        .expect("partial notice detail");
    gaps.push((
        "partial notice to intent",
        vertical_gap(
            text_extent(&app, partial_hint),
            text_extent(&app, intent_label),
        ),
    ));
    gaps.push((
        "partial result sections",
        vertical_gap(
            section_extent(&app, "review-intent"),
            text_extent(&app, legend_label),
        ),
    ));

    app.press("id:spacing-stale").expect("show stale state");
    app.wait_for("id:review-stale").expect("stale notice");
    gaps.push((
        "stale notice to intent",
        vertical_gap(
            section_extent(&app, "review-stale"),
            text_extent(&app, intent_label),
        ),
    ));
    gaps.push((
        "stale result sections",
        vertical_gap(
            section_extent(&app, "review-intent"),
            text_extent(&app, legend_label),
        ),
    ));

    app.press("id:spacing-both")
        .expect("show both notice states");
    app.wait_for("id:review-partial")
        .expect("partial notice beside stale notice");
    gaps.push((
        "stale notice to partial notice",
        vertical_gap(
            section_extent(&app, "review-stale"),
            text_extent(&app, partial_label),
        ),
    ));
    gaps.push((
        "partial notice to intent",
        vertical_gap(
            text_extent(&app, partial_hint),
            text_extent(&app, intent_label),
        ),
    ));
    gaps.push((
        "combined result sections",
        vertical_gap(
            section_extent(&app, "review-intent"),
            text_extent(&app, legend_label),
        ),
    ));

    app.press("id:spacing-findings")
        .expect("show a result with findings");
    app.wait_for("id:review-findings-step")
        .expect("finding step control");
    app.press("id:review-findings-step")
        .expect("show the selected finding");
    app.wait_for("id:review-docked").expect("docked finding");
    gaps.push((
        "intent to finding",
        vertical_gap(
            section_extent(&app, "review-intent"),
            section_extent(&app, "review-docked"),
        ),
    ));
    gaps.push((
        "finding to legend",
        vertical_gap(
            section_extent(&app, "review-docked"),
            section_extent(&app, "review-legend"),
        ),
    ));
    let over_limit: Vec<_> = gaps
        .iter()
        .copied()
        .filter(|(_, gap)| !(-0.5..=SPACE_XL + 0.5).contains(gap))
        .collect();
    assert!(
        over_limit.is_empty(),
        "visible section gaps are at most {SPACE_XL}px: {over_limit:?}; measured={gaps:?}"
    );
}

#[test]
fn prepare_revision_and_close_share_the_action_row() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        ReviewLayoutProbe,
    >()))
    .expect("start the review layout probe");
    app.wait_for("id:review-prepare")
        .expect("the prepare action");
    let nodes = app.screen().layout_nodes();
    let node = |id: &str| {
        nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("the `{id}` control is laid out"))
    };
    let row = node("review-actions");
    let prepare = node("review-prepare");
    let close = node("review-close");
    let prepare_center = prepare.bounds.origin.y.0 + prepare.bounds.size.height.0 / 2.0;
    let close_center = close.bounds.origin.y.0 + close.bounds.size.height.0 / 2.0;
    assert!(
        prepare.parent == row.id
            && close.parent == row.id
            && (prepare_center - close_center).abs() <= 0.5
            && prepare.bounds.origin.x.0 < close.bounds.origin.x.0,
        "prepare and close are adjacent actions in one row"
    );
}

#[component]
pub(super) fn ReviewLayoutProbe() -> impl IntoElement {
    let state = AppState::new();
    state.review_view.set(Some(layout_review()));
    let question_state = with_question(layout_review());
    view()
        .test_id("review-layout-probe")
        .flex_col()
        .w(px(220.0))
        .h(px(720.0))
        .child(review_state_control(
            "layout-show-questions",
            &state,
            question_state,
        ))
        .child(field(state, Language::English))
}

#[component]
fn ReviewSpacingProbe() -> impl IntoElement {
    let state = AppState::new();
    state
        .review_view
        .set(Some(spacing_review(false, false, false)));
    view()
        .flex_col()
        .w(px(760.0))
        .h(px(720.0))
        .child(
            view()
                .flex_row()
                .child(review_spacing_control(
                    "spacing-partial",
                    &state,
                    true,
                    false,
                    false,
                ))
                .child(review_spacing_control(
                    "spacing-stale",
                    &state,
                    false,
                    true,
                    false,
                ))
                .child(review_spacing_control(
                    "spacing-both",
                    &state,
                    true,
                    true,
                    false,
                ))
                .child(review_spacing_control(
                    "spacing-findings",
                    &state,
                    false,
                    false,
                    true,
                ))
                .child(review_state_control(
                    "spacing-questions",
                    &state,
                    with_question(spacing_review(false, false, false)),
                )),
        )
        .child(field(state, Language::English))
}
