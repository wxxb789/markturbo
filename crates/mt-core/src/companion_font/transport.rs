//! Streaming download, cancellation/stall supervision, staged commit, and
//! rollback for the companion CJK font.

use std::fs;
use std::io::{self, Write as _};
use std::path::Path;
use std::time::Duration;

use sha2::{Digest as _, Sha256};

use super::{CompanionFont, DownloadControl, DownloadError, PARTIAL_PREFIX, PARTIAL_SUFFIX};

const STALL_LIMIT: Duration = Duration::from_secs(30);
/// How often a waiting download checks its cancel flag.
const CANCEL_TICK: Duration = Duration::from_millis(100);

impl CompanionFont {
    /// Downloads, verifies and installs the font, returning its read-back bytes.
    /// Blocking: run it off the UI thread. `progress` hears the bytes received so far (of
    /// [`Self::size`]); `control.cancel()` stops it before file commit begins.
    ///
    /// The body streams into a temporary file in the data directory and is
    /// abandoned as soon as it exceeds the pinned size; it is renamed into
    /// the fonts directory only after its size and digest match. Any failure,
    /// including a cancel, leaves no part and an existing installed copy intact.
    /// A failed read-back rolls back a new install, unless removal also fails.
    pub fn download(
        &self,
        progress: &dyn Fn(u64),
        control: &DownloadControl,
    ) -> Result<Vec<u8>, DownloadError> {
        self.download_with_hooks(progress, control, || {}, |_| {})
    }

    pub(super) fn download_with_hooks(
        &self,
        progress: &dyn Fn(u64),
        control: &DownloadControl,
        after_fetch: impl FnOnce(),
        after_commit: impl FnOnce(&Path),
    ) -> Result<Vec<u8>, DownloadError> {
        let runtime = crate::model::transport::runtime().map_err(|_| DownloadError::Network)?;
        fs::create_dir_all(&self.dir).map_err(|_| DownloadError::Disk)?;
        let lifecycle = self.lock_lifecycle().map_err(|_| DownloadError::Disk)?;
        let path = self.path();
        let mut part = crate::atomic_file::StagedFile::create_in(
            self.data_dir(),
            PARTIAL_PREFIX,
            PARTIAL_SUFFIX,
        )
        .map_err(|_| DownloadError::Disk)?;
        part.as_file().lock().map_err(|_| DownloadError::Disk)?;
        drop(lifecycle);
        let digest = runtime.block_on(self.fetch(part.as_file_mut(), progress, control))?;
        after_fetch();
        if digest != self.sha256 {
            return Err(DownloadError::Verification);
        }
        let _lock = self.lock_lifecycle().map_err(|_| DownloadError::Disk)?;
        part.as_file().sync_all().map_err(|_| DownloadError::Disk)?;
        control.begin_commit()?;
        // Keep any verified copy another process installed, including during this download.
        match self.read_verified(&path) {
            Ok(Some(bytes)) => return Ok(bytes),
            Ok(None) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(DownloadError::Disk),
        }
        part.persist(&path).map_err(|_| DownloadError::Disk)?;
        after_commit(&path);
        let failure = match self.read_verified(&path) {
            Ok(Some(bytes)) => return Ok(bytes),
            Ok(None) => DownloadError::Verification,
            Err(error) if error.kind() == io::ErrorKind::NotFound => DownloadError::Verification,
            Err(_) => DownloadError::Disk,
        };
        // Keep the lock through rollback so we only remove our own commit.
        self.remove_unlocked().map_err(|_| DownloadError::Removal)?;
        Err(failure)
    }

    /// Streams the response into `file`, returning the body's digest once
    /// exactly [`Self::size`] bytes arrived.
    async fn fetch(
        &self,
        file: &mut fs::File,
        progress: &dyn Fn(u64),
        control: &DownloadControl,
    ) -> Result<String, DownloadError> {
        let client = font_client_builder(&self.url)
            .connect_timeout(STALL_LIMIT)
            .build()
            .map_err(|_| DownloadError::Network)?;
        let mut response = until_cancelled(control, client.get(&self.url).send())
            .await?
            .map_err(|_| DownloadError::Network)?;
        if !response.status().is_success() {
            return Err(DownloadError::Network);
        }
        if response
            .content_length()
            .is_some_and(|length| length != self.size)
        {
            return Err(DownloadError::Verification);
        }
        let mut digest = Sha256::new();
        let mut received = 0_u64;
        while let Some(chunk) = until_cancelled(control, response.chunk())
            .await?
            .map_err(|_| DownloadError::Network)?
        {
            received += chunk.len() as u64;
            if received > self.size {
                return Err(DownloadError::Verification);
            }
            file.write_all(&chunk).map_err(|_| DownloadError::Disk)?;
            digest.update(&chunk);
            progress(received);
        }
        if received != self.size {
            return Err(DownloadError::Verification);
        }
        Ok(format!("{:x}", digest.finalize()))
    }
}

/// `future`'s output, unless `control` is cancelled first or it stalls past
/// [`STALL_LIMIT`].
async fn until_cancelled<F: std::future::Future>(
    control: &DownloadControl,
    future: F,
) -> Result<F::Output, DownloadError> {
    let mut future = std::pin::pin!(future);
    let mut waited = Duration::ZERO;
    loop {
        if control.is_cancelled() {
            return Err(DownloadError::Cancelled);
        }
        match tokio::time::timeout(CANCEL_TICK, future.as_mut()).await {
            Ok(output) => return Ok(output),
            Err(_) if waited >= STALL_LIMIT => return Err(DownloadError::Network),
            Err(_) => waited += CANCEL_TICK,
        }
    }
}

/// The system proxy for the pinned remote host; none for a loopback source,
/// as the model transport treats loopback endpoints.
fn proxy_policy(url: &str) -> crate::model::transport::ProxyPolicy {
    use crate::model::transport::ProxyPolicy;
    let loopback = url::Url::parse(url).is_ok_and(|url| match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        None => false,
    });
    if loopback {
        ProxyPolicy::Disabled
    } else {
        ProxyPolicy::System
    }
}

pub(super) fn font_client_builder(url: &str) -> reqwest::ClientBuilder {
    crate::model::transport::http_client_builder(proxy_policy(url)).retry(reqwest::retry::never())
}
