//! File and content search command palette (`Ctrl+P` / `Ctrl+Shift+F`): what
//! it holds and what its keys do. `app/rail/Palette.tsx` draws it.

use std::{collections::HashSet, path::PathBuf};

use mt_core::settings::Language;
use nsh_core::prelude::*;

use crate::{
    i18n::{self, Key},
    state::AppState,
    ui::artifacts,
};

use super::copy::{S, s};

/// How many rows the palette lists at once.
const MAX_ROWS: usize = 200;

/// The palette's own state: whether it is up, which list it shows, the text
/// being typed, the highlighted row (by its key, which filtering cannot move)
/// and the query last sent to the search.
#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub(crate) open: Signal<bool>,
    mode: Signal<PaletteMode>,
    filter: Signal<String>,
    pub(crate) highlighted: Signal<Option<String>>,
    submitted: Signal<String>,
    /// The last scroll the list was asked for: a count, so a repeat is heard,
    /// and the row to bring into the mounted window (`None`: the top).
    pub(crate) scroll: Signal<(u32, Option<u32>)>,
}

/// Which list the palette shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaletteMode {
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
            scroll: signal((0, None)),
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

    /// What the input holds: the filter while listing files, the query while
    /// searching.
    pub(crate) fn text(&self, state: &AppState) -> String {
        match self.mode.get() {
            PaletteMode::Files => self.filter.get(),
            PaletteMode::Search => state.search_query.get(),
        }
    }

    pub(crate) fn set_text(&self, state: &AppState, text: &str) {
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
        self.request_scroll(None);
    }

    fn request_scroll(&self, row: Option<u32>) {
        let (count, _) = self.scroll.get_untracked();
        self.scroll.set((count.wrapping_add(1), row));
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
        self.request_scroll(Some(next as u32));
    }

    /// The rows it lists now.
    pub(crate) fn rows(&self, state: &AppState, language: Language) -> Vec<Row> {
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
pub(crate) struct Row {
    pub(crate) path: PathBuf,
    pub(crate) label: SharedString,
    pub(crate) detail: SharedString,
    pub(crate) key: String,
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

pub(crate) fn notice(
    state: &AppState,
    palette: &Palette,
    language: Language,
    no_rows: bool,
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
            (no_rows && !typed.trim().is_empty())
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
pub(crate) fn submit(state: &AppState, palette: Palette, language: Language) {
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
    state.close_palette();
    state.open_file(path);
}
