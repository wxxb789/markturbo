//! File and content search command palette (`Ctrl+P` / `Ctrl+Shift+F`).

use std::{collections::HashSet, path::PathBuf};

use mt_core::settings::Language;
use nsh_base::input;
use nsh_core::{Color, prelude::*};

use crate::{
    i18n::{self, Key},
    state::AppState,
    ui::{
        artifacts, motion, prims, room, shell,
        tokens::{
            self, FONT_INPUT, FONT_UI, Layout, SPACE_1, SPACE_2, SPACE_3, TYPE_UI, TYPE_UI_LINE,
        },
    },
};

use super::copy::{S, s};

/// How many rows the palette lists at once.
const MAX_ROWS: usize = 200;

/// The palette's own state: whether it is up, which list it shows, the text
/// being typed, the highlighted row (by its key, which filtering cannot move)
/// and the query last sent to the search.
#[derive(Clone, Copy)]
pub(in crate::ui) struct Palette {
    pub(super) open: Signal<bool>,
    mode: Signal<PaletteMode>,
    filter: Signal<String>,
    highlighted: Signal<Option<String>>,
    submitted: Signal<String>,
    /// The rows list, so the keyboard's highlight scrolls its row into the
    /// mounted window.
    list: Signal<Option<ElementRef>>,
}

/// Which list the palette shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum PaletteMode {
    Files,
    Search,
}

impl Palette {
    /// The palette's signals, made by the room so the shortcuts that open it
    /// outlive the rail (the Settings page replaces the rail).
    pub(in crate::ui) fn new(state: &AppState) -> Self {
        Self {
            open: state.palette_open,
            mode: signal(PaletteMode::Files),
            filter: signal(String::new()),
            highlighted: signal(None),
            submitted: signal(String::new()),
            list: signal(None),
        }
    }

    /// Opens it on `mode`, with `text` in the input.
    pub(in crate::ui) fn show(&self, mode: PaletteMode, text: String) {
        self.mode.set(mode);
        self.filter.set(text);
        self.highlighted.set(None);
        self.submitted.set(String::new());
        self.open.set(true);
        self.scroll_to_top();
    }

    pub(super) fn close(&self, state: &AppState) {
        state.close_palette();
    }

    /// What the input holds: the filter while listing files, the query while
    /// searching.
    fn text(&self, state: &AppState) -> String {
        match self.mode.get() {
            PaletteMode::Files => self.filter.get(),
            PaletteMode::Search => state.search_query.get(),
        }
    }

    fn set_text(&self, state: &AppState, text: &str) {
        self.highlighted.set(None);
        match self.mode.get() {
            PaletteMode::Files => self.filter.set(text.to_owned()),
            PaletteMode::Search => state.search_query.set(text.to_owned()),
        }
        // A new query is a new list: it starts at its own first row, not at
        // the offset the old results were scrolled to.
        self.scroll_to_top();
    }

    /// Puts the mounted rows back at the top of the line.
    fn scroll_to_top(&self) {
        if let Some(list) = self.list.get() {
            list.scroll_to_offset(Points::ZERO, false);
        }
    }

    /// The row the keyboard is on: the highlighted one while the list still
    /// holds it, else the first.
    fn current_row(&self, state: &AppState, language: Language) -> Option<Row> {
        let rows = self.rows(state, language);
        let highlighted = self.highlighted.get();
        rows.iter()
            .find(|row| Some(row.key.as_str()) == highlighted.as_deref())
            .or_else(|| rows.first())
            .cloned()
    }

    /// Moves the highlight by `step` rows through the list it shows now.
    pub(super) fn step(&self, state: &AppState, language: Language, step: isize) {
        let rows = self.rows(state, language);
        if rows.is_empty() {
            return;
        }
        let at = self
            .highlighted
            .get()
            .and_then(|key| rows.iter().position(|row| row.key == key))
            .map_or(0, |at| at as isize);
        let last = rows.len() as isize - 1;
        let next = (at + step).clamp(0, last) as usize;
        self.highlighted.set(Some(rows[next].key.clone()));
        // Only the rows near the viewport are mounted: the highlighted one
        // must be one of them, or stepping shows nothing.
        if let Some(list) = self.list.get() {
            list.scroll_to_index(next as u32, Percentage(0.5), Points::ZERO, false);
        }
    }

    /// The rows it lists now.
    fn rows(&self, state: &AppState, language: Language) -> Vec<Row> {
        match self.mode.get() {
            PaletteMode::Files => {
                let text = self.filter.get();
                file_rows(state, &text, language)
            }
            PaletteMode::Search => search_rows(state),
        }
    }
}

/// One row of the palette: what it opens, what it shows, and its key.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    path: PathBuf,
    label: SharedString,
    detail: SharedString,
    key: String,
}

fn file_rows(state: &AppState, text: &str, language: Language) -> Vec<Row> {
    let needle = text.trim().to_lowercase();
    let mut seen_artifacts = HashSet::new();
    let mut known_paths = HashSet::new();
    let mut rows = Vec::new();
    state.artifacts.with(|entries| {
        for artifact in entries {
            if rows.len() >= MAX_ROWS {
                break;
            }
            let origin = artifacts::origin_label(artifact.origin, language);
            let detail = artifacts::artifact_caption(artifact, origin);
            let path = artifact.path.to_string_lossy();
            if !matches_needle(
                &needle,
                &[artifact.label.as_str(), path.as_ref(), detail.as_str()],
            ) {
                continue;
            }
            if !seen_artifacts.insert(artifact.canonical_path.clone()) {
                continue;
            }
            known_paths.insert(artifact.path.clone());
            known_paths.insert(artifact.canonical_path.clone());
            known_paths.extend(artifact.aliases.iter().cloned());
            rows.push(Row {
                label: SharedString::from(artifact.label.clone()),
                detail: SharedString::from(detail),
                key: format!("artifact:{}", artifact.path.display()),
                path: artifact.path.clone(),
            });
        }
    });
    if rows.len() < MAX_ROWS {
        state.root.with(|root| {
            state.entries.with(|entries| {
                for entry in entries.iter().filter(|entry| !entry.is_dir) {
                    if rows.len() >= MAX_ROWS {
                        break;
                    }
                    let detail = root
                        .as_ref()
                        .and_then(|root| entry.path.strip_prefix(root).ok())
                        .and_then(|relative| relative.parent())
                        .map(|folder| folder.display().to_string())
                        .unwrap_or_default();
                    let path = entry.path.to_string_lossy();
                    if !matches_needle(
                        &needle,
                        &[entry.name.as_str(), path.as_ref(), detail.as_str()],
                    ) {
                        continue;
                    }
                    if known_paths.contains(&entry.path) {
                        continue;
                    }
                    known_paths.insert(entry.path.clone());
                    rows.push(Row {
                        label: SharedString::from(entry.name.clone()),
                        detail: SharedString::from(detail),
                        key: entry.path.display().to_string(),
                        path: entry.path.clone(),
                    });
                }
            })
        });
    }
    rows
}

fn matches_needle(needle: &str, values: &[&str]) -> bool {
    needle.is_empty()
        || values
            .iter()
            .any(|value| value.to_lowercase().contains(needle))
}

fn search_rows(state: &AppState) -> Vec<Row> {
    state.search_results.with(|hits| {
        hits.iter()
            .map(|hit| Row {
                key: hit.label.clone(),
                label: SharedString::from(hit.label.clone()),
                detail: SharedString::from(""),
                path: hit.path.clone(),
            })
            .collect()
    })
}

/// The line the palette draws: an input at the top of the field, the rows it
/// lists under it, and what the search is doing.
pub(super) fn palette_line(
    state: AppState,
    language: Language,
    palette: Palette,
) -> impl IntoElement {
    let scrim_state = state.clone();
    let rows_state = state.clone();
    let rows = computed(move || palette.rows(&rows_state, language));
    let notice_state = state.clone();
    let notice_text = computed(move || notice(&notice_state, &palette, language, rows));
    // The line belongs to the field: its left edge follows the field's own
    // (the overlay's, below 1040), and it is no wider than the field's
    // reading measure. In full-screen reading it centres on the reading
    // measure instead of the hidden sidebar.
    let fullscreen_state = state.clone();
    let fullscreen = move || {
        fullscreen_state.fullscreen_reading.get() && fullscreen_state.active.get().is_some()
    };
    let left = move || {
        let client = shell::client_width_now();
        if fullscreen() {
            let width = (client - 2.0 * tokens::SPACE_3).clamp(0.0, tokens::READING_MEASURE_W);
            ((client - width) / 2.0).max(tokens::SPACE_3)
        } else {
            Layout::of(client).field_left_at(client, shell::sidebar_width_now())
        }
    };
    let width = move || {
        let client = shell::client_width_now();
        if fullscreen() {
            (client - 2.0 * tokens::SPACE_3).clamp(0.0, tokens::READING_MEASURE_W)
        } else {
            (client - left() - tokens::FIELD_RIGHT_INSET).clamp(0.0, tokens::FIELD_READING_MAX_W)
        }
    };
    view()
        .test_id("palette")
        .child(
            view()
                .test_id("palette-scrim")
                // A backdrop closes a popover for the pointer; it is not a
                // stop of the keyboard focus.
                .focusable(false)
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .left(move || px(shell::sidebar_width_now()))
                .w(move || px(shell::stage_width()))
                .on_press(move || palette.close(&scrim_state)),
        )
        .child(
            view()
                .test_id("palette-line")
                .absolute()
                .top(px(SPACE_3))
                .left(move || px(left()))
                .w(move || px(width()))
                .flex_col()
                .bg(move || tokens::palette().room)
                .child(palette_input(state.clone(), language, palette))
                .child(palette_rows(state.clone(), palette, rows))
                .child(when(
                    move || notice_text.with(Option::is_some),
                    move || {
                        view()
                            .test_id("palette-notice")
                            .px(px(SPACE_2))
                            .pb(px(SPACE_2))
                            .child(prims::faint(move || notice_text.get().unwrap_or_default()))
                            .into_element()
                    },
                ))
                .child(when(
                    {
                        let truncated_state = state.clone();
                        move || truncated_state.search_truncated.get()
                    },
                    move || {
                        view()
                            .test_id("palette-truncated")
                            .px(px(SPACE_2))
                            .pb(px(SPACE_2))
                            .child(prims::faint(i18n::t(language, Key::ShowingFirstResults)))
                            .into_element()
                    },
                )),
        )
}

fn palette_input(state: AppState, language: Language, palette: Palette) -> impl IntoElement {
    let value_state = state.clone();
    let change_state = state.clone();
    let submit_state = state.clone();
    let key_state = state.clone();
    // The input is the palette's focus: closing an overlay above hands focus back to it.
    let reference = element_ref();
    state.attach_palette_view(reference);
    view()
        .flex_col()
        .child(
            input()
                .test_id("palette-input")
                .element_ref(&reference)
                .label(SharedString::from(s(S::FindFile, language)))
                .value(move || palette.text(&value_state))
                .auto_correct(false)
                .placeholder(move || s(S::FindFile, language).to_owned())
                .font_family(FONT_INPUT)
                .text_size(px(TYPE_UI))
                .bg(Color::TRANSPARENT)
                .w_full()
                .auto_focus(true)
                .on_change(move |text: &str| palette.set_text(&change_state, text))
                .on_submit(move |_: &str| submit(&submit_state, palette, language))
                .on_key_press(move |key: &str| {
                    if key == "Escape" {
                        room::escape(&key_state);
                    }
                }),
        )
        .child(prims::hairline())
}

fn palette_rows(state: AppState, palette: Palette, rows: Memo<Vec<Row>>) -> impl IntoElement {
    let reference = element_ref();
    palette.list.set(Some(reference));
    scroll().max_h(px(360.0)).child(
        view()
            .test_id("palette-rows")
            .flex_col()
            .py(px(SPACE_1))
            // The scroll view above is the list's viewport: a large result set
            // keeps only the rows near it mounted, and the keyboard's
            // highlight scrolls its row into it (`Palette::step`).
            .child(
                list(
                    move || rows.with(Vec::len),
                    move |at: Position| palette_row(state.clone(), palette, rows, at),
                )
                .element_ref(&reference)
                .key_at(move |index| rows.with(|rows| rows.get(index).map(|row| row.key.clone())))
                .estimated_item_size(px(TYPE_UI_LINE + 2.0 * SPACE_1))
                .viewport(ListViewport::Parent),
            ),
    )
}

/// One palette row, reused by whichever result the list binds to it.
fn palette_row(
    state: AppState,
    palette: Palette,
    rows: Memo<Vec<Row>>,
    at: Position,
) -> impl IntoElement {
    let row = computed(move || rows.with(|rows| rows.get(at.index()).cloned()));
    let key = computed(move || row.get().map(|row| row.key).unwrap_or_default());
    let highlight = palette.highlighted;
    let highlighted = move || {
        let key = key.get();
        highlight.with(|highlight| highlight.as_deref() == Some(key.as_str()))
    };
    let duration = prims::hover_duration(highlighted);
    prims::press_feedback_with_duration(view(), duration)
        .test_id("palette-row")
        .w_full()
        .flex_row()
        .items_center()
        .gap(px(SPACE_3))
        .px(px(SPACE_2))
        .py(px(SPACE_1))
        .cursor_pointer()
        .group()
        .on_press(move |_event: &PressEvent| {
            let Some(row) = row.get() else {
                return;
            };
            palette.close(&state);
            state.open_file(row.path);
        })
        .child(motion::ease_out(
            text(move || row.get().map(|row| row.label).unwrap_or_default())
                .font_family(FONT_UI)
                .text_size(px(TYPE_UI))
                .line_height(px(TYPE_UI_LINE))
                .text_color(move || {
                    if highlighted() {
                        tokens::palette().ink
                    } else {
                        tokens::palette().ink_rest
                    }
                })
                .transition_colors()
                .duration(move || duration.get())
                .group_hover(|s| s.text_color(|| tokens::palette().ink))
                .group_focus_visible(|s| s.text_color(|| tokens::palette().ink))
                .truncate(),
        ))
        .child(motion::ease_out(
            text(move || row.get().map(|row| row.detail).unwrap_or_default())
                .font_family(FONT_UI)
                .text_size(px(TYPE_UI))
                .line_height(px(TYPE_UI_LINE))
                .text_color(move || tokens::palette().ink_caption)
                .transition_colors()
                .duration(move || duration.get())
                .group_hover(|s| s.text_color(|| tokens::palette().ink_rest))
                .truncate(),
        ))
}

fn notice(
    state: &AppState,
    palette: &Palette,
    language: Language,
    rows: Memo<Vec<Row>>,
) -> Option<SharedString> {
    if state.root.with(Option::is_none)
        && state.tabs.with(Vec::is_empty)
        && state.artifacts.with(Vec::is_empty)
    {
        return Some(SharedString::from(s(S::NoFolder, language)));
    }
    match palette.mode.get() {
        PaletteMode::Files => {
            let typed = palette.filter.get();
            let empty = rows.with(Vec::is_empty);
            (empty && !typed.trim().is_empty())
                .then(|| SharedString::from(i18n::t(language, Key::NoMatches)))
        }
        PaletteMode::Search => {
            if state.search_busy() {
                Some(SharedString::from(i18n::t(language, Key::Searching)))
            } else if state.search_ran.get() && state.search_results.with(Vec::is_empty) {
                Some(SharedString::from(i18n::t(language, Key::NoMatches)))
            } else {
                None
            }
        }
    }
}

/// Enter in the palette: open the row the keyboard is on; in the search, the
/// first Enter sends the query and the next opens what it found.
fn submit(state: &AppState, palette: Palette, language: Language) {
    let text = palette.text(state);
    if palette.mode.get() == PaletteMode::Search && palette.submitted.get() != text {
        palette.submitted.set(text.clone());
        state.run_search(&text);
        return;
    }
    let Some(row) = palette.current_row(state, language) else {
        return;
    };
    let path = row.path.clone();
    palette.close(state);
    state.open_file(path);
}
