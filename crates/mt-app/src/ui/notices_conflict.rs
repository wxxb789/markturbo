//! The external-change banner, its comparison and its editor decorations.

use std::{cell::Cell, rc::Rc};

use mt_core::{
    settings::Language,
    text_diff::{Marked, differences, differing_lines, marked_lines, split_lines, word_marks},
};
use nsh_base::editor::{EditorDecoration, EditorPosition, EditorRange};
use nsh_core::{
    DecorationStyle, PropertyValue, StyleKey, TextDecoration,
    element::{KeyOptions, Style, on_key_with},
    keymap::When,
    prelude::*,
};

use super::banner_rule;
use crate::{
    host::slot_with,
    state::{AppState, Tab},
    ui::{
        room, settings, shell,
        tokens::{self, HAIRLINE, SPACE_2, SPACE_3, SPACE_4},
    },
};

/// Whether the active tab's file is gone from disk: no disk version is left to
/// compare with or take.
pub(crate) fn disk_missing(state: &AppState) -> bool {
    state.active_tab().is_some_and(|tab| tab.disk_missing.get())
}

/// How many lines of a disk difference the comparison shows before it
/// summarises the rest.
const COMPARE_MAX_LINES: usize = 12;

/// The comparison's diff region: always [`COMPARE_MAX_LINES`] rows tall, so
/// stepping `J`/`K` between a two-line and a twelve-line difference never
/// moves the document below it.
const COMPARE_LINES_H: f32 = COMPARE_MAX_LINES as f32 * tokens::TYPE_SOURCE_LINE;

/// The comparison in hand, and the last one drawn. They live outside any
/// view's owner (one set per window): the panel outlives the render that
/// builds it, so a signal made in the view would be replaced by the next
/// render and leave the mounted panel listening to a dead handle.
#[derive(Clone, Default, PartialEq)]
struct Compared(Option<Rc<Comparison>>);

#[derive(Clone, Default, PartialEq)]
struct DrawnComparison(Option<Rc<Comparison>>);

fn compared() -> Signal<Compared> {
    global::<Compared>()
}

fn drawn() -> Signal<DrawnComparison> {
    global::<DrawnComparison>()
}

/// What the comparison panel draws now: the comparison in hand while it is
/// open, and the last one drawn only while a closing panel fades out.
fn shown() -> Option<Rc<Comparison>> {
    compared().get().0.or_else(|| drawn().get().0)
}

/// Writes only a changed value: a comparison equal to the one in hand must
/// not re-run the panel or its bindings (a keystroke repaints nothing here).
fn write<T: Clone + PartialEq + 'static>(signal: Signal<T>, value: T) {
    if signal.get_untracked() != value {
        signal.set(value);
    }
}

/// Whether the active document differs from what is on disk.
pub(crate) fn has_conflict(state: &AppState) -> bool {
    state
        .active_tab()
        .is_some_and(|tab| tab.conflict.get() || tab.disk_missing.get())
}

/// The external-change banner: your file is not what it was on disk. A file
/// that is still there offers the comparison and the three ways out: keep your
/// text, take the disk's, or write your text to a new file (`save_as_active`,
/// the way the status copy promises). A file that moved or was deleted has no
/// disk version to compare with or take, so it offers Keep mine, Save As and
/// Close.
pub(crate) fn conflict_banner(
    state: AppState,
    _language: Language,
    on_reflow: impl Fn(f32) + Clone + 'static,
) -> impl IntoElement {
    let panel_state = state.clone();
    // The comparison lives outside this view's owner: the panel outlives the
    // renders that build it (it stays mounted through its exit), and a signal
    // made here would be replaced by the next render, leaving the mounted
    // panel listening to a dead one.
    cleanup(|| {
        compared().set(Compared(None));
        drawn().set(DrawnComparison(None));
    });
    effect({
        let state = state.clone();
        let previous = Cell::new(None);
        move || {
            let active = state.active.get();
            let changed_tab = previous.replace(active) != active;
            if let Some(tab) = state
                .active_tab()
                .filter(|tab| tab.conflict.get() || tab.disk_missing.get())
            {
                let content = (state.conflict_compare.get() == Some(tab.id))
                    .then(|| comparison_content(&state, &tab))
                    .flatten()
                    .map(Rc::new);
                // A tab switch replaces the comparison outright: another
                // tab's disk region must never fade out inside this banner.
                if changed_tab || content.is_some() {
                    write(drawn(), DrawnComparison(content.clone()));
                }
                write(compared(), Compared(content));
            } else if changed_tab {
                write(compared(), Compared(None));
                write(drawn(), DrawnComparison(None));
            }
            // On resolution the document is already replaced. Leave the last
            // comparison intact until its parent banner finishes fading.
        }
    });
    effect({
        let keys_state = state.clone();
        move || {
            // Settings covers the comparison: its keys must not be bound at
            // all, or a no-op binding would swallow the page's Escape and
            // J/K.
            if !settings::is_open(&keys_state) && compare_open(&keys_state).is_some() {
                bind_compare_keys(&keys_state);
            }
        }
    });
    view()
        .test_id("conflict-banner")
        .w_full()
        .flex_col()
        .pt(px(SPACE_4))
        .child(slot_with("conflict", |place| place.w_full().flex_col()))
        // The comparison rides the banner's own slot: its open and close
        // animate the height, and its content fades with the slot.
        .child(shell::banner_slot(
            "conflict-compare-slot",
            "compare-fade",
            move || compared().get().0.is_some(),
            move || {
                // A new disk region rebuilds the panel; the retained one
                // stays through the exit fade.
                let panel_state = panel_state.clone();
                dynamic(move || {
                    if shown().is_some() {
                        compare_panel(panel_state.clone()).into_element()
                    } else {
                        view().into_element()
                    }
                })
            },
            on_reflow,
        ))
        .child(banner_rule())
}

/// Whether `state`'s active tab has its comparison open: the comparison was
/// asked for *and* its disk text is there to show. The text is read when the
/// comparison opens and dropped when a new conflict is noticed, so an old
/// read can never reopen, or be shown as, this conflict's disk version.
pub(crate) fn compare_open(state: &AppState) -> Option<Tab> {
    let tab = state.active_tab()?;
    let asked = tab.conflict.get() && state.conflict_compare.get() == Some(tab.id);
    (asked && disk_text(state, &tab).is_some()).then_some(tab)
}

/// A disk read that fails reports why and leaves the panel closed: Compare
/// is never a silent no-op (decision 10).
pub(crate) fn toggle_compare(state: &AppState) {
    let Some(tab) = state.active_tab() else {
        return;
    };
    // What is *shown* decides, not the marker: after a conflict is noticed
    // again the marker may still name this tab (from the conflict before), and
    // pressing Compare must open the comparison, not close nothing.
    if compare_open(state).is_some() {
        state.close_compare();
        return;
    }
    if let Err(error) = state.refresh_conflict_disk(&tab) {
        state.notify_failure(crate::i18n::Key::ReloadFailed, &error);
        return;
    }
    // The comparison is the surface now on top: the editor gives the
    // keyboard up until it closes, so Escape reaches the comparison.
    state.blur_source_editor();
    state.conflict_difference.set(0);
    state.conflict_compare.set(Some(tab.id));
    focus_line(state, &tab);
}

/// Level the column on the comparison's current difference, the way a review
/// racks a finding.
fn focus_line(state: &AppState, tab: &Tab) {
    if let Some(line) = conflict_focus_line(state, tab) {
        state.focus_document_line_instant(tab.id, line);
    }
}

/// `tab`'s file-on-disk text, as read for the comparison.
fn disk_text(state: &AppState, tab: &Tab) -> Option<String> {
    state
        .conflict_disks
        .get()
        .into_iter()
        .find(|(id, ..)| *id == tab.id)
        .map(|(_, text, _)| text)
}

/// Walk to the next (`delta` +1) or previous (−1) difference, wrapping.
pub(crate) fn step_difference(state: &AppState, delta: isize) {
    let Some(tab) = compare_open(state) else {
        return;
    };
    let Some(disk) = disk_text(state, &tab) else {
        return;
    };
    let total = differences(&tab.text.get(), &disk).len();
    if total == 0 {
        return;
    }
    let current = state.conflict_difference.get().min(total - 1) as isize;
    let next = (current + delta).rem_euclid(total as isize) as usize;
    state.conflict_difference.set(next);
    focus_line(state, &tab);
}

// Keyboard bindings follow the logical comparison, not its fading view.
fn compare_panel(state: AppState) -> impl IntoElement {
    // The panel is a layer: a close of one above hands the keyboard to it.
    let reference = element_ref();
    state.attach_compare_view(reference);
    view()
        .test_id("conflict-compare")
        .focusable(true)
        .element_ref(&reference)
        .w_full()
        .flex_col()
        .gap(px(SPACE_2))
        .pt(px(SPACE_4))
        .child(slot_with("compare-header", |place| {
            place.w_full().flex_col()
        }))
        .child(
            scroll()
                .test_id("conflict-compare-lines")
                .w_full()
                .h(px(COMPARE_LINES_H))
                .flex_col()
                .pl(px(SPACE_3))
                .border_l(px(HAIRLINE))
                .border_l_color(move || tokens::palette().hairline)
                .child(each(
                    move || shown().map_or_else(Vec::new, |content| content.lines.clone()),
                    |line: &CompareLine| (line.difference, line.line),
                    move |line: ReadSignal<CompareLine>, _| {
                        compare_line(&line.get().spans).into_element()
                    },
                )),
        )
        // The summary keeps its row whether or not this difference has more
        // lines, so stepping never adds or removes a line of the panel.
        .child(
            view()
                .test_id("conflict-compare-more")
                .h(px(tokens::TYPE_UI_LINE))
                .child(slot_with("compare-more", |place| place.w_full().flex_col())),
        )
}

/// The difference shown, of how many, and the lines cut from it, as the panel
/// draws them now.
pub(crate) fn compared_summary() -> (Option<(usize, usize)>, usize) {
    shown().map_or((None, 0), |content| (content.current, content.hidden))
}

/// One line of the disk region: source type, ink glyphs, and a dashed
/// warm-grey underline under the words the buffer does not have.
fn compare_line(spans: &[Marked]) -> impl IntoElement {
    let content: SharedString = if spans.is_empty() {
        // A blank source line keeps its row.
        " ".into()
    } else {
        SharedString::default()
    };
    let mut line = text(content)
        // The app's mono: a text view draws through the engine, which sees
        // the registered faces under their legacy family names.
        .font_family(tokens::FONT_SOURCE)
        .text_size(px(tokens::TYPE_SOURCE))
        .line_height(px(tokens::TYPE_SOURCE_LINE))
        .text_color(move || tokens::palette().ink);
    for (chunk, differs) in spans {
        let span = text(chunk.clone());
        line = line.child(if *differs {
            span.underline()
                .text_decoration_dashed()
                .text_decoration_color(move || tokens::palette().conflict)
                .into_element()
        } else {
            span.into_element()
        });
    }
    line
}

/// One line of the disk region, with its words.
#[derive(Clone, PartialEq)]
struct CompareLine {
    /// Which difference it belongs to (the panel's key).
    difference: usize,
    /// Its ordinal within that difference.
    line: usize,
    /// Its words.
    spans: Vec<Marked>,
}

#[derive(Default, PartialEq)]
struct Comparison {
    current: Option<(usize, usize)>,
    lines: Vec<CompareLine>,
    hidden: usize,
}

/// Which difference of how many the comparison shows, clamped to what
/// exists.
fn compare_summary(state: &AppState) -> Option<(usize, usize)> {
    let tab = compare_open(state)?;
    let disk = disk_text(state, &tab)?;
    let total = differences(&tab.text.get(), &disk).len();
    if total == 0 {
        return None;
    }
    Some((state.conflict_difference.get().min(total - 1), total))
}

fn comparison_content(state: &AppState, tab: &Tab) -> Option<Comparison> {
    let disk = disk_text(state, tab)?;
    let mine = tab.text.get().to_string();
    let diffs = differences(&mine, &disk);
    if diffs.is_empty() {
        return Some(Comparison::default());
    }
    let index = state.conflict_difference.get().min(diffs.len() - 1);
    let difference = &diffs[index];
    let mine_lines = split_lines(&mine);
    let disk_lines = split_lines(&disk);
    let mine_region = mine_lines[difference.mine.clone()].join("\n");
    let disk_region = disk_lines[difference.disk.clone()].join("\n");
    let all = marked_lines(&word_marks(&mine_region, &disk_region));
    let hidden = all.len().saturating_sub(COMPARE_MAX_LINES);
    let lines = all
        .into_iter()
        .enumerate()
        .take(COMPARE_MAX_LINES)
        .map(|(line, spans)| CompareLine {
            difference: index,
            line,
            spans,
        })
        .collect();
    Some(Comparison {
        current: Some((index, diffs.len())),
        lines,
        hidden,
    })
}

/// The column's conflict marks: one dashed warm-grey underline per buffer line
/// that differs from the file on disk.
///
/// `ui::document` (or `ui::glow`) must merge these with the review's
/// decorations — this module does not own the editor — and it must not apply
/// them to a document whose `conflict` is false. The compared file's text is
/// read when the comparison opens ([`crate::state::AppState::refresh_conflict_disk`]);
/// until then there is nothing to mark.
pub(crate) fn conflict_decorations(state: &AppState, tab: &Tab) -> Vec<EditorDecoration> {
    if !tab.conflict.get() {
        return Vec::new();
    }
    let mine = tab.text.get().to_string();
    let Some(disk) = disk_text(state, tab) else {
        return Vec::new();
    };
    differing_lines(&mine, &disk)
        .into_iter()
        .map(|line| {
            // `EditorDecoration` is `#[non_exhaustive]`, so it is a default and
            // its fields, not a struct literal.
            #[allow(
                clippy::field_reassign_with_default,
                reason = "nsh-base's EditorDecoration cannot be built from a literal"
            )]
            let mut decoration = EditorDecoration::default();
            // An empty range covers its line's row, which is what the mark
            // styles: the row's text is underlined, dashed, at 8% ink's
            // neighbour (the conflict colour).
            decoration.range =
                EditorRange::new(EditorPosition::new(line, 0), EditorPosition::new(line, 0));
            decoration.line_style = Some(conflict_line_style());
            decoration
        })
        .collect()
}

/// The buffer line the comparison is on, for the document lane to bring into
/// view (`reveal_position`, centred) while `tab`'s comparison is open. The
/// first differing line of the current difference; `None` when the
/// comparison is closed or nothing differs.
fn conflict_focus_line(state: &AppState, tab: &Tab) -> Option<u32> {
    if !tab.conflict.get() {
        return None;
    }
    let (index, _) = compare_summary(state)?;
    let disk = disk_text(state, tab)?;
    let diffs = differences(&tab.text.get(), &disk);
    let difference = diffs.get(index)?;
    u32::try_from(difference.mine.start).ok()
}

/// The style of a conflict line's row: a 1px dashed warm-grey underline.
fn conflict_line_style() -> Style {
    let line = TextDecoration {
        underline: true,
        line_through: false,
    };
    Style::default()
        .with(
            StyleKey::TextDecorationLine,
            PropertyValue::TextDecoration(Some(line)),
        )
        .with(
            StyleKey::TextDecorationColor,
            PropertyValue::Color(Some(tokens::palette().conflict)),
        )
        .with(
            StyleKey::TextDecorationStyle,
            PropertyValue::DecorationStyle(Some(DecorationStyle::Dashed)),
        )
}

fn bind_compare_keys(state: &AppState) {
    for (key, delta) in [("j", 1isize), ("k", -1isize)] {
        let state = state.clone();
        on_key_with(
            key,
            KeyOptions {
                when: When::NotEditing,
                repeat: true,
                ..KeyOptions::default()
            },
            move |_| step_difference(&state, delta),
        );
    }
    let escape = state.clone();
    on_key_with(
        "escape",
        KeyOptions {
            when: When::Always,
            ..KeyOptions::default()
        },
        move |_| {
            room::escape(&escape);
        },
    );
}
