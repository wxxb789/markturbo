//! Decoration styling and heat-to-colour mapping for review findings.

use nsh_base::editor::{EditorDecoration, EditorGutterMark, EditorGutterPlacement};
use nsh_core::{Color, PropertyValue, StyleDecl, StyleKey, element::Style};

use super::anchors::Anchor;
use crate::ui::{
    motion::EMBER,
    tokens::{Palette, with_alpha},
};

/// A heat as its two levels: how much it emits (`0` nothing, `1` emitting)
/// and its temperature among emitters (`0` ember, `1` HOT).
fn levels(heat: f32) -> (f32, f32) {
    let heat = heat.clamp(0.0, 1.0);
    let live = (heat / EMBER).clamp(0.0, 1.0);
    let temperature = ((heat - EMBER) / (1.0 - EMBER)).clamp(0.0, 1.0);
    (live, temperature)
}

/// `from` mixed into `to` by `t`, channels and alpha both.
fn mix(from: Color, to: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0) as f64;
    let (r1, g1, b1, a1) = from.to_f64();
    let (r2, g2, b2, a2) = to.to_f64();
    let channel = |a: f64, b: f64| ((a + (b - a) * t) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color::rgba(
        channel(r1, r2),
        channel(g1, g2),
        channel(b1, b2),
        channel(a1, a2),
    )
}

pub(super) fn alpha(color: Color) -> f32 {
    color.to_f64().3 as f32
}

/// `top` composited over `bottom`, as one colour: a decoration carries one
/// background, so the plate and its tint have to be flattened together.
fn over(bottom: Color, top: Color) -> Color {
    let (br, bg, bb, ba) = bottom.to_f64();
    let (tr, tg, tb, ta) = top.to_f64();
    let out_a = ta + ba * (1.0 - ta);
    if out_a <= 0.0 {
        return Color::TRANSPARENT;
    }
    let channel = |b: f64, t: f64| {
        (((t * ta + b * ba * (1.0 - ta)) / out_a) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color::rgba(
        channel(br, tr),
        channel(bg, tg),
        channel(bb, tb),
        (out_a * 255.0).round() as u8,
    )
}

/// The cooled stated word's ink: ember mixed into body ink (the spec's 35%
/// in dark, 60% in light).
pub(super) fn ember_ink(palette: &Palette) -> Color {
    let t = if palette.is_dark { 0.35 } else { 0.60 };
    mix(palette.ink, palette.ember, t)
}

/// The glyph colour of a stated finding at `heat`: ink, through the cooled
/// ember ink, to HOT — and, once drained, the afterimage's neutral ink.
pub(super) fn styled_glyph(heat: f32, palette: &Palette) -> Color {
    let (live, temperature) = levels(heat);
    let base = mix(palette.afterimage_ink, ember_ink(palette), live);
    mix(
        base,
        palette.hot,
        if live >= 1.0 { temperature } else { 0.0 },
    )
}

/// The plate under a stated finding: the emitter plate while it emits, the
/// afterimage's ghost plate once drained.
pub(super) fn styled_plate(heat: f32, palette: &Palette) -> Color {
    let (live, _) = levels(heat);
    let lit = if palette.is_dark {
        Color::TRANSPARENT
    } else {
        palette.emitter_plate
    };
    mix(palette.afterimage_plate, lit, live)
}

/// The tight under-bloom's colour: the ember and hot blooms mixed by
/// temperature, its alpha scaled by how much the finding emits.
pub(super) fn styled_bloom(heat: f32, palette: &Palette) -> Color {
    let (live, temperature) = levels(heat);
    let base = mix(palette.ember_bloom, palette.hot_bloom, temperature);
    with_alpha(base, alpha(base) * live)
}

/// The 2px tick's colour: ember to HOT by temperature, fading with the
/// emission.
pub(super) fn styled_tick(heat: f32, palette: &Palette) -> Color {
    let (live, temperature) = levels(heat);
    with_alpha(mix(palette.ember, palette.hot, temperature), live)
}

/// The haze beside an inferred finding: sea-glass at the resting alpha, up
/// by three quarters when the finding is HOT, and the afterimage's ghost
/// plate once the emission has drained.
pub(super) fn styled_haze(heat: f32, palette: &Palette) -> Color {
    let (live, temperature) = levels(heat);
    let haze = with_alpha(
        palette.haze,
        alpha(palette.haze) * live * (1.0 + 0.75 * temperature),
    );
    mix(palette.afterimage_plate, haze, live)
}

/// The 2px edge of an inferred finding.
pub(super) fn styled_edge(heat: f32, palette: &Palette) -> Color {
    let (live, temperature) = levels(heat);
    with_alpha(
        palette.haze_edge,
        alpha(palette.haze_edge) * live * (1.0 + 0.67 * temperature),
    )
}

/// A styleless copy of a finding's range: it draws nothing, and its coming
/// and going is what makes the editor's rows rebuild their spans (see
/// `Emission::pulse`).
///
/// Its style is transparent and comes before the finding's own, so the only
/// thing it changes is which decorations a row's spans carry — a decoration
/// with no class, style or token is dropped from a row's content, and then
/// its coming and going would change nothing.
pub(super) fn twin_decoration(anchor: &Anchor) -> EditorDecoration {
    let mut decoration = EditorDecoration::default();
    decoration.range = anchor.range;
    decoration.style = Some(Style::from_decls([StyleDecl::Set(
        StyleKey::BackgroundColor,
        PropertyValue::Color(Some(Color::TRANSPARENT)),
    )]));
    decoration
}

/// A stated finding's decoration: the glyphs themselves emit.
///
/// The under-bloom is one flat tint composited over the emitter plate: a
/// decoration carries declarations, and a gradient is not one of them (the
/// spec's stated fallback — "the bloom becomes an inline text background
/// tint from the decoration").
pub(super) fn stated_decoration(anchor: &Anchor, heat: f32, palette: &Palette) -> EditorDecoration {
    let ground = over(styled_plate(heat, palette), styled_bloom(heat, palette));
    let mut decls = Vec::with_capacity(2);
    decls.push(StyleDecl::Set(
        StyleKey::Color,
        PropertyValue::Color(Some(styled_glyph(heat, palette))),
    ));
    if alpha(ground) > 0.0 {
        decls.push(StyleDecl::Set(
            StyleKey::BackgroundColor,
            PropertyValue::Color(Some(ground)),
        ));
    }
    let mut decoration = EditorDecoration::default();
    decoration.range = anchor.range;
    decoration.style = Some(Style::from_decls(decls));
    decoration.gutter = Some(edge_mark(styled_tick(heat, palette)));
    decoration
}

/// An inferred finding's decoration: the air beside the words emits, with
/// the 2px edge, while the glyphs stay ink.
pub(super) fn inferred_decoration(
    anchor: &Anchor,
    heat: f32,
    palette: &Palette,
) -> EditorDecoration {
    // Drained: no phosphor, a flat ghost plate; live: the phosphor falls off
    // over the line as one tint.
    let ground = if levels(heat).0 <= 0.0 {
        palette.afterimage_plate
    } else {
        styled_haze(heat, palette)
    };
    let mut decoration = EditorDecoration::default();
    decoration.range = anchor.range;
    decoration.line_style = Some(Style::from_decls([StyleDecl::Set(
        StyleKey::BackgroundColor,
        PropertyValue::Color(Some(ground)),
    )]));
    decoration.gutter = Some(edge_mark(styled_edge(heat, palette)));
    decoration
}

/// A bar in the gutter, beside the lines a finding covers: the mark fills the
/// editor's decoration strip (a decoration cannot carry a width of its own).
fn edge_mark(color: Color) -> EditorGutterMark {
    let mut mark = EditorGutterMark::default();
    mark.placement = EditorGutterPlacement::Lines;
    mark.style = Some(Style::from_decls([StyleDecl::Set(
        StyleKey::BackgroundColor,
        PropertyValue::Color(Some(color)),
    )]));
    mark
}
