//! Crash recovery checkpoints: what a tab's next checkpoint is, when they run, and
//! restoring or discarding recovered records.

use super::*;

impl AppState {
    /// Remember that a tab was edited, so its next checkpoint waits for a
    /// short idle window instead of copying on every keystroke.
    pub fn note_edit(&self, id: u64) {
        self.observe_revision_edit(id);
        let now = Instant::now();
        self.recovery_tracks
            .borrow_mut()
            .entry(id)
            .and_modify(|track| track.last_edit = now)
            .or_insert(RecoveryTrack {
                last_edit: now,
                last_checkpoint: None,
            });
        self.mark_review_stale(id);
    }

    pub(super) fn mark_review_stale(&self, id: u64) {
        let binding = self.review_bindings.borrow().get(&id).copied();
        let changed = binding.is_some_and(|binding| {
            binding.tab_id == id
                && self
                    .tabs
                    .get()
                    .iter()
                    .find(|tab| tab.id == id)
                    .is_none_or(|tab| tab.revision.get() != binding.snapshot.revision)
        });
        if !changed {
            return;
        }
        let stale = {
            let mut views = self.review_views.borrow_mut();
            let Some(view) = views.get_mut(&id) else {
                return;
            };
            view.status =
                crate::i18n::t(self.settings.get().language, crate::i18n::Key::ReviewStale)
                    .to_owned();
            view.stale = true;
            view.clone()
        };
        if self.active.get() == Some(id) {
            self.review_view.set(Some(stale));
        }
    }

    /// The checkpoint identity and metadata for one tab. Untitled drafts use a
    /// session-unique memory key and omit a source path so recovery never
    /// invents a file that was never saved.
    fn checkpoint_for_tab(tab: &Tab) -> RecoveryCheckpoint {
        let loaded = tab.loaded.borrow();
        let metadata = if tab.untitled {
            RecoveryMetadata {
                source_path: None,
                encoding_name: loaded.encoding.name().to_owned(),
                had_bom: loaded.had_bom,
                newline: loaded.newline,
                original_stamp: loaded.stamp.clone(),
                source_identity: loaded.source_identity.clone(),
                decode_had_errors: loaded.decode_had_errors,
            }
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
        let Some(store) = self.recovery.as_ref() else {
            return;
        };
        let tabs: Vec<Tab> = self
            .tabs
            .get()
            .iter()
            .filter(|tab| tab.dirty.get())
            .cloned()
            .collect();
        if tabs.is_empty() {
            return;
        }
        let active_keys: HashSet<RecoveryKey> =
            tabs.iter().map(|tab| tab.recovery_key.clone()).collect();
        let now = Instant::now();
        let mut failure = None;
        for tab in tabs {
            let should_write = {
                let mut tracks = self.recovery_tracks.borrow_mut();
                let track = tracks.entry(tab.id).or_insert(RecoveryTrack {
                    last_edit: now,
                    last_checkpoint: None,
                });
                let idle = now.saturating_duration_since(track.last_edit) >= Duration::from_secs(2);
                let due = track.last_checkpoint.is_none_or(|last| {
                    now.saturating_duration_since(last) >= Duration::from_secs(10)
                });
                if idle || due {
                    track.last_checkpoint = Some(now);
                    true
                } else {
                    false
                }
            };
            if !should_write {
                continue;
            }
            let checkpoint = Self::checkpoint_for_tab(&tab);
            if let Err(error) = store.checkpoint(&checkpoint, &active_keys) {
                failure = Some(error.to_string());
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
        let tabs: Vec<Tab> = self
            .tabs
            .get()
            .iter()
            .filter(|tab| tab.dirty.get())
            .cloned()
            .collect();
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

    /// Reopen a recovered buffer as a dirty tab. Its original stamp is kept so
    /// Save still refuses to overwrite a file changed since the checkpoint.
    pub fn restore_recovered(&self, record: &RecoveredRecord) {
        let key = record.record.key.clone();
        let untitled = record.record.metadata.source_path.is_none();
        let loaded = recovered_loaded(record);
        let recovered_path = loaded.path.clone();
        self.add_tab_with(loaded, true);
        if untitled {
            if let Some(id) = self.active.get() {
                let (_, title) = self.next_untitled(self.settings.get().language, Some(id));
                self.tabs.update(|tabs| {
                    if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == id) {
                        tab.untitled = true;
                        tab.title = title;
                        tab.recovery_key = key.clone();
                    }
                });
            }
            self.settings.update(|settings| {
                settings
                    .recent_targets
                    .retain(|target| target.path != recovered_path);
            });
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

fn recovered_loaded(record: &RecoveredRecord) -> LoadedFile {
    let metadata = &record.record.metadata;
    LoadedFile {
        path: metadata
            .source_path
            .clone()
            .unwrap_or_else(|| PathBuf::from("recovered.md")),
        text: record.record.text.clone(),
        stamp: metadata.original_stamp.clone(),
        skill_origin: None,
        newline: metadata.newline,
        had_bom: metadata.had_bom,
        encoding: encoding_rs::Encoding::for_label(metadata.encoding_name.as_bytes())
            .unwrap_or(encoding_rs::UTF_8),
        decode_had_errors: metadata.decode_had_errors,
        source_identity: metadata.source_identity.clone(),
    }
}
