use mt_core::review::SourceLocation;
use nsh_base::editor::{EditorGutterPlacement, EditorPosition, EditorRange};
use nsh_core::{Color, PropertyValue, StyleDecl, StyleKey, time::now};

use super::anchors::{Anchor, finding_range, position_of, resolve_anchors};
use super::paint::{
    alpha, ember_ink, inferred_decoration, stated_decoration, styled_bloom, styled_edge,
    styled_glyph, styled_haze, styled_plate, styled_tick, twin_decoration,
};
use super::*;
use crate::{state::ReviewFindingView, ui::tokens};

/// A finding anchored to exact bytes.
fn stated(text: &str, at: u64, len: u64) -> ReviewFindingView {
    ReviewFindingView {
        stated: true,
        text: text.to_owned(),
        location: Some(SourceLocation::bytes(at, at + len)),
    }
}

#[test]
fn byte_positions_count_lines_and_utf16_columns() {
    let text = "one\ntw\u{00e9}\u{4e2d}\nthree";
    assert_eq!(position_of(text, 0), EditorPosition::new(0, 0));
    assert_eq!(position_of(text, 4), EditorPosition::new(1, 0));
    let after = 4 + "tw\u{00e9}\u{4e2d}".len();
    assert_eq!(position_of(text, after), EditorPosition::new(1, 4));
    assert_eq!(
        position_of(text, "one\ntw\u{00e9}\u{4e2d}\n".len()),
        EditorPosition::new(2, 0)
    );
}

#[test]
fn a_stated_finding_lights_its_quote_inside_its_paragraph_anchor() {
    let text = "# Plan\n\nFirst sentence. Second sentence.\n";
    let quote = "Second sentence.";
    let paragraph = text.find("First").unwrap();
    let finding = stated(
        quote,
        paragraph as u64,
        "First sentence. Second sentence.".len() as u64,
    );
    let range = finding_range(text, &finding).expect("a range");
    assert_eq!(
        range.start,
        EditorPosition::new(2, "First sentence. ".len() as u32)
    );
    assert_eq!(
        range.end,
        EditorPosition::new(2, "First sentence. Second sentence.".len() as u32)
    );
}

#[test]
fn a_line_anchor_spans_its_lines_and_names_them() {
    let text = "a\nb\nc\nd\n";
    let finding = ReviewFindingView {
        stated: false,
        text: "because the middle lines say it".to_owned(),
        location: Some(SourceLocation::lines(2, 3)),
    };
    let range = finding_range(text, &finding).expect("a range");
    assert_eq!(range.start, EditorPosition::new(1, 0));
    assert_eq!(range.end, EditorPosition::new(2, 1));
    assert_eq!(finding_lines(&finding, text), Some((2, 3)));
}

#[test]
fn finding_lines_handles_ranges_ending_in_multibyte_characters() {
    let text = "第一行\n第二行中文\n第三行\n";
    let second_start = text.find("第二行").unwrap() as u64;
    let second_len = "第二行中文".len() as u64;
    let byte_finding = stated("第二行中文", second_start, second_len);
    assert_eq!(finding_lines(&byte_finding, text), Some((2, 2)));

    let line_finding = ReviewFindingView {
        stated: false,
        text: "跨行说明".to_owned(),
        location: Some(SourceLocation::lines(1, 2)),
    };
    assert_eq!(finding_lines(&line_finding, text), Some((1, 2)));
}

#[test]
fn the_heat_rises_cools_holds_and_drains() {
    let mut e = live(2);
    assert_eq!(heat_at(&e, 0, 0.0, false), 0.0);
    assert_eq!(heat_at(&e, 1, 0.0, false), 0.0);
    assert!((heat_at(&e, 0, IGNITE_MS, false) - 1.0).abs() < 0.001);
    assert!((heat_at(&e, 1, IGNITE_MS, false) - 1.0).abs() < 0.001);
    let cooled = heat_at(&e, 1, IGNITE_MS + COOL_MS, false);
    assert!((cooled - EMBER).abs() < 0.01, "cooled to {cooled}");
    e.focus = Some(1);
    e.focus_ms = 1000.0;
    assert_eq!(heat_at(&e, 1, 1000.0 + IGNITE_MS + COOL_MS, false), 1.0);
    e.cooling_since[0] = Some(Cooling {
        since: 1000.0,
        from: 1.0,
    });
    let losing = heat_at(&e, 0, 1000.0 + crate::ui::motion::COOL_TAU_MS, false);
    assert!(losing < 0.5 && losing > EMBER, "cooling from hot: {losing}");
    e.stale_ms = Some(2000.0);
    e.stale_sampled_ms = 2000.0;
    e.drain_ms = AFTERIMAGE_MS;
    assert_eq!(heat_at(&e, 1, 2000.0 + AFTERIMAGE_MS + 1.0, false), 0.0);
    e.stale_ms = None;
    e.focus = None;
    let stepped = heat_at(&e, 1, REDUCED_CROSSFADE_MS + 1.0, true);
    assert_eq!(stepped, EMBER);
}

/// A live result over `findings` stated findings, each anchored to "q",
/// with nothing focused and nothing drained.
fn live(findings: usize) -> Emission {
    let view = ReviewView {
        findings_anchored: vec![stated("q", 0, 1); findings],
        ..ReviewView::default()
    };
    Emission {
        anchors: resolve_anchors(&view, "q"),
        view: Some(view),
        tab_id: Some(1),
        arrived: Some(now()),
        focus: None,
        focus_ms: 0.0,
        focus_from: 0.0,
        cooling_since: vec![None; findings],
        stale_ms: None,
        stale_sampled_ms: 0.0,
        drain_ms: AFTERIMAGE_MS,
        motion_until_ms: 0.0,
        appearance: true,
        pulse: false,
        now_ms: 0.0,
    }
}

/// The heat of `e`'s finding `index` at each of `times`, asserting that
/// it only ever falls from `from`, never above it and never below
/// `floor`.
fn assert_cools(e: &Emission, index: usize, times: [f32; 6], floor: f32) {
    let mut last = heat_at(e, index, times[0], false);
    for at in times[1..].iter().copied() {
        let heat = heat_at(e, index, at, false);
        assert!(heat <= last + 1e-6, "cooling rose: {heat} after {last}");
        assert!(heat >= floor - 1e-6, "cooling fell below {floor}: {heat}");
        last = heat;
    }
}

#[test]
fn a_lit_finding_cools_from_hot_and_never_rises() {
    let mut e = live(1);
    e.focus = Some(0);
    e.focus_ms = 500.0;
    assert_eq!(heat_at(&e, 0, 1000.0, false), 1.0);
    let cooling = cooling_from(&e, 0, 1000.0, 1000.0, false);
    assert_eq!(
        cooling,
        Cooling {
            since: 1000.0,
            from: 1.0
        }
    );
    e.focus = None;
    e.cooling_since[0] = Some(cooling);
    assert!(
        heat_at(&e, 0, 1001.0, false) > 0.95,
        "the first frame after the focus leaves is still hot"
    );
    assert_cools(
        &e,
        0,
        [1000.0, 1001.0, 1016.0, 1100.0, 1420.0, 2260.0],
        EMBER,
    );
    assert!(
        (heat_at(&e, 0, 1000.0 + COOL_MS, false) - EMBER).abs() < 0.001,
        "a lit finding ends at EMBER"
    );
}

#[test]
fn a_finding_losing_the_focus_mid_ignite_cools_from_its_partial_heat() {
    let mut e = live(1);
    e.focus = Some(0);
    e.focus_ms = 955.0;
    assert!((heat_at(&e, 0, 1000.0, false) - 0.5).abs() < 1e-3);
    let cooling = cooling_from(&e, 0, 1000.0, 1000.0, false);
    assert!((cooling.from - 0.5).abs() < 1e-3, "{cooling:?}");
    e.focus = None;
    e.cooling_since[0] = Some(cooling);
    assert!(heat_at(&e, 0, 1000.0 + IGNITE_MS / 2.0, false) <= 0.5 + 1e-6);
    assert_cools(
        &e,
        0,
        [1000.0, 1001.0, 1016.0, 1100.0, 1420.0, 2260.0],
        EMBER,
    );
    assert!(
        (heat_at(&e, 0, 1000.0 + COOL_MS, false) - EMBER).abs() < 0.01,
        "it cools to EMBER, never through it"
    );
}

#[test]
fn a_finding_losing_the_focus_below_ember_stays_where_it_is() {
    let mut e = live(1);
    e.focus = Some(0);
    e.focus_ms = 991.0;
    let below = heat_at(&e, 0, 1000.0, false);
    assert!((below - 0.1).abs() < 1e-3, "{below}");
    let cooling = cooling_from(&e, 0, 1000.0, 1000.0, false);
    assert!((cooling.from - below).abs() < 1e-6);
    e.focus = None;
    e.cooling_since[0] = Some(cooling);
    for at in [1000.0, 1001.0, 1016.0, 1100.0, 1420.0, 2260.0] {
        assert!(
            (heat_at(&e, 0, at, false) - below).abs() < 1e-6,
            "a heat below EMBER never moves: {} at {at}",
            heat_at(&e, 0, at, false)
        );
    }
}

#[test]
fn a_finding_taking_the_focus_again_ignites_from_the_heat_it_shows() {
    let mut e = live(1);
    e.focus = Some(0);
    e.focus_ms = 1000.0;
    e.focus_from = EMBER;
    assert!((heat_at(&e, 0, 1000.0, false) - EMBER).abs() < 1e-6);
    let halfway = heat_at(&e, 0, 1000.0 + IGNITE_MS / 2.0, false);
    assert!(
        (halfway - (EMBER + (1.0 - EMBER) * 0.5)).abs() < 1e-4,
        "it rises from EMBER: {halfway}"
    );
    assert!((heat_at(&e, 0, 1000.0 + IGNITE_MS, false) - 1.0).abs() < 1e-4);
}

#[test]
fn a_stale_drain_never_brightens_a_still_rising_word() {
    let mut e = live(1);
    e.stale_ms = Some(20.0);
    e.stale_sampled_ms = 20.0;
    e.drain_ms = AFTERIMAGE_MS;
    let at_flip = heat_at(&e, 0, 20.0, false);
    assert!((at_flip - 20.0 / IGNITE_MS).abs() < 1e-4);
    let after = heat_at(&e, 0, 40.0, false);
    assert!(
        after < at_flip,
        "the drain only falls: {after} after {at_flip}"
    );
    assert!((after - at_flip * (1.0 - 20.0 / AFTERIMAGE_MS)).abs() < 1e-4);
}

#[test]
fn a_stale_flip_starts_from_the_frame_on_screen_however_old_it_is() {
    let mut e = live(1);
    e.now_ms = 60_000.0;
    e.stale_ms = Some(60_050.0);
    e.stale_sampled_ms = 60_000.0;
    e.drain_ms = AFTERIMAGE_MS;
    let displayed = heat_at(&e, 0, 60_000.0, false);
    let at_flip = heat_at(&e, 0, 60_050.0, false);
    assert!(
        (at_flip - displayed).abs() < 1e-6,
        "the flip frame is the frame on screen: {at_flip} vs {displayed}"
    );
    assert_eq!(heat_at(&e, 0, 60_050.0 + AFTERIMAGE_MS, false), 0.0);
    assert!(heat_at(&e, 0, 60_050.0 + AFTERIMAGE_MS / 2.0, false) > 0.0);
    assert!(
        heat_at(&e, 0, 60_000.0 + AFTERIMAGE_MS, false) > 0.0,
        "the drain ends after the edit, not after the sample"
    );
}

#[test]
fn the_clock_paints_one_frame_at_the_end_of_a_motion() {
    let mut e = live(1);
    e.motion_until_ms = 1000.0;
    e.now_ms = 984.0;
    assert!(painting_end(&e, 1017.0), "the step past the end paints it");
    e.now_ms = 1017.0;
    assert!(
        !painting_end(&e, 1050.0),
        "a settled column stops repainting"
    );
    e.motion_until_ms = 0.0;
    assert!(!painting_end(&e, 5000.0), "no motion, no end frame");
}

#[test]
fn the_reduced_motion_cooling_crossfades_and_never_rises() {
    assert_eq!(cool_from(1.0, 0.0, true), 1.0);
    let mut last = 1.0;
    for ms in [1.0, 16.0, 50.0, REDUCED_CROSSFADE_MS] {
        let heat = cool_from(1.0, ms, true);
        assert!(heat <= last + 1e-6, "the crossfade only falls");
        last = heat;
    }
    assert!((last - EMBER).abs() < 1e-6, "it lands on EMBER: {last}");
    assert_eq!(cool_from(0.1, REDUCED_CROSSFADE_MS, true), 0.1);
}

#[test]
fn the_reduced_arrival_crossfades_to_ember_without_a_flash() {
    let e = live(1);
    assert_eq!(heat_at(&e, 0, 0.0, true), 0.0);
    assert!(heat_at(&e, 0, REDUCED_CROSSFADE_MS / 4.0, true) <= EMBER);
    let mid = heat_at(&e, 0, REDUCED_CROSSFADE_MS / 2.0, true);
    assert!((mid - EMBER / 2.0).abs() < 1e-4, "half way to ember: {mid}");
    assert_eq!(heat_at(&e, 0, REDUCED_CROSSFADE_MS + 1.0, true), EMBER);
}

#[test]
fn a_drained_stated_finding_is_neutral_ink_on_the_ghost_plate() {
    for palette in [&tokens::DARK, &tokens::LIGHT] {
        assert_eq!(styled_glyph(0.0, palette), palette.afterimage_ink);
        assert_eq!(styled_plate(0.0, palette), palette.afterimage_plate);
        assert_eq!(alpha(styled_bloom(0.0, palette)), 0.0);
        assert_eq!(alpha(styled_tick(0.0, palette)), 0.0);
        let ember_glyph = styled_glyph(EMBER, palette);
        assert_eq!(ember_glyph, ember_ink(palette));
        assert_eq!(styled_glyph(1.0, palette), palette.hot);
        assert_eq!(styled_bloom(EMBER, palette), palette.ember_bloom);
        assert_eq!(styled_tick(EMBER, palette), palette.ember);
    }
}

#[test]
fn an_inferred_finding_hazes_the_air_and_keeps_the_glyphs_ink() {
    for palette in [&tokens::DARK, &tokens::LIGHT] {
        assert_eq!(
            alpha(styled_haze(EMBER, palette)),
            alpha(palette.haze),
            "the resting haze is the palette's"
        );
        assert!(
            alpha(styled_haze(1.0, palette)) > alpha(palette.haze),
            "HOT air hazes more"
        );
        let anchor = Anchor {
            range: EditorRange::new(EditorPosition::new(0, 0), EditorPosition::new(0, 1)),
            stated: false,
        };
        let decoration = inferred_decoration(&anchor, 1.0, palette);
        assert!(decoration.style.is_none(), "the glyphs stay ink");
        assert!(decoration.line_style.is_some(), "the line emits");
        assert!(decoration.gutter.is_some(), "with its edge");
    }
}

#[test]
fn a_stated_decoration_carries_the_glyph_plate_bloom_and_tick() {
    for palette in [&tokens::DARK, &tokens::LIGHT] {
        let anchor = Anchor {
            range: EditorRange::new(EditorPosition::new(0, 0), EditorPosition::new(0, 1)),
            stated: true,
        };
        let hot = stated_decoration(&anchor, 1.0, palette);
        assert!(hot.style.is_some() && hot.gutter.is_some());
        assert!(hot.line_style.is_none(), "stated light is on the words");
        assert!(
            !hot.style.as_ref().expect("a style").decls().is_empty(),
            "the span style carries declarations"
        );
        assert!(
            !hot.gutter
                .as_ref()
                .expect("a mark")
                .style
                .as_ref()
                .expect("a mark style")
                .decls()
                .is_empty(),
            "the tick carries declarations"
        );
        let inferred = inferred_decoration(&anchor, 1.0, palette);
        assert!(
            !inferred
                .line_style
                .as_ref()
                .expect("a line style")
                .decls()
                .is_empty(),
            "the haze carries declarations"
        );
        let drained = stated_decoration(&anchor, 0.0, palette);
        assert!(drained.style.is_some(), "the afterimage stays readable");
        assert!(drained.gutter.is_some());
    }
}

#[test]
fn a_twin_decoration_draws_nothing_but_carries_a_style() {
    let anchor = Anchor {
        range: EditorRange::new(EditorPosition::new(0, 0), EditorPosition::new(0, 1)),
        stated: true,
    };
    let twin = twin_decoration(&anchor);
    assert_eq!(twin.range, anchor.range);
    assert!(twin.class.is_none() && twin.line_style.is_none() && twin.gutter.is_none());
    let decls = twin.style.as_ref().expect("a style").decls();
    assert_eq!(decls.len(), 1, "one declaration, and it is transparent");
    assert_eq!(
        decls[0],
        StyleDecl::Set(
            StyleKey::BackgroundColor,
            PropertyValue::Color(Some(Color::TRANSPARENT))
        )
    );
}

/// What each decoration declares, key by key.
///
/// The editor replays a decoration's style through `Style::decls`, so the
/// keys are the whole contract: a style built from a refinement has none
/// and is dropped, and a colour declared as the wrong key (a glyph
/// colour where the row's background belongs) draws nothing where the
/// spec wants light. This is the regression guard for both.
#[test]
fn the_decorations_carry_the_declarations_the_editor_replays() {
    for palette in [&tokens::DARK, &tokens::LIGHT] {
        let anchor = Anchor {
            range: EditorRange::new(EditorPosition::new(0, 0), EditorPosition::new(0, 1)),
            stated: true,
        };

        let hot = stated_decoration(&anchor, 1.0, palette);
        let style = hot.style.as_ref().expect("a span style");
        let decls = style.decls();
        assert_eq!(decls.len(), 2, "{decls:?}");
        assert_eq!(
            decls[0],
            StyleDecl::Set(
                StyleKey::Color,
                PropertyValue::Color(Some(styled_glyph(1.0, palette)))
            )
        );
        assert!(
            matches!(
                &decls[1],
                StyleDecl::Set(StyleKey::BackgroundColor, PropertyValue::Color(Some(color)))
                    if alpha(*color) > 0.0
            ),
            "the under-bloom must be a visible span background: {decls:?}"
        );
        assert_eq!(styled_glyph(1.0, palette), palette.hot);

        let drained = stated_decoration(&anchor, 0.0, palette);
        let decls = drained.style.as_ref().expect("a style").decls();
        assert_eq!(decls.len(), 2, "{decls:?}");
        assert_eq!(
            decls[0],
            StyleDecl::Set(
                StyleKey::Color,
                PropertyValue::Color(Some(palette.afterimage_ink))
            )
        );
        assert_eq!(
            decls[1],
            StyleDecl::Set(
                StyleKey::BackgroundColor,
                PropertyValue::Color(Some(palette.afterimage_plate))
            )
        );

        let gutter = hot.gutter.as_ref().expect("a tick");
        assert_eq!(gutter.placement, EditorGutterPlacement::Lines);
        assert_eq!(
            gutter.style.as_ref().expect("a mark style").decls(),
            &[StyleDecl::Set(
                StyleKey::BackgroundColor,
                PropertyValue::Color(Some(styled_tick(1.0, palette)))
            )][..]
        );

        let inferred = inferred_decoration(&anchor, 1.0, palette);
        assert!(inferred.style.is_none(), "the glyphs stay ink");
        assert_eq!(
            inferred.line_style.as_ref().expect("a line style").decls(),
            &[StyleDecl::Set(
                StyleKey::BackgroundColor,
                PropertyValue::Color(Some(styled_haze(1.0, palette)))
            )][..]
        );
        let edge = inferred.gutter.as_ref().expect("an edge");
        assert_eq!(edge.placement, EditorGutterPlacement::Lines);
        assert_eq!(
            edge.style.as_ref().expect("a mark style").decls(),
            &[StyleDecl::Set(
                StyleKey::BackgroundColor,
                PropertyValue::Color(Some(styled_edge(1.0, palette)))
            )][..]
        );
    }
}
