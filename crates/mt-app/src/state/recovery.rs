//! Crash recovery checkpoints: what a tab's next checkpoint is, when they run, and
//! restoring or discarding recovered records.

use super::*;

impl AppState {
    /// Remember that a tab was edited, so its next checkpoint waits for a
    /// short idle window instead of copying on every keystroke.
    pub fn note_edit(&self, id: u64) {
        self.observe_revision_edit(id);
        self.mark_bilingual_stale(id);
        self.recovery_tracks
            .borrow_mut()
            .entry(id)
            .or_default()
            .mark_dirty(nsh_core::time::now());
        self.mark_review_stale(id);
    }

    /// The checkpoint identity and metadata for one tab. Untitled drafts use a
    /// session-unique memory key and omit a source path so recovery never
    /// invents a file that was never saved.
    fn checkpoint_for_tab(tab: &Tab) -> RecoveryCheckpoint {
        let loaded = tab.loaded.borrow();
        let metadata = if tab.untitled {
            RecoveryMetadata::for_untitled_buffer(&loaded)
        } else {
            RecoveryMetadata::from_loaded_file(&loaded)
        };
        RecoveryCheckpoint {
            key: tab.recovery_key.clone(),
            text: tab.text.get().to_string(),
            metadata,
            revision: None,
        }
    }

    /// Write idle or interval-due dirty buffers. Checkpoints are best effort:
    /// a failure is surfaced, never allowed to block editing or saving.
    pub fn checkpoint_tick(&self) {
        #[cfg(any(test, feature = "test-vault"))]
        crate::test_vault::note_checkpoint_tick();
        let Some(store) = self.recovery.as_ref() else {
            return;
        };
        let tabs = self.dirty_tabs();
        if tabs.is_empty() {
            return;
        }
        let active_keys: HashSet<RecoveryKey> =
            tabs.iter().map(|tab| tab.recovery_key.clone()).collect();
        // The engine's clock, so a manual-clock test advances the schedule.
        let now = nsh_core::time::now();
        let mut failure = None;
        for tab in tabs {
            let dispatched = {
                let mut tracks = self.recovery_tracks.borrow_mut();
                let schedule = tracks.entry(tab.id).or_default();
                schedule
                    .is_due(now)
                    .then(|| schedule.checkpoint_dispatched(now))
                    .flatten()
            };
            let Some(timing) = dispatched else {
                continue;
            };
            let checkpoint = Self::checkpoint_for_tab(&tab);
            let outcome = store.checkpoint(&checkpoint, &active_keys);
            let mut tracks = self.recovery_tracks.borrow_mut();
            let schedule = tracks.entry(tab.id).or_default();
            match outcome {
                Ok(_) => schedule.checkpoint_written(timing),
                Err(error) => {
                    schedule.checkpoint_failed(timing, now);
                    failure = Some(error.to_string());
                }
            }
        }
        if let Some(error) = failure {
            self.notify_error(copy::checkpoint_failed(
                self.settings.get().language,
                &error,
            ));
        }
    }

    /// Best-effort checkpoint of every dirty buffer before the guarded quit
    /// dialog. This is not a substitute for the Save / Discard / Cancel
    /// decision; it only keeps the latest text recoverable if the dialog or
    /// save path fails.
    pub(super) fn checkpoint_dirty_now(&self) {
        if self.quit_discarded.get() {
            return;
        }
        let Some(store) = self.recovery.as_ref() else {
            return;
        };
        let tabs = self.dirty_tabs();
        if tabs.is_empty() {
            return;
        }
        let active_keys: HashSet<RecoveryKey> =
            tabs.iter().map(|tab| tab.recovery_key.clone()).collect();
        for tab in tabs {
            let checkpoint = Self::checkpoint_for_tab(&tab);
            let _ = store.checkpoint(&checkpoint, &active_keys);
        }
    }

    /// Delete one checkpoint once its text is saved or the tab is closed
    /// deliberately.
    fn retire_recovery_key(&self, key: &RecoveryKey) {
        if let Some(store) = &self.recovery {
            let _ = store.invalidate_and_delete(key);
        }
    }

    pub(super) fn retire_tab_recovery(&self, tab: &Tab) {
        self.retire_recovery_key(&tab.recovery_key);
    }

    /// Whether this state opened a recovery store: false off Windows, where
    /// DPAPI is unavailable.
    #[cfg(test)]
    pub(crate) fn recovery_available_for_test(&self) -> bool {
        self.recovery.is_some()
    }

    /// Write every dirty tab's checkpoint now; a test needs the record a
    /// later save must retire.
    #[cfg(test)]
    pub(crate) fn checkpoint_dirty_now_for_test(&self) {
        self.checkpoint_dirty_now();
    }

    /// Whether `key`'s checkpoint is on disk right now.
    #[cfg(test)]
    pub(crate) fn has_recovery_checkpoint_for_test(&self, key: &RecoveryKey) -> bool {
        self.recovery.as_ref().is_some_and(|store| {
            store
                .recover()
                .is_ok_and(|scan| scan.records.iter().any(|record| &record.record.key == key))
        })
    }

    /// Forget `tab_id`'s checkpoint schedule: its tab is saved or gone.
    pub(super) fn forget_recovery_track(&self, tab_id: u64) {
        self.recovery_tracks.borrow_mut().remove(&tab_id);
    }

    /// The quit decision is taken: a later checkpoint must not race it.
    pub(super) fn mark_quit_discarded(&self) {
        self.quit_discarded.set(true);
    }

    /// Reopen a recovered buffer as a dirty tab. Its original stamp is kept so
    /// Save still refuses to overwrite a file changed since the checkpoint.
    pub fn restore_recovered(&self, record: &RecoveredRecord) {
        let key = record.record.key.clone();
        let untitled = record.record.metadata.source_path.is_none();
        let loaded = recovered_loaded(record);
        let recovered_path = loaded.path.clone();
        self.add_tab_with(loaded, true);
        if untitled {
            if let Some(id) = self.active_id() {
                let (_, title) = self.next_untitled(self.settings.get().language, Some(id));
                self.make_tab_untitled(id, title, key.clone());
            }
            self.forget_recent_target_in_memory(&recovered_path);
        }
        if record.source_conflicted {
            if let Some(tab) = self.active_tab() {
                self.note_conflict(&tab);
            }
            self.notify_held(SharedString::from(copy::recovered_conflict(
                self.settings.get().language,
            )));
        }
        self.recovery_records
            .update(|records| records.retain(|record| record.record.key != key));
        self.record_usage(UsageEvent::RecoveryRestored);
    }

    pub fn discard_recovered(&self, record: &RecoveredRecord) {
        self.begin_undo(vec![record.clone()], copy::undo_discard);
    }

    pub fn restore_all_recovered(&self) {
        for record in self.recovery_records.get() {
            self.restore_recovered(&record);
        }
    }

    pub fn discard_all_recovered(&self) {
        self.begin_undo(self.recovery_records.get(), copy::undo_discard_all);
    }

    /// There is one pending slot: a second Tier-2 action commits the older
    /// hold at once, then starts its own.
    fn begin_undo(&self, records: Vec<RecoveredRecord>, label: fn(Language) -> &'static str) {
        if records.is_empty() {
            return;
        }
        let keys: HashSet<RecoveryKey> = records
            .iter()
            .map(|record| record.record.key.clone())
            .collect();
        self.recovery_records
            .update(|current| current.retain(|record| !keys.contains(&record.record.key)));
        let reverse: Rc<dyn Fn() -> Result<(), SharedString>> = {
            let state = self.clone();
            let keys = keys.clone();
            let restored = records.clone();
            Rc::new(move || {
                state.recovery_records.update(|current| {
                    current.retain(|record| !keys.contains(&record.record.key));
                    current.extend(restored.clone());
                    current.sort_by_key(|record| record.record.checkpointed_at);
                });
                Ok(())
            })
        };
        let commit: Rc<dyn Fn()> = {
            let state = self.clone();
            Rc::new(move || state.delete_recovered(&records))
        };
        self.notify_undo(
            StatusSurface::Editor,
            copy::discarded_draft,
            UndoNotice {
                label,
                reverse,
                commit,
            },
        );
    }

    /// Only the commit bound to the draft it captured may delete: a newer
    /// checkpoint under the same key means the path was reopened and edited,
    /// and a record the scan could not read cannot be confirmed as the
    /// captured one.
    fn delete_recovered(&self, records: &[RecoveredRecord]) {
        let Some(store) = &self.recovery else {
            return;
        };
        let Ok(scan) = store.recover() else {
            return;
        };
        for record in records {
            let replaced = scan.records.iter().any(|current| {
                current.record.key == record.record.key
                    && current.record.checkpointed_at != record.record.checkpointed_at
            });
            let unconfirmed = scan
                .issues
                .iter()
                .any(|issue| issue.key().is_some_and(|key| key == record.record.key));
            if !replaced && !unconfirmed {
                let _ = store.invalidate_and_delete(&record.record.key);
            }
        }
    }
}

/// The display name an untitled recovered buffer comes back under: recovery
/// never invents a file that was never saved, and the core round-trip takes
/// the caller's own name.
const RECOVERED_UNTITLED_PATH: &str = "recovered.md";

fn recovered_loaded(record: &RecoveredRecord) -> LoadedFile {
    record
        .record
        .to_loaded_file(Path::new(RECOVERED_UNTITLED_PATH))
}
