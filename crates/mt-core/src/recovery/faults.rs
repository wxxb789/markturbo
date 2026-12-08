//! Fault injection for the recovery tests.
//!
//! Only a child module may name the store's private fields, and the whole
//! surface is compiled only for `cfg(test)`; a production build has neither
//! the failure points nor the branches that consult them.

use std::sync::atomic::AtomicUsize;

use super::*;

#[derive(Default)]
pub(super) struct TestFailurePoints {
    pub(super) persist: AtomicBool,
    pub(super) retirement_marker_sync: AtomicBool,
    pub(super) rename: AtomicBool,
    pub(super) delete: AtomicBool,
    pub(super) presence: Mutex<Option<PathBuf>>,
    pub(super) retention_scans: AtomicUsize,
    pub(super) after_checkpoint_prepare: Mutex<Option<TestPause>>,
    pub(super) after_checkpoint_final_check: Mutex<Option<TestPause>>,
    pub(super) after_retirement_marker: Mutex<Option<TestPause>>,
    pub(super) before_transaction_journal: Mutex<Option<TestPause>>,
    pub(super) after_transaction_journal: Mutex<Option<TestPause>>,
    pub(super) after_eviction_reservation: Mutex<Option<TestPause>>,
}

pub(super) struct TestPause {
    pub(super) started: std::sync::mpsc::Sender<()>,
    pub(super) release: Mutex<std::sync::mpsc::Receiver<()>>,
}

impl RecoveryStore {
    pub(super) fn atomic_write(&self, path: &Path, ciphertext: &[u8]) -> Result<(), RecoveryError> {
        let temp = self.prepare_atomic_write(path, ciphertext)?;
        self.persist_prepared_write(temp, path)
    }

    pub(super) fn fail_next_retirement_marker_sync_for_test(&self) {
        self.failures
            .retirement_marker_sync
            .store(true, Ordering::SeqCst);
    }

    pub(super) fn fail_next_persist_for_test(&self) {
        self.failures.persist.store(true, Ordering::SeqCst);
    }

    pub(super) fn fail_next_rename_for_test(&self) {
        self.failures.rename.store(true, Ordering::SeqCst);
    }

    pub(super) fn fail_next_delete_for_test(&self) {
        self.failures.delete.store(true, Ordering::SeqCst);
    }

    pub(super) fn fail_next_presence_for_test(&self, path: PathBuf) {
        *self.failures.presence.lock().unwrap() = Some(path);
    }

    pub(super) fn pause_after_checkpoint_prepare_for_test(
        &self,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        self.install_test_pause(&self.failures.after_checkpoint_prepare)
    }

    pub(super) fn pause_after_checkpoint_final_check_for_test(
        &self,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        self.install_test_pause(&self.failures.after_checkpoint_final_check)
    }

    pub(super) fn pause_after_retirement_marker_for_test(
        &self,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        self.install_test_pause(&self.failures.after_retirement_marker)
    }

    pub(super) fn pause_before_transaction_journal_for_test(
        &self,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        self.install_test_pause(&self.failures.before_transaction_journal)
    }

    pub(super) fn pause_after_transaction_journal_for_test(
        &self,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        self.install_test_pause(&self.failures.after_transaction_journal)
    }

    pub(super) fn pause_after_eviction_reservation_for_test(
        &self,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        self.install_test_pause(&self.failures.after_eviction_reservation)
    }

    pub(super) fn install_test_pause(
        &self,
        slot: &Mutex<Option<TestPause>>,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (started_sender, started_receiver) = std::sync::mpsc::channel();
        let (release_sender, release_receiver) = std::sync::mpsc::channel();
        let mut slot = slot.lock().unwrap();
        assert!(slot.is_none(), "a recovery test pause is already installed");
        *slot = Some(TestPause {
            started: started_sender,
            release: Mutex::new(release_receiver),
        });
        (started_receiver, release_sender)
    }

    pub(super) fn pause_checkpoint_write_for_test(&self, slot: &Mutex<Option<TestPause>>) {
        let slot = slot.lock().unwrap();
        let Some(pause) = slot.as_ref() else {
            return;
        };
        pause.started.send(()).unwrap();
        pause.release.lock().unwrap().recv().unwrap();
    }

    pub(super) fn pause_once_for_test(&self, slot: &Mutex<Option<TestPause>>) {
        let Some(pause) = slot.lock().unwrap().take() else {
            return;
        };
        pause.started.send(()).unwrap();
        pause.release.lock().unwrap().recv().unwrap();
    }

    pub(super) fn retention_scan_count_for_test(&self) -> usize {
        self.failures.retention_scans.load(Ordering::SeqCst)
    }

    pub(super) fn retirement_marker_path_for_key(&self, key: &RecoveryKey) -> PathBuf {
        self.retirement_marker_path(std::slice::from_ref(key))
    }
}
