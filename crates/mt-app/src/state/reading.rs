//! Distraction-free full-screen reading state: prior pane capture, restore,
//! and the desktop window-mode transition.
//!
//! Layout chrome hiding is driven entirely by [`AppState::fullscreen_reading`];
//! the optional `WindowRef` transition runs when a live desktop window is
//! present and stays absent in headless tests.

use nsh_core::{desktop::WindowMode, element::desktop::WindowRef};

use super::*;

/// The window mode to request on entry and to restore on exit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowModeTransition {
    /// The mode the window was in before full-screen reading took over.
    pub(crate) prior: WindowMode,
    /// The mode requested on entry.
    pub(crate) enter: WindowMode,
    /// The mode restored on exit, or `None` when the window was already
    /// full screen before entry.
    pub(crate) restore: Option<WindowMode>,
}

impl WindowModeTransition {
    pub(crate) fn begin(current: Option<WindowMode>) -> Self {
        let prior = current.unwrap_or(WindowMode::Normal);
        Self {
            prior,
            enter: WindowMode::FullScreen,
            restore: (prior != WindowMode::FullScreen).then_some(prior),
        }
    }
}

pub(crate) struct FullscreenWindow {
    pub(crate) window: WindowRef,
    pub(crate) transition: WindowModeTransition,
}

impl AppState {
    pub fn fullscreen_reading_active(&self) -> bool {
        self.fullscreen_reading.get()
    }

    pub(crate) fn fullscreen_reading_untracked(&self) -> bool {
        self.fullscreen_reading.get_untracked()
    }

    pub fn toggle_fullscreen_reading(&self) {
        if self.fullscreen_reading_untracked() {
            self.exit_fullscreen_reading();
        } else {
            self.enter_fullscreen_reading();
        }
    }

    pub fn enter_fullscreen_reading(&self) {
        if self.fullscreen_reading_untracked() {
            return;
        }
        let Some(id) = self.active_id_untracked() else {
            return;
        };
        self.fullscreen_prior_panes.borrow_mut().clear();
        self.prepare_fullscreen_tab(id);
        if let Some(window) = self.main_window.borrow().clone() {
            let current = window.state().map(|state| state.mode);
            let transition = WindowModeTransition::begin(current);
            window.set_mode(transition.enter);
            self.fullscreen_window
                .borrow_mut()
                .replace(FullscreenWindow { window, transition });
        }
        self.fullscreen_reading.set(true);
        self.focus_editor();
    }

    /// Capture `id`'s current pane and show the rendered Preview instead,
    /// without changing the user's remembered pane preference.
    pub(crate) fn prepare_fullscreen_tab(&self, id: u64) {
        let Some(tab) = self.tab_untracked(id) else {
            return;
        };
        let prior = tab.pane.get_untracked();
        self.fullscreen_prior_panes
            .borrow_mut()
            .entry(id)
            .or_insert(prior);
        let web = tab.web_compat();
        self.set_pane_silent(id, Pane::from_view(View::Preview, web));
    }

    /// Leave reading for editing in one step: full-screen reading closes,
    /// the pane shows Split (the text beside its live preview), the editor is
    /// levelled at the source line the reading scroll places the reader, and the
    /// keyboard lands there.
    pub fn edit_from_reading(&self) {
        let Some(id) = self.active_id_untracked() else {
            return;
        };
        if self.fullscreen_reading_untracked() {
            self.exit_fullscreen_reading();
        }
        let Some(tab) = self.tab_untracked(id) else {
            return;
        };
        let web = tab.web_compat();
        self.set_pane(id, Pane::from_view(View::Split, web));
        self.hand_off_reading_line(id);
        self.focus_editor();
    }

    /// Level tab `id`'s source editor at the source line its reading scroll
    /// fraction names. The rendered page and the source do not share a line map,
    /// so this is the nearest estimate; no-op when the reader never scrolled.
    pub(crate) fn hand_off_reading_line(&self, id: u64) {
        let progress = self.reading_progress.get_untracked().clamp(0.0, 1.0);
        if progress <= 0.0 {
            return;
        }
        let Some(tab) = self.tab_untracked(id) else {
            return;
        };
        let text = tab.text.get_untracked();
        let lines = text.lines().count().max(1);
        let last = (lines - 1) as f32;
        let line = (progress * last).round() as u32;
        self.handoff_document_line(id, line);
    }

    pub fn exit_fullscreen_reading(&self) {
        if !self.fullscreen_reading_untracked() {
            return;
        }
        self.fullscreen_reading.set(false);
        let prior = std::mem::take(&mut *self.fullscreen_prior_panes.borrow_mut());
        for (id, pane) in prior {
            if self.tab_untracked(id).is_some() {
                self.set_pane_silent(id, pane);
            }
        }
        if let Some(window) = self.fullscreen_window.borrow_mut().take()
            && let Some(mode) = window.transition.restore
        {
            window.window.set_mode(mode);
        }
        self.focus_editor();
    }
}
