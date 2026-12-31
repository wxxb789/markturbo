use std::{
    cell::{Cell, RefCell},
    pin::pin,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    task::Poll,
    time::Duration,
};

use mt_core::companion_font::{CompanionFont, DownloadControl, DownloadError};
use nsh_core::element::{register_font, spawn};
use nsh_core::prelude::{Owner, Signal, blocking, signal, timer};

/// The companion CJK face as the settings page shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanionStatus {
    /// No usable file on this device.
    Absent,
    /// Being downloaded: the bytes received so far.
    Downloading(u64),
    /// Checking a stored file or registering the verified face.
    Applying,
    /// Verified and registered: Chinese text is set in it.
    Installed,
    /// Deleting the stored file.
    Removing,
    /// Removed this session. nsh 0.12.0 cannot unregister a face, so the
    /// registered one stays until the app restarts.
    Removed,
    /// The last operation failed.
    Failed(CompanionFailure),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompanionAction {
    Download,
    Retry,
    Cancel,
    Remove,
}

/// Why an operation on the companion failed, as the page names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanionFailure {
    Network,
    Verification,
    Disk,
    Registration,
    Removal,
}

const PROGRESS_TICK: Duration = Duration::from_millis(crate::ui::motion::PROGRESS_TICK_MS);

struct RunningDownload {
    control: Arc<DownloadControl>,
}

/// The companion CJK face of one window: its file and its status. Every
/// change to [`Companion::status`] is made on the engine thread, by the tasks
/// below, after the blocking work they await.
#[derive(Clone)]
pub struct Companion {
    pub status: Signal<CompanionStatus>,
    on_disk: Signal<bool>,
    /// `None` without a data directory: a download then fails as a disk one.
    font: Option<CompanionFont>,
    running_download: Rc<RefCell<Option<RunningDownload>>>,
    /// Bumped by download, cancel and remove so stale tasks cannot write status.
    generation: Rc<Cell<u64>>,
    /// Registration survives removal and later failures until the app exits.
    applied: Rc<Cell<bool>>,
    owner: Owner,
}

impl Companion {
    /// The companion in this user's data directory, not yet verified. Call
    /// it under the owner the tasks should live with (the app state's).
    pub fn new() -> Self {
        Self::with_font(companion_font())
    }

    fn with_font(font: Option<CompanionFont>) -> Self {
        Self {
            status: signal(CompanionStatus::Absent),
            on_disk: signal(false),
            font,
            running_download: Rc::default(),
            generation: Rc::default(),
            applied: Rc::default(),
            owner: Owner::current(),
        }
    }

    /// The bytes the download must receive (the progress total).
    pub fn size(&self) -> u64 {
        self.font
            .as_ref()
            .map_or(mt_core::companion_font::SIZE, CompanionFont::size)
    }

    /// At startup or after cancel: read and verify the stored copy on a
    /// blocking thread, then register it. Never touches the network.
    pub fn restore(&self) {
        let Some(font) = self.font.clone() else {
            return;
        };
        self.status.set(CompanionStatus::Applying);
        let this = self.clone();
        self.run(async move {
            let outcome = blocking(move || {
                if font.cleanup_stale_parts().is_err() {
                    log::warn!("fonts: stale companion downloads could not be cleaned up");
                }
                let loaded = font.load();
                let on_disk = match &loaded {
                    Ok(bytes) => bytes.is_some(),
                    Err(_) => font.path().try_exists().unwrap_or(true),
                };
                (loaded, on_disk)
            })
            .await;
            let status = match outcome {
                Ok((loaded, on_disk)) => {
                    this.on_disk.set(on_disk);
                    match loaded {
                        Ok(Some(bytes)) => this.apply(bytes).await,
                        Ok(None) if this.applied.get() => CompanionStatus::Removed,
                        Ok(None) => CompanionStatus::Absent,
                        Err(_) if !on_disk => {
                            log::warn!("fonts: the companion could not be read");
                            CompanionStatus::Failed(CompanionFailure::Disk)
                        }
                        Err(_) => {
                            log::warn!("fonts: the stored companion could not be read or removed");
                            CompanionStatus::Failed(CompanionFailure::Removal)
                        }
                    }
                }
                Err(_) => {
                    log::warn!("fonts: the companion could not be read");
                    CompanionStatus::Absent
                }
            };
            this.status.set(status);
        });
    }

    async fn apply(&self, bytes: Vec<u8>) -> CompanionStatus {
        self.status.set(CompanionStatus::Applying);
        match register_companion(bytes).await {
            Ok(()) => {
                self.applied.set(true);
                CompanionStatus::Installed
            }
            Err(failure) => CompanionStatus::Failed(failure),
        }
    }

    /// Downloads, verifies, installs and registers the font: only ever on
    /// the person's press.
    pub fn download(&self) {
        self.download_with(fetch);
    }

    fn download_with(
        &self,
        fetch: impl FnOnce(
            &CompanionFont,
            &dyn Fn(u64),
            &DownloadControl,
        ) -> Result<Vec<u8>, DownloadError>
        + Send
        + 'static,
    ) {
        if !matches!(
            self.action(),
            Some(CompanionAction::Download | CompanionAction::Retry)
        ) {
            return;
        }
        let previous_status = self.status.get();
        let Some(font) = self.font.clone() else {
            self.status
                .set(CompanionStatus::Failed(CompanionFailure::Disk));
            return;
        };
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let control = Arc::new(DownloadControl::default());
        *self.running_download.borrow_mut() = Some(RunningDownload {
            control: control.clone(),
        });
        let received = Arc::new(AtomicU64::new(0));
        let worker_control = control.clone();
        self.status.set(CompanionStatus::Downloading(0));
        let this = self.clone();
        self.run(async move {
            let heard = received.clone();
            let mut job = pin!(blocking(move || {
                let result = fetch(
                    &font,
                    &|bytes| heard.store(bytes, Ordering::Relaxed),
                    &worker_control,
                );
                let on_disk = result.is_ok() || font.path().try_exists().unwrap_or(true);
                (result, on_disk)
            }));
            // The job's end wakes this task itself; the timer only paces the
            // progress line, so a paused clock cannot hold the result back.
            let outcome = loop {
                let mut tick = pin!(timer(PROGRESS_TICK));
                let finished = std::future::poll_fn(|context| match job.as_mut().poll(context) {
                    Poll::Ready(outcome) => Poll::Ready(Some(outcome)),
                    Poll::Pending => tick.as_mut().poll(context).map(|_| None),
                })
                .await;
                if this.generation.get() != generation {
                    return;
                }
                match finished {
                    Some(outcome) => break outcome,
                    None => this.status.set(if control.is_committing() {
                        CompanionStatus::Applying
                    } else {
                        CompanionStatus::Downloading(received.load(Ordering::Relaxed))
                    }),
                }
            };
            let status = match outcome {
                Ok((result, on_disk)) => {
                    this.on_disk.set(on_disk);
                    match result {
                        Ok(bytes) => this.apply(bytes).await,
                        Err(DownloadError::Cancelled) => previous_status,
                        Err(DownloadError::Verification) => {
                            CompanionStatus::Failed(CompanionFailure::Verification)
                        }
                        Err(DownloadError::Disk) => CompanionStatus::Failed(CompanionFailure::Disk),
                        Err(DownloadError::Removal) => {
                            CompanionStatus::Failed(CompanionFailure::Removal)
                        }
                        Err(DownloadError::Network) => {
                            CompanionStatus::Failed(CompanionFailure::Network)
                        }
                    }
                }
                Err(_) => CompanionStatus::Failed(CompanionFailure::Network),
            };
            if this.generation.get() == generation {
                this.running_download.borrow_mut().take();
                this.status.set(status);
            }
        });
    }

    /// Stops the running download and checks what is already on disk.
    pub fn cancel(&self) {
        let mut running = self.running_download.borrow_mut();
        let Some(download) = running.as_ref() else {
            return;
        };
        if download.control.cancel() {
            running.take();
            drop(running);
            self.generation.set(self.generation.get() + 1);
            self.restore();
        } else if download.control.is_committing() {
            drop(running);
            self.status.set(CompanionStatus::Applying);
        }
    }

    pub(crate) fn action(&self) -> Option<CompanionAction> {
        match (self.status.get(), self.on_disk.get()) {
            (CompanionStatus::Downloading(_), _) => Some(CompanionAction::Cancel),
            (CompanionStatus::Applying | CompanionStatus::Removing, _) => None,
            (CompanionStatus::Failed(_), _) => Some(CompanionAction::Retry),
            (_, true) => Some(CompanionAction::Remove),
            (_, false) => Some(CompanionAction::Download),
        }
    }

    pub(crate) fn offers(&self, action: CompanionAction) -> bool {
        let status = self.status.get();
        let busy = matches!(
            status,
            CompanionStatus::Downloading(_) | CompanionStatus::Applying | CompanionStatus::Removing
        );
        match action {
            CompanionAction::Download => {
                !busy && !matches!(status, CompanionStatus::Failed(_)) && !self.on_disk.get()
            }
            CompanionAction::Retry => matches!(status, CompanionStatus::Failed(_)),
            CompanionAction::Cancel => matches!(status, CompanionStatus::Downloading(_)),
            CompanionAction::Remove => self.on_disk.get() && !busy,
        }
    }

    /// Deletes the file. The registered face stays until the app restarts.
    pub fn remove(&self) {
        if !self.offers(CompanionAction::Remove) {
            return;
        }
        let Some(font) = self.font.clone() else {
            return;
        };
        self.generation.set(self.generation.get() + 1);
        self.status.set(CompanionStatus::Removing);
        let this = self.clone();
        self.run(async move {
            let removed = blocking(move || {
                let result = font.remove();
                (
                    result.is_ok(),
                    result.is_err() && font.path().try_exists().unwrap_or(true),
                )
            })
            .await;
            let status = match removed {
                Ok((true, _)) if this.applied.get() => CompanionStatus::Removed,
                Ok((true, _)) => CompanionStatus::Absent,
                _ => {
                    log::warn!("fonts: the companion could not be removed");
                    CompanionStatus::Failed(CompanionFailure::Removal)
                }
            };
            if let Ok((_, on_disk)) = removed {
                this.on_disk.set(on_disk);
            }
            this.status.set(status);
        });
    }

    /// Runs `future` with the state's lifetime, not a press handler's.
    fn run(&self, future: impl Future<Output = ()> + 'static) {
        self.owner.run(|| {
            spawn(future);
        });
    }
}

impl Default for Companion {
    fn default() -> Self {
        Self::new()
    }
}

/// Downloads the companion into place ([`CompanionFont::download`]).
#[cfg(feature = "model-transport")]
fn fetch(
    font: &CompanionFont,
    progress: &dyn Fn(u64),
    control: &DownloadControl,
) -> Result<Vec<u8>, DownloadError> {
    font.download(progress, control)
}

/// A build without the transport has no way to fetch it.
#[cfg(not(feature = "model-transport"))]
fn fetch(
    _: &CompanionFont,
    _: &dyn Fn(u64),
    _: &DownloadControl,
) -> Result<Vec<u8>, DownloadError> {
    Err(DownloadError::Network)
}

/// Registers the companion's verified bytes.
async fn register_companion(bytes: Vec<u8>) -> Result<(), CompanionFailure> {
    match register_font(bytes).await {
        Ok(family) => {
            log::debug!("fonts: registered the companion as {family}");
            Ok(())
        }
        Err(why) => {
            log::warn!("fonts: the companion is no font: {why}");
            Err(CompanionFailure::Registration)
        }
    }
}

/// The companion in this user's data directory; a test build has none.
fn companion_font() -> Option<CompanionFont> {
    if cfg!(any(test, feature = "test-vault")) {
        None
    } else {
        CompanionFont::locate()
    }
}
