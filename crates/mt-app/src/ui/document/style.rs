//! Source editor styling: monochrome Markdown punctuation decorations and
//! fixed-width gutter/line-number declarations.

use nsh_base::{
    editor::{EditorDecoration, EditorPosition, EditorRange, EditorStyles},
    text_view::PartStyle,
};
use nsh_core::{
    Color, PropertyValue, StyleKey, StyleValue,
    element::{Style, StyleRefinement},
    prelude::*,
};

use crate::ui::tokens;

/// The line numbers' size: 11px, the active line's as every other's.
const LINE_NUMBER_SIZE: f32 = 11.0;

/// The room between a line number's right edge and your text's first glyph
/// (the editor's content adds 4px of its own).
const GUTTER_TO_TEXT: f32 = 6.0;

pub(super) fn editor_styles(room_inset: f32, reading: bool) -> EditorStyles {
    let mut styles = EditorStyles::default();
    styles.content = Some(PartStyle::from(Style::from(
        StyleRefinement::default()
            .pt(px(room_inset))
            .text_color(tokens::palette().ink),
    )));
    styles.gutter = Some(PartStyle::from(gutter_style(reading)));
    styles.line_number = Some(PartStyle::from(line_number_style(reading)));
    styles
}

/// Markdown punctuation at 34% ink: a heading's `#`s and the space after them,
/// and every backtick of inline code. A heading's line itself steps to 92% ink.
pub(super) fn punctuation_decorations(
    source: &str,
    palette: &tokens::Palette,
) -> Vec<EditorDecoration> {
    let punctuation = palette.ink_at(0.34);
    let heading = palette.ink_at(0.92);
    let mut out = Vec::new();
    for (index, line) in source.split('\n').enumerate() {
        let line_index = index as u32;
        let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
        let heading_prefix = hashes > 0
            && line
                .as_bytes()
                .get(hashes)
                .is_some_and(|byte| *byte == b' ');
        let mut column = 0u32;
        if heading_prefix {
            out.push(marker(line_index, 0, hashes as u32 + 1, punctuation));
        }
        for character in line.chars() {
            if character == '`' {
                out.push(marker(line_index, column, column + 1, punctuation));
            }
            column += character.len_utf16() as u32;
        }
        if heading_prefix && column > 0 {
            out.push(line_tint(line_index, column, heading));
        }
    }
    out
}

fn marker(line: u32, start: u32, end: u32, color: Color) -> EditorDecoration {
    let mut decoration = EditorDecoration::default();
    decoration.range = EditorRange::new(
        EditorPosition::new(line, start),
        EditorPosition::new(line, end),
    );
    decoration.style = Some(text_ink(color));
    decoration
}

fn line_tint(line: u32, end: u32, color: Color) -> EditorDecoration {
    let mut decoration = EditorDecoration::default();
    decoration.range =
        EditorRange::new(EditorPosition::new(line, 0), EditorPosition::new(line, end));
    decoration.line_style = Some(text_ink(color));
    decoration
}

// Built from a declaration: the editor replays decoration styles through
// `Style::decls`, which typed refinements do not populate.
fn text_ink(color: Color) -> Style {
    Style::default().with(StyleKey::Color, PropertyValue::Color(Some(color)))
}

// Built from declarations: the editor replays part styles through
// `Style::decls` when a row belongs to more than one part (active line number).
fn declared(values: &[(StyleKey, StyleValue<'_>)]) -> Style {
    values.iter().fold(Style::default(), |style, (key, value)| {
        let value = key
            .parse_value(*value)
            .unwrap_or_else(|_| panic!("`{}` does not take {value:?}", key.name()));
        style.with(*key, value)
    })
}

/// Fixed-width gutter filling `COLUMN_GAP` so toggling a reading pass never
/// shifts text horizontally. Invisible and click-through while not reading.
fn gutter_style(reading: bool) -> Style {
    declared(&[
        (StyleKey::Width, StyleValue::Number(tokens::COLUMN_GAP)),
        (StyleKey::PaddingLeft, StyleValue::Number(0.0)),
        (StyleKey::PaddingRight, StyleValue::Number(GUTTER_TO_TEXT)),
        (StyleKey::AlignItems, StyleValue::Str("flex-end")),
        (
            StyleKey::PointerEvents,
            StyleValue::Str(if reading { "auto" } else { "none" }),
        ),
    ])
}

fn line_number_style(reading: bool) -> Style {
    declared(&[
        (StyleKey::FontSize, StyleValue::Number(LINE_NUMBER_SIZE)),
        (
            StyleKey::Opacity,
            StyleValue::Number(if reading { 1.0 } else { 0.0 }),
        ),
    ])
    .with(
        StyleKey::Color,
        PropertyValue::Color(Some(tokens::palette().ink_faint)),
    )
}
