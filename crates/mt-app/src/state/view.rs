//! The view track, the pane selection and the sidebar layout.

use super::*;

#[derive(Clone, Copy)]
pub(crate) enum TrackCurve {
    Camera,
    Rail,
    Fade,
}

impl TrackCurve {
    fn duration(self) -> f32 {
        match self {
            Self::Camera => motion::CAMERA_MS,
            Self::Rail => motion::RAIL_WIDEN_MS,
            Self::Fade => motion::REDUCED_CROSSFADE_MS,
        }
    }

    fn progress(self, elapsed_ms: f32) -> f32 {
        match self {
            Self::Camera => motion::camera_progress(elapsed_ms),
            Self::Rail => {
                static CURVE: LazyLock<Vec<f32>> = LazyLock::new(|| {
                    sample_easing(motion::EASE_OUT, motion::RAIL_WIDEN_MS as usize + 1)
                });
                let index = elapsed_ms.floor() as usize;
                let fraction = elapsed_ms - index as f32;
                CURVE[index] + (CURVE[index + 1] - CURVE[index]) * fraction
            }
            Self::Fade => elapsed_ms / self.duration(),
        }
    }
}

/// A track's ticket is owned by its surface; a retarget reads the last
/// published ratio, and a pending frame from the old target cannot write it.
#[derive(Clone)]
pub(crate) struct TrackTween(TicketSlot);

impl Default for TrackTween {
    fn default() -> Self {
        Self(TicketSlot::new())
    }
}

impl TrackTween {
    fn cancel(&self) -> Ticket {
        self.0.supersede()
    }

    pub(crate) fn set_now(&self, value: Signal<f32>, target: f32) {
        self.cancel();
        value.set(target.clamp(0.0, 1.0));
    }

    pub(crate) fn to(&self, owner: Owner, value: Signal<f32>, target: f32, curve: TrackCurve) {
        let generation = self.cancel();
        let from = value.get_untracked();
        if (!matches!(curve, TrackCurve::Fade) && motion::reduced_motion()) || from == target {
            value.set(target);
            return;
        }
        TrackFrames {
            owner,
            tween: self.clone(),
            generation,
            value,
            from,
            target,
            curve,
            start: nsh_core::time::now(),
        }
        .next();
    }
}

struct TrackFrames {
    owner: Owner,
    tween: TrackTween,
    generation: Ticket,
    value: Signal<f32>,
    from: f32,
    target: f32,
    curve: TrackCurve,
    start: nsh_core::time::Instant,
}

impl TrackFrames {
    fn next(self) {
        let owner = self.owner;
        owner.run(|| {
            request_animation_frame(move |at| {
                if !self.tween.0.accepts(self.generation) {
                    return;
                }
                let elapsed = at.saturating_duration_since(self.start).as_secs_f32() * 1000.0;
                if elapsed >= self.curve.duration() {
                    self.value.set(self.target);
                } else {
                    let progress = self.curve.progress(elapsed).clamp(0.0, 1.0);
                    self.value
                        .set(self.from + (self.target - self.from) * progress);
                    self.next();
                }
            });
        });
    }
}

/// Which surface the field is showing. Exactly one at a time; the order below
/// is the order of precedence, and a revision outranks the review that
/// produced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldSurface {
    /// Nothing: the room is calm and the field is open space.
    None,
    /// A proposal to accept or reject (revision).
    Revision,
    /// A review: loading, questions, findings, stale, diagnostics.
    Review,
    /// The Effective Agent Context.
    Context,
    /// The rendered document, in Split or Preview.
    Preview,
}

impl AppState {
    /// Whether the Revision field is showing anything: a request in flight,
    /// a proposal, or an outcome line.
    pub fn revision_field_open(&self) -> bool {
        self.revision_busy()
            || self.revision_hunks.with(|hunks| !hunks.is_empty())
            || self.revision_status.get().is_some()
    }

    /// Whether the Review field is showing: its result belongs to the tab on
    /// screen (or has no tab), or its preparation failed and the field
    /// explains it.
    pub(crate) fn review_field_open(&self) -> bool {
        let belongs = self
            .review_view
            .get()
            .is_none_or(|view| view.tab_id.is_none() || view.tab_id == self.active.get());
        (self.review_open.get() && belongs) || self.review_unavailable.get().is_some()
    }

    /// Whether the Effective Agent Context field is open.
    pub(crate) fn context_field_open(&self) -> bool {
        self.context_open.get()
    }

    /// Whether the active tab shows a reading pane.
    pub(crate) fn preview_open(&self) -> bool {
        self.active_tab()
            .is_some_and(|tab| tab.pane.get().view() != View::Edit)
    }

    /// Whether a conflict comparison is on screen: the comparison was asked
    /// for *and* its disk text is there to show. The text is read when the
    /// comparison opens and dropped when a new conflict is noticed, so an old
    /// read can never reopen, or be shown as, this conflict's disk version.
    pub(crate) fn compare_is_open(&self) -> bool {
        let Some(tab) = self.active_tab() else {
            return false;
        };
        if !tab.conflict.get() || self.conflict_compare.get() != Some(tab.id) {
            return false;
        }
        self.conflict_disks
            .get()
            .into_iter()
            .any(|(id, ..)| id == tab.id)
    }

    /// What the field shows for this state.
    pub(crate) fn surface(&self) -> FieldSurface {
        if self.revision_field_open() {
            FieldSurface::Revision
        } else if self.review_field_open() {
            FieldSurface::Review
        } else if self.context_field_open() {
            FieldSurface::Context
        } else if self.preview_open() {
            FieldSurface::Preview
        } else {
            FieldSurface::None
        }
    }

    /// Whether the full-preview screen owns the document area.
    pub(crate) fn shows_full_preview(&self) -> bool {
        self.surface() == FieldSurface::Preview && self.active_view() == View::Preview
    }

    /// Whether a surface that levels lines with its docked reading position
    /// is in the field (the review, a revision, a conflict comparison). The
    /// column shows the editor's line numbers — a reading pass's gutter —
    /// only then; the context reads a document of its own and never moves
    /// this one.
    pub(crate) fn docked_surfaces(&self) -> bool {
        self.review_field_open() || self.revision_field_open() || self.compare_is_open()
    }

    /// Close the conflict comparison and hand the keyboard back to the
    /// editor.
    pub(crate) fn close_compare(&self) {
        self.conflict_compare.set(None);
        self.focus_editor();
    }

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

    pub(crate) fn toggle_sidebar(&self, field_overlays: bool) {
        if field_overlays {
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
