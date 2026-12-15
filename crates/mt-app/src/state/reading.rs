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
