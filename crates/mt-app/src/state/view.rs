//! The view track, the pane selection and the sidebar layout.

use super::*;

impl AppState {
    pub fn set_pane(&self, id: u64, pane: Pane) {
        if let Some(tab) = self
            .tabs
            .with(|tabs| tabs.iter().find(|tab| tab.id == id).cloned())
        {
            if pane.view() == View::Preview
                && pane.web() != tab.pane.get_untracked().web()
                && self.active.get_untracked() == Some(id)
            {
                // This renderer is about to be replaced; don't send focus
                // to its still-mounted outgoing node in this commit.
                self.reading_view.set(None);
            }
            let web = if pane.view() == View::Edit {
                tab.web_compat()
            } else {
                pane.web()
            };
            tab.web_preference.set(web);
            tab.pane.set(pane);
            self.chosen_pane.set(pane);
            self.chosen_web.set(web);
            // The lib-test binary shares one settings dir; a pane choice must
            // not follow the next test's state into a different pane.
            #[cfg(not(test))]
            {
                self.settings
                    .update(|settings| settings.document_pane = pane.stored());
                let _ =
                    self.save_settings_with(&self.settings.get(), SettingsData::try_save_general);
            }
        }
    }

    pub fn set_sidebar_open(&self, open: bool) {
        self.sidebar_open.set(open);
        self.settings
            .update(|settings| settings.sidebar_expanded = open);
        // Tests observe the same setting without writing to the shared test directory.
        #[cfg(not(test))]
        let _ = self.save_settings_with(&self.settings.get(), SettingsData::try_save_general);
    }

    pub(crate) fn toggle_sidebar(&self, layout: Layout) {
        if layout.field_overlays() {
            self.sidebar_overlay.update(|open| *open = !*open);
        } else {
            self.sidebar_overlay.set(false);
            self.set_sidebar_open(!self.sidebar_open.get());
        }
    }

    pub(crate) fn active_view(&self) -> View {
        self.active_tab()
            .map_or(View::Edit, |tab| tab.pane.get().view())
    }

    pub fn cycle_view(&self) {
        self.set_view(self.active_view().next());
    }

    pub fn set_web_compat(&self, web: bool) {
        if let Some(tab) = self.active_tab() {
            let view = tab.pane.get().view();
            if view == View::Edit {
                tab.web_preference.set(web);
            }
            self.set_pane(tab.id, Pane::from_view(view, web));
        }
    }

    fn set_view(&self, view: View) {
        if let Some(tab) = self.active_tab() {
            self.set_pane(tab.id, Pane::from_view(view, tab.web_compat()));
        }
    }

    pub fn set_view_track_now(&self, ratio: f32) {
        self.view_tween.set_now(self.view_track, ratio);
    }

    pub(crate) fn snap_view_track(&self) {
        let ratio = self.view_track.get_untracked();
        let view = if ratio <= 0.25 {
            View::Preview
        } else if ratio <= 0.75 {
            View::Split
        } else {
            View::Edit
        };
        if self.active_view() == view {
            self.set_view_stop(view);
        } else {
            self.set_view(view);
        }
    }

    fn set_view_stop(&self, view: View) {
        self.view_tween
            .to(self.owner, self.view_track, view.stop(), TrackCurve::Camera);
    }

    pub(super) fn observe_view_stop(&self) {
        let state = self.clone();
        let previous = Cell::new(None);
        effect(move || {
            let tab = state.active_tab();
            let id = tab.as_ref().map(|tab| tab.id);
            let view = tab.map_or(View::Edit, |tab| tab.pane.get().view());
            let reduced = motion::reduced_motion();
            let before = previous.replace(Some((id, view, reduced)));
            if before.is_none_or(|(old_id, _, _)| old_id != id) || reduced {
                state.set_view_track_now(view.stop());
            } else if before.is_some_and(|(_, old_view, _)| old_view != view) {
                state.set_view_stop(view);
            }
        });
    }
}
