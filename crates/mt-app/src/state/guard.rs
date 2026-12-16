//! The close and save guard: conflict checks, reload, overwrite, Save As and quit.

use super::*;

impl AppState {
    /// Ask before discarding unsaved text. Saving is attempted first; a failed
    /// save or a still-dirty buffer keeps the tab open.
    pub fn request_close_tab(&self, id: u64) {
        let dirty = self.tab(id).is_some_and(|tab| tab.dirty.get());
        if !dirty {
            self.close_tab_now(id);
            return;
        }
        // The in-app guard takes the decision (`ui::notices`): Save, Don't
        // save or Cancel, with Cancel the default.
        self.open_guard(GuardKind::CloseTab(id));
    }

    fn open_guard(&self, kind: GuardKind) {
        self.open_guard_with(kind, None);
    }

    fn open_guard_with(&self, kind: GuardKind, overwrite: Option<SaveAuthorization>) {
        // The guard outlives the control that asked for it (the card replaces
        // the tab's own row), so its signals are the app's.
        let default = kind.default_choice();
        let (choice, busy, notice) = self
            .owner
            .run(|| (signal(default), signal(false), signal(None)));
        self.guard.set(Some(GuardRequest {
            kind,
            choice,
            busy,
            notice,
            overwrite,
        }));
    }

    /// Whether the close or quit guard is up.
    pub(super) fn guard_is_open(&self) -> bool {
        self.guard.get().is_some()
    }

    /// A failed read reports why and leaves the comparison closed, so
    /// Compare cannot be a silent no-op.
    pub fn refresh_conflict_disk(&self, tab: &Tab) -> Result<(), std::io::Error> {
        let loaded = io::load(&tab.path)?;
        let id = tab.id;
        self.conflict_disks.update(|disks| {
            disks.retain(|(entry, ..)| *entry != id);
            disks.push((id, loaded.text, loaded.stamp));
        });
        Ok(())
    }

    /// Note that `tab` differs from its file: its flag goes up and any disk
    /// text from an earlier conflict is dropped, so the comparison can never
    /// show — or mark lines against — a read that predates this conflict.
    /// The text is read when the comparison is asked for
    /// ([`Self::refresh_conflict_disk`]).
    ///
    /// Only a disk version identical to the one the open comparison already
    /// shows is a repeat: a newer version closes that comparison instead of
    /// leaving it on screen as the current disk version.
    pub(super) fn note_conflict(&self, tab: &Tab) {
        self.note_conflict_of(tab, None);
    }

    /// [`Self::note_conflict`] with the disk version the caller just read, so
    /// the comparison's stamp is checked against the bytes in hand instead of
    /// a second read.
    pub(super) fn note_conflict_of(&self, tab: &Tab, disk: Option<&FileStamp>) {
        let repeated = tab.conflict.get_untracked();
        tab.conflict.set(true);
        if repeated && self.conflict_compare.get_untracked() == Some(tab.id) {
            let same = self.compared_stamp(tab.id).is_some_and(|stored| {
                disk.map_or_else(|| stored.matches(&tab.path), |now| stored == *now)
            });
            if same {
                return;
            }
            self.close_compare();
        }
        let id = tab.id;
        self.conflict_disks
            .update(|disks| disks.retain(|(entry, ..)| *entry != id));
    }

    pub(super) fn compared_stamp(&self, id: u64) -> Option<FileStamp> {
        self.conflict_disks
            .get_untracked()
            .into_iter()
            .find(|(entry, ..)| *entry == id)
            .map(|(_, _, stamp)| stamp)
    }

    /// Drop the open comparison when it no longer shows what is on disk: the
    /// file is gone, or a disk event moved past the version it read.
    pub(super) fn invalidate_comparison(&self, tab: &Tab) {
        if self.conflict_compare.get_untracked() != Some(tab.id) {
            return;
        }
        let id = tab.id;
        self.conflict_disks
            .update(|disks| disks.retain(|(entry, ..)| *entry != id));
        self.close_compare();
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

    /// Close the conflict comparison and hand the keyboard back to the
    /// editor.
    pub(crate) fn close_compare(&self) {
        self.conflict_compare.set(None);
        self.focus_editor();
    }

    pub fn guard_move(&self, delta: isize) {
        let Some(request) = self.guard.get() else {
            return;
        };
        let choices = request.kind.choices();
        let current = request.choice.get();
        let index = choices
            .iter()
            .position(|choice| *choice == current)
            .unwrap_or(0);
        let next = (index as isize + delta).rem_euclid(choices.len() as isize) as usize;
        request.choice.set(choices[next]);
    }

    /// The guard's Enter: the selected control's decision.
    pub fn guard_activate(&self) {
        let Some(request) = self.guard.get() else {
            return;
        };
        match request.choice.get() {
            GuardChoice::Save => self.guard_save(),
            GuardChoice::Discard => self.guard_discard(),
            GuardChoice::Cancel => self.guard_cancel(),
            GuardChoice::Confirm => match request.kind {
                GuardKind::ReloadFromDisk(id) => self.guard_reload(id),
                GuardKind::OverwriteDisk(id) => self.guard_overwrite(id),
                // Only the close and quit guards offer the other controls.
                GuardKind::CloseTab(_) | GuardKind::QuitApp => {}
            },
        }
    }

    pub fn guard_save(&self) {
        let Some(request) = self.guard.get() else {
            return;
        };
        if request.busy.get() {
            return;
        }
        let language = self.settings.get().language;
        match request.kind {
            GuardKind::CloseTab(id) => {
                self.set_active(id);
                let untitled = self.tab(id).is_some_and(|tab| tab.untitled);
                if untitled {
                    request.busy.set(true);
                    request.notice.set(None);
                    let state = self.clone();
                    self.spawn_task(async move {
                        let outcome = match state.tab(id) {
                            Some(tab) => state.save_as_tab(tab).await,
                            None => SaveAsOutcome::Failed(SharedString::from(
                                copy::guard_save_failed(language),
                            )),
                        };
                        let Some(request) = state.guard.get() else {
                            return;
                        };
                        if request.kind != GuardKind::CloseTab(id) {
                            return;
                        }
                        request.busy.set(false);
                        match outcome {
                            SaveAsOutcome::Saved(new_id) => {
                                state.guard.set(None);
                                state.close_tab_now(new_id);
                                state.focus_editor();
                            }
                            SaveAsOutcome::Cancelled => request
                                .notice
                                .set(Some(SharedString::from(copy::save_cancelled(language)))),
                            SaveAsOutcome::Failed(reason) => request.notice.set(Some(reason)),
                        }
                    });
                    return;
                }
                let saved = self.save_tab(id);
                if saved {
                    self.guard.set(None);
                    self.close_tab_now(id);
                    self.focus_editor();
                } else {
                    request
                        .notice
                        .set(Some(SharedString::from(copy::guard_save_failed(language))));
                }
            }
            GuardKind::QuitApp => {
                let state = self.clone();
                request.busy.set(true);
                request.notice.set(None);
                self.spawn_task(async move {
                    // Quit re-reads the dirty tabs after every Save As and
                    // before closing: a tab that turned dirty while an
                    // earlier one saved (a translation return) is guarded
                    // too, and Cancel takes the guard away mid-flight.
                    loop {
                        if state.guard.get().is_none() {
                            return;
                        }
                        let Some(tab) = state.open_tabs().into_iter().find(|tab| tab.dirty.get())
                        else {
                            state.guard.set(None);
                            state.close_main_window();
                            return;
                        };
                        let outcome = if tab.untitled {
                            state.save_as_tab(tab).await
                        } else if state.save_tab(tab.id) {
                            SaveAsOutcome::Saved(tab.id)
                        } else {
                            SaveAsOutcome::Failed(SharedString::from(copy::guard_save_failed(
                                language,
                            )))
                        };
                        if !matches!(outcome, SaveAsOutcome::Saved(_)) {
                            if let Some(request) = state.guard.get() {
                                request.busy.set(false);
                                let notice = match outcome {
                                    SaveAsOutcome::Cancelled => {
                                        SharedString::from(copy::save_cancelled(language))
                                    }
                                    SaveAsOutcome::Failed(reason) => reason,
                                    SaveAsOutcome::Saved(_) => {
                                        SharedString::from(copy::guard_save_failed(language))
                                    }
                                };
                                request.notice.set(Some(notice));
                            }
                            state.notify_error(copy::quit_save_failed(language));
                            return;
                        }
                    }
                });
            }
            GuardKind::ReloadFromDisk(_) | GuardKind::OverwriteDisk(_) => {}
        }
    }

    /// The guard's Don't save: close the covered documents, retiring their
    /// recovery records.
    pub fn guard_discard(&self) {
        let Some(request) = self.guard.get() else {
            return;
        };
        self.guard.set(None);
        match request.kind {
            GuardKind::CloseTab(id) => {
                self.close_tab_now(id);
                self.focus_editor();
            }
            GuardKind::QuitApp => {
                self.mark_quit_discarded();
                // The same rule as Save, and the card lists the same
                // documents: whatever is dirty when the decision is made.
                let dirty: Vec<u64> = self.dirty_tabs().iter().map(|tab| tab.id).collect();
                for id in dirty {
                    if let Some(tab) = self.tab(id) {
                        self.retire_tab_recovery(&tab);
                    }
                }
                self.close_main_window();
            }
            GuardKind::ReloadFromDisk(_) | GuardKind::OverwriteDisk(_) => {}
        }
    }

    pub fn guard_cancel(&self) {
        if self.guard.get().is_some() {
            self.guard.set(None);
        }
        if self.active_id().is_some() {
            self.focus_editor();
        }
    }

    pub(crate) fn guard_reload(&self, id: u64) {
        self.guard.set(None);
        let Some(tab) = self.tab(id) else {
            return;
        };
        // The confirmation was for this revision and for the disk event it
        // was shown under: an edit made while the disk was read refuses it,
        // keeping the buffer and its recovery, and so does a newer delete or
        // move, whose notice the older read must never clear.
        let confirmed_revision = tab.revision.get();
        let confirmed_generation = tab.disk_generation.latest();
        let request = tab.reload.begin();
        let state = self.clone();
        self.spawn_task(async move {
            let path = tab.path.clone();
            let answer = blocking({
                let path = path.clone();
                move || {
                    #[cfg(any(test, feature = "test-vault"))]
                    crate::test_vault::wait_for_manual_reload(&path);
                    let loaded = io::load(&path);
                    #[cfg(any(test, feature = "test-vault"))]
                    crate::test_vault::wait_for_commit(&path);
                    loaded
                }
            })
            .await;
            // A newer Reload took this tab's slot while the disk was read:
            // every answer, a failure included, belongs to the request the
            // user replaced and writes nothing.
            if !tab.reload.accepts(request) {
                #[cfg(any(test, feature = "test-vault"))]
                {
                    crate::test_vault::note_superseded_reload(&path);
                    crate::test_vault::note_manual_reload_answer(
                        &path,
                        crate::test_vault::ManualReloadAnswer::Superseded,
                    );
                }
                return;
            }
            let loaded = match answer {
                Ok(Ok(loaded)) => loaded,
                Ok(Err(error)) => {
                    state.notify_failure(crate::i18n::Key::ReloadFailed, &error);
                    #[cfg(any(test, feature = "test-vault"))]
                    crate::test_vault::note_manual_reload_answer(
                        &path,
                        crate::test_vault::ManualReloadAnswer::Failed,
                    );
                    return;
                }
                Err(error) => {
                    state.notify_failure(crate::i18n::Key::ReloadFailed, &error);
                    #[cfg(any(test, feature = "test-vault"))]
                    crate::test_vault::note_manual_reload_answer(
                        &path,
                        crate::test_vault::ManualReloadAnswer::Failed,
                    );
                    return;
                }
            };
            let Some(current) = state.tab(id) else {
                #[cfg(any(test, feature = "test-vault"))]
                crate::test_vault::note_manual_reload_answer(
                    &path,
                    crate::test_vault::ManualReloadAnswer::Closed,
                );
                return;
            };
            // A disk event that moved this tab on while the read was in
            // flight — a delete, a move, another write — owns the tab now:
            // the answer predates it and must not clear its notice.
            if !current.disk_generation.accepts(confirmed_generation) {
                #[cfg(any(test, feature = "test-vault"))]
                crate::test_vault::note_manual_reload_answer(
                    &path,
                    crate::test_vault::ManualReloadAnswer::DiskMoved,
                );
                return;
            }
            state.note_detected_target(&current, &loaded);
            if current.revision.get() != confirmed_revision {
                state.note_conflict_of(&current, Some(&loaded.stamp));
                state.focus_editor();
                #[cfg(any(test, feature = "test-vault"))]
                crate::test_vault::note_manual_reload_answer(
                    &path,
                    crate::test_vault::ManualReloadAnswer::KeptConflict,
                );
                return;
            }
            state.adopt_disk_version(&current, loaded);
            state.notify_named(crate::i18n::Key::Reloaded, &current.path);
            state.focus_editor();
            #[cfg(any(test, feature = "test-vault"))]
            crate::test_vault::note_manual_reload_answer(
                &path,
                crate::test_vault::ManualReloadAnswer::Applied,
            );
        });
    }

    pub(crate) fn guard_overwrite(&self, id: u64) {
        let authorization = self
            .guard
            .get()
            .filter(|request| request.kind == GuardKind::OverwriteDisk(id))
            .and_then(|request| request.overwrite);
        self.guard.set(None);
        let Some(tab) = self.tab(id) else {
            return;
        };
        let Some(authorization) = authorization else {
            self.note_conflict(&tab);
            self.notify_held(SharedString::from(crate::i18n::t(
                self.settings.get().language,
                crate::i18n::Key::SaveConflictDetail,
            )));
            return;
        };
        // The confirmation moves the baseline before its write: a reload read
        // already in flight read the version this decision replaces, and must
        // never commit over the new one.
        Self::advance_disk_baseline(&tab);
        let text = tab.text.get().to_string();
        let loaded = tab.loaded.borrow().clone();
        let saved_revision = tab.revision.get_untracked();
        let saved_position = self.snapshot_history_position(tab.id);
        let state = self.clone();
        self.spawn_task(async move {
            match io::save_with(&loaded, &text, &authorization) {
                Ok(outcome) => {
                    Self::apply_save_outcome(&tab, &outcome);
                    state.settle_saved_history(&tab, saved_revision, saved_position);
                    tab.conflict.set(false);
                    tab.disk_missing.set(false);
                    state.retire_tab_recovery(&tab);
                    state.forget_recovery_track(tab.id);
                    state.record_usage(UsageEvent::ArtifactSaved);
                    state.notify_named(crate::i18n::Key::Saved, &tab.path);
                }
                Err(SaveError::Conflict) => {
                    state.note_conflict(&tab);
                    state.notify_held(SharedString::from(crate::i18n::t(
                        state.settings.get().language,
                        crate::i18n::Key::SaveConflictDetail,
                    )));
                }
                Err(error) => state.notify_failure(crate::i18n::Key::OverwriteFailed, &error),
            }
            state.focus_editor();
        });
    }

    pub(super) fn close_tab_now(&self, id: u64) {
        self.drop_pending_editor_focus(id);
        // The tab's live model work goes with it: the cancel frees the
        // app-wide Review and Revision slots for the remaining tabs.
        self.cancel_review_owned_by(id);
        self.cancel_revision_owned_by(id);
        self.cancel_agent_edit_owned_by(id);
        self.close_bilingual_for_tab(id);
        self.remove_tab_session(id);
        let closed = self.tab(id);
        if let Some(tab) = &closed {
            self.retire_tab_recovery(tab);
        }
        self.forget_recovery_track(id);
        self.conflict_disks
            .update(|disks| disks.retain(|(entry, ..)| *entry != id));
        if self.conflict_compare.get_untracked() == Some(id) {
            self.conflict_compare.set(None);
        }
        self.remove_tab(id);
        // The tab is out of the graph: its ticket signals go with it, so
        // opening and closing tabs does not accumulate nodes.
        if let Some(tab) = closed {
            if let Some(timer) = tab.preview_timer.borrow_mut().take() {
                timer.cancel();
            }
            tab.tickets_owner.dispose();
        }
        // The closed tab's directories lose their watches when no other tab
        // reads them.
        self.sync_document_watches();
        if self.active_id() == Some(id) {
            // The closed tab's failure is not this screen's any more.
            self.clear_shown_review_unavailable();
            let next = self.last_tab_id();
            match next {
                Some(id) => self.set_active(id),
                None => {
                    self.clear_active();
                    if self.fullscreen_reading_untracked() {
                        self.exit_fullscreen_reading();
                    }
                    self.clear_shown_review_result();
                    self.show_revision_session(&RevisionSession::default());
                    self.reset_context();
                }
            }
        }
    }

    pub fn reload_active(&self) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        // The card owns Enter once it shows; until then an Enter must not
        // reach the focused editor and change the text the decision is about.
        self.blur_source_editor();
        self.open_guard(GuardKind::ReloadFromDisk(tab.id));
    }

    /// Move the tab's disk baseline on. Every path that writes or adopts a
    /// disk version calls this, so a read or confirmation from before cannot
    /// commit over it.
    fn advance_disk_baseline(tab: &Tab) {
        tab.disk_generation.begin();
    }

    /// The whole outcome of a completed save: the version it wrote and every
    /// source fact the commit refreshed. Copying the stamp alone leaves the
    /// next save checking an identity, or a Skill binding, the commit replaced.
    pub(super) fn apply_save_outcome(tab: &Tab, outcome: &io::SaveOutcome) {
        let mut loaded = tab.loaded.borrow_mut();
        loaded.stamp = outcome.stamp.clone();
        loaded.encoding = outcome.encoding;
        loaded.had_bom = outcome.had_bom;
        loaded.source_identity = outcome.source_identity.clone();
        // A save that could not re-verify the Skill root reports no origin:
        // the tab keeps its binding and the next save fails closed.
        if let Some(origin) = &outcome.skill_origin {
            loaded.skill_origin = Some(origin.clone());
        }
    }

    pub(super) fn adopt_disk_version(&self, tab: &Tab, loaded: LoadedFile) {
        // The mounted editor's caret, selection and scroll offset are read
        // before the swap; the caret is met where the reader was even when a
        // line above it changed length, while a live selection keeps the
        // editor's own mapping. A tab that is not mounted has nothing to
        // return to.
        let anchor = self.mounted_editor_anchor(tab);
        let watch = WatchIdentity::of(&tab.path, loaded.resolved_target());
        let identity_changed = *tab.watch.borrow() != watch;
        let restored = loaded.text.clone();
        let text = loaded.text.clone();
        *tab.loaded.borrow_mut() = loaded;
        *tab.watch.borrow_mut() = watch;
        // The adopted identity is authoritative: a target an earlier read saw
        // while this tab was dirty is superseded by it.
        *tab.detected_target.borrow_mut() = None;
        // Undo cannot cross a reload: the adopted version is the tab's
        // history floor, so an old step can never write over its bytes.
        self.reset_history(tab.id, true);
        // The retiring comparison must not diff the reloaded buffer.
        batch(|| {
            tab.text.set(SharedString::from(text));
            tab.dirty.set(false);
            tab.conflict.set(false);
            tab.disk_missing.set(false);
        });
        tab.revision.update(|revision| *revision += 1);
        let version = tab.revision.get();
        Self::advance_disk_baseline(tab);
        // The reloaded text is not the text the Review read: its result goes
        // stale, without a dirty mark or a new recovery record.
        self.mark_review_stale(tab.id);
        // The slip plays for a successful adoption only: a conflict or a
        // failed read never reaches this.
        let ticket = self.slip_generation.begin();
        self.reload_slip.set(Some((tab.id, ticket)));
        self.retire_tab_recovery(tab);
        self.forget_recovery_track(tab.id);
        // A retargeted symbolic link reads from a directory the old identity
        // never named: the watch list has to follow the new target.
        if identity_changed {
            self.sync_document_watches();
        }
        if let Some(anchor) = anchor {
            anchor.restore(restored, tab.revision, version);
        }
    }

    /// The mounted source editor's caret, selection and scroll offset, when
    /// it edits `tab`.
    pub(super) fn mounted_editor_anchor(&self, tab: &Tab) -> Option<EditorAnchor> {
        let (id, editor) = self.mounted_source_editor()?;
        if id != tab.id {
            return None;
        }
        EditorAnchor::capture(editor)
    }

    /// A programmatic manual edit, for tests and probes that need the app's
    /// own record-edit/note-edit path without the mounted editor.
    #[cfg(test)]
    pub(crate) fn write_model_text(&self, tab: &Tab, text: String) {
        let before = tab.text.get_untracked();
        if before.as_str() != text.as_str() {
            self.record_edit(tab.id, &before, &text);
        }
        tab.text.set(SharedString::from(text));
        tab.dirty.set(true);
        tab.revision.update(|revision| *revision += 1);
        self.note_edit(tab.id);
    }

    /// The buffer write of a Revision decision: an accept records its own
    /// tagged step; a revert drops that step and rebases what was typed
    /// since, so `Mod+Z` after the ledger takes its decision back can never
    /// replay the reverted change.
    pub(crate) fn write_revision_text(
        &self,
        tab: &Tab,
        text: String,
        change_id: u32,
        applied: bool,
    ) {
        let before = tab.text.get_untracked();
        if before.as_str() != text.as_str() {
            if applied {
                self.record_revision_edit(tab.id, change_id, &before, &text);
            } else {
                self.revert_revision_edit(tab.id, change_id, &before, &text);
            }
        }
        tab.text.set(SharedString::from(text));
        // A revert that lands back on the saved snapshot is not a dirty
        // buffer; the history owns that answer for both directions.
        tab.dirty.set(!self.history_is_clean(tab.id));
        tab.revision.update(|revision| *revision += 1);
        self.note_edit(tab.id);
    }

    /// A verified asynchronous save finished. The text it wrote is clean
    /// only when no edit moved the tab past the snapshot; newer text stays
    /// dirty, and the save's own position is the clean mark so undoing back
    /// to it clears the mark again.
    pub(crate) fn settle_saved_history(&self, tab: &Tab, saved_revision: u64, saved_position: u64) {
        if tab.revision.get_untracked() == saved_revision {
            self.mark_history_clean(tab.id);
            tab.dirty.set(false);
        } else {
            self.mark_history_clean_at(tab.id, saved_position);
            tab.dirty.set(!self.history_is_clean(tab.id));
        }
    }

    pub fn overwrite_active(&self) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        // The card owns Enter once it shows; until then an Enter must not
        // reach the focused editor and change the text the decision is about.
        self.blur_source_editor();
        if tab.disk_missing.get_untracked() {
            self.restore_missing_active(tab);
            return;
        }
        self.request_overwrite(&tab);
    }

    fn request_overwrite(&self, tab: &Tab) {
        match self.capture_overwrite_authorization(tab) {
            Ok(authorization) => {
                self.open_guard_with(GuardKind::OverwriteDisk(tab.id), Some(authorization));
            }
            Err(error) => {
                if io::readable_regular_file(&tab.path).is_err() {
                    tab.disk_missing.set(true);
                }
                self.note_conflict(tab);
                self.notify_failure(crate::i18n::Key::OverwriteFailed, &error);
            }
        }
    }

    pub(super) fn restore_missing_active(&self, tab: Tab) {
        let authorization = {
            let loaded = tab.loaded.borrow();
            SaveAuthorization::normal().authorize_missing_recreation(&loaded)
        };
        let authorization = match authorization {
            Ok(authorization) => authorization,
            Err(SaveError::Conflict) => {
                match io::readable_regular_file(&tab.path) {
                    Ok(()) => {
                        #[cfg(any(test, feature = "test-vault"))]
                        crate::test_vault::keep_mine_probe_readable(&tab.path);
                        tab.disk_missing.set(false);
                        self.note_conflict(&tab);
                        self.request_overwrite(&tab);
                    }
                    Err(error) => {
                        self.notify_failure(crate::i18n::Key::OverwriteFailed, &error);
                    }
                }
                return;
            }
            Err(error) => {
                self.notify_failure(crate::i18n::Key::OverwriteFailed, &error);
                return;
            }
        };
        Self::advance_disk_baseline(&tab);
        let text = tab.text.get().to_string();
        let loaded = tab.loaded.borrow().clone();
        let saved_revision = tab.revision.get_untracked();
        let saved_position = self.snapshot_history_position(tab.id);
        let state = self.clone();
        self.spawn_task(async move {
            match io::save_with(&loaded, &text, &authorization) {
                Ok(outcome) => {
                    Self::apply_save_outcome(&tab, &outcome);
                    state.settle_saved_history(&tab, saved_revision, saved_position);
                    tab.conflict.set(false);
                    tab.disk_missing.set(false);
                    state.retire_tab_recovery(&tab);
                    state.forget_recovery_track(tab.id);
                    state.record_usage(UsageEvent::ArtifactSaved);
                    state.notify_named(crate::i18n::Key::Saved, &tab.path);
                }
                Err(SaveError::Conflict) => match io::readable_regular_file(&tab.path) {
                    Ok(()) => {
                        tab.disk_missing.set(false);
                        state.note_conflict(&tab);
                        state.notify_held(SharedString::from(crate::i18n::t(
                            state.settings.get().language,
                            crate::i18n::Key::SaveConflictDetail,
                        )));
                    }
                    Err(error) => state.notify_failure(crate::i18n::Key::OverwriteFailed, &error),
                },
                Err(error) => state.notify_failure(crate::i18n::Key::OverwriteFailed, &error),
            }
            state.focus_editor();
        });
    }

    /// The disk version an Overwrite confirmation is bound to: the version an
    /// open comparison shows, or the destination read now. The commit refuses
    /// if the disk no longer matches it.
    fn capture_overwrite_authorization(&self, tab: &Tab) -> Result<SaveAuthorization, SaveError> {
        let compared = (self.conflict_compare.get_untracked() == Some(tab.id))
            .then(|| self.compared_stamp(tab.id))
            .flatten();
        let loaded = tab.loaded.borrow();
        match compared {
            Some(stamp) => Ok(SaveAuthorization::normal().authorize_overwrite_of(stamp)),
            None => SaveAuthorization::normal().authorize_current_overwrite(&loaded),
        }
    }

    /// A picked destination another tab has open is refused: two tabs never
    /// edit one file.
    pub fn save_as_active(&self) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let state = self.clone();
        self.spawn_task(async move {
            state.save_as_tab(tab).await;
        });
    }

    async fn save_as_tab(&self, tab: Tab) -> SaveAsOutcome {
        let language = self.settings.get().language;
        let picked = self.pick_with_focus(pick_save_path(
            SaveDialog::new()
                .title(crate::i18n::t(
                    self.settings.get().language,
                    crate::i18n::Key::SaveAsPicker,
                ))
                .file_name(tab.title.to_string())
                .filter(nsh_core::file_dialog::FileFilter::new(
                    "Markdown",
                    ["md", "markdown"],
                )),
        ));
        // Test-only: the picker was asked before this stop and the answer is
        // not read until the test releases it.
        #[cfg(any(test, feature = "test-vault"))]
        let _ = blocking(crate::test_vault::wait_for_save_gate).await;
        match picked.await {
            Ok(Some(path)) => {
                let path = mt_core::workspace::long_path(&path);
                if !tab.untitled && path == tab.path {
                    // Its own file: a plain Save, with its conflict check.
                    return if self.save_tab(tab.id) {
                        SaveAsOutcome::Saved(tab.id)
                    } else {
                        SaveAsOutcome::Failed(SharedString::from(copy::guard_save_failed(language)))
                    };
                }
                if self
                    .open_tabs()
                    .iter()
                    .any(|other| other.id != tab.id && other.path == path)
                {
                    // The file's name, not the folder it sits in.
                    let name = crate::i18n::file_name(&path);
                    let reason =
                        crate::i18n::save_as_path_already_open_message(language, Path::new(&name));
                    self.notify_held(reason.clone());
                    return SaveAsOutcome::Failed(SharedString::from(reason));
                }
                let text = tab.text.get().to_string();
                let (newline, had_bom) = {
                    let loaded = tab.loaded.borrow();
                    (loaded.newline, loaded.had_bom)
                };
                let saved = match io::save_as(&path, &text, newline, had_bom) {
                    // The native dialog already asked before this existing
                    // file was chosen: replace the entry it showed.
                    Err(SaveError::DestinationExists) => {
                        io::overwrite_as(&path, &text, newline, had_bom)
                    }
                    saved => saved,
                };
                match saved {
                    Ok(loaded) => {
                        self.close_tab_now(tab.id);
                        let new_id = self.add_tab(loaded);
                        self.refresh_workspace_entries(&path);
                        self.record_usage(UsageEvent::ArtifactSaved);
                        SaveAsOutcome::Saved(new_id)
                    }
                    Err(error) => {
                        // The real I/O reason is the failed save's answer: the
                        // guard shows it, not a generic line.
                        let reason = copy::save_as_write_failed(language, &error);
                        self.notify_error(reason.clone());
                        SaveAsOutcome::Failed(SharedString::from(reason))
                    }
                }
            }
            Ok(None) => SaveAsOutcome::Cancelled,
            Err(error) => {
                let reason = copy::save_as_picker_failed(language, &error);
                self.notify_error(reason.clone());
                SaveAsOutcome::Failed(SharedString::from(reason))
            }
        }
    }

    /// Saves the active document through the core's guarded commit. A conflict
    /// is reported, never silently overwritten.
    pub fn save_active(&self) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        if tab.untitled {
            self.save_as_active();
            return;
        }
        self.save_tab(tab.id);
    }

    fn save_tab(&self, id: u64) -> bool {
        let Some(tab) = self.tab(id) else {
            return false;
        };
        if tab.untitled {
            let language = self.settings.get().language;
            self.notify_held(SharedString::from(copy::untitled_save_first(language)));
            return false;
        }
        let text = tab.text.get().to_string();
        let saved = {
            let loaded = tab.loaded.borrow();
            io::save_with(&loaded, &text, &SaveAuthorization::normal())
        };
        match saved {
            Ok(outcome) => {
                Self::apply_save_outcome(&tab, &outcome);
                self.mark_history_clean(tab.id);
                tab.dirty.set(false);
                tab.conflict.set(false);
                Self::advance_disk_baseline(&tab);
                self.retire_tab_recovery(&tab);
                self.forget_recovery_track(tab.id);
                self.record_usage(UsageEvent::ArtifactSaved);
                self.notify_named(crate::i18n::Key::Saved, &tab.path);
                true
            }
            Err(SaveError::Conflict) => {
                self.note_conflict(&tab);
                self.notify_held(SharedString::from(crate::i18n::t(
                    self.settings.get().language,
                    crate::i18n::Key::SaveConflictDetail,
                )));
                false
            }
            Err(error) => {
                self.notify_failure(crate::i18n::Key::SaveFailed, &error);
                false
            }
        }
    }

    /// Ask before discarding every dirty buffer, then close the window. Quit
    /// and every user close of the window (its close button, Alt+F4: `app.rs`
    /// turns `close_on_press` off and routes `on_close_press` here) take this
    /// path; the in-app guard (`ui::notices`) takes the decision. A dirty
    /// buffer is checkpointed before the guard as a best-effort extra guard
    /// against a failed save.
    pub fn request_quit(&self) {
        let dirty: Vec<u64> = self.dirty_tabs().iter().map(|tab| tab.id).collect();
        if dirty.is_empty() {
            self.close_main_window();
            return;
        }
        self.checkpoint_dirty_now();
        // The in-app guard takes the decision (`ui::notices`).
        self.open_guard(GuardKind::QuitApp);
    }

    /// Closes the app's declared main window; the app's quit mode
    /// (`LastWindowClosed`, set in `app.rs`) ends the app when its last
    /// window closes. Falls back to quitting when the window never rendered
    /// (a headless close before the first frame).
    fn close_main_window(&self) {
        if let Some(window) = self.main_window.borrow().clone() {
            window.close();
        } else {
            nsh_core::element::desktop::quit();
        }
    }
}
