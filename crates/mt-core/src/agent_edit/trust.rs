//! Execution-free image trust, the built-in release manifest, and the one-use
//! authorization that binds consent to an exact run.
//!
//! No candidate is ever executed to discover what it is. A candidate is
//! canonicalized, refused if it is a shell shim or lives inside the opened
//! workspace, opened with the platform's no-follow primitive, and hashed from
//! that open handle. Only a digest listed in the built-in manifest may run.
//! Install locations are discovery hints, never a trust boundary.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use sha2::{Digest as _, Sha256};

use super::AgentEditError;
use super::execute::RunLimits;
use super::launch::FrozenImage;
use super::profile::{
    AgentEditProvider, MANDATORY_FLAGS, PROFILE_NAME, PROFILE_VERSION, PiProfile,
};
use super::request::AgentEditRequest;
use super::scratch::ScratchDirs;
use super::wire::AgentEditReplacement;

/// Every built-in image the product ships.
///
/// The manifest must never be filled from an unverified local install or a
/// guessed hash: every entry must cite both its verified upstream release
/// artifact (URL + published checksum/signature check) and a recorded
/// real-image conformance run against that exact digest. Unlisted digests fail
/// closed as [`ImageNotApproved`] rather than trusting a version range or an
/// unverified install.
///
/// Verified images:
/// - `pi v1.10.0` (Windows x64): SHA-256
///   `84d431913f858e8493d77455da540ab5dda8a95b27e1db65cf8cf28b6b64b35c`,
///   extracted from the official upstream GitHub release archive
///   `https://github.com/earendil-works/pi/releases/download/v1.10.0/pi-windows-x64.zip`
///   (archive SHA-256
///   `ebfb395df6253aebf410f1efb27c8bc763d126b525f6a6b0adef6b952e5761cb`,
///   verified against upstream `SHA256SUMS` at
///   `https://github.com/earendil-works/pi/releases/download/v1.10.0/SHA256SUMS`;
///   upstream does not Authenticode-sign `pi.exe`). Conformance verified on
///   2026-12-16 via `crates/mt-core/tests/agent_edit_conformance.rs` and
///   recorded in `docs/goal-29-live-desktop-e2e.md` (exact Goal 28 argv,
///   planted `~/.pi/agent/models.json` command hook & context-file isolation,
///   lossless whitespace JSON stdin envelope, and JSONL `message_end` /
///   `agent_settled` across `openai-completions`, `openai-responses`, and
///   `anthropic-messages` for both `stop` and `length`).
///
/// [`ImageNotApproved`]: AgentEditError::ImageNotApproved
const BUILT_IN_IMAGES: &[TrustedImage] = &[
    // Upstream release: earendil-works/pi v1.10.0 pi-windows-x64.zip -> pi.exe
    TrustedImage::new([
        0x84, 0xd4, 0x31, 0x91, 0x3f, 0x85, 0x8e, 0x84, 0x93, 0xd7, 0x74, 0x55, 0xda, 0x54, 0x0a,
        0xb5, 0xdd, 0xa8, 0xa9, 0x5b, 0x27, 0xe1, 0xdb, 0x65, 0xcf, 0x8c, 0xf2, 0x8b, 0x6b, 0x64,
        0xb3, 0x5c,
    ]),
];

/// Shell shims that are never a coding agent, whatever they are named.
const SHELL_EXTENSIONS: [&str; 6] = ["cmd", "bat", "ps1", "vbs", "js", "wsf"];
/// Shell interpreters refused by exact name (case-insensitive).
const SHELL_NAMES: [&str; 13] = [
    "cmd",
    "cmd.exe",
    "powershell",
    "powershell.exe",
    "pwsh",
    "pwsh.exe",
    "sh",
    "bash",
    "zsh",
    "fish",
    "dash",
    "wsl",
    "wsl.exe",
];

/// One conformance-verified image digest and the profile version it was
/// verified against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrustedImage {
    sha256: [u8; 32],
    profile_version: &'static str,
}

impl TrustedImage {
    /// A manifest entry for `sha256` verified against the built-in profile.
    pub const fn new(sha256: [u8; 32]) -> Self {
        Self {
            sha256,
            profile_version: PROFILE_VERSION,
        }
    }

    pub const fn sha256(&self) -> [u8; 32] {
        self.sha256
    }

    pub const fn profile_version(&self) -> &'static str {
        self.profile_version
    }
}

/// The built-in trusted release manifest.
#[derive(Debug, Clone, Default)]
pub struct TrustedReleaseManifest {
    images: Vec<TrustedImage>,
}

impl TrustedReleaseManifest {
    /// The manifest compiled into the product.
    pub fn built_in() -> Self {
        Self {
            images: BUILT_IN_IMAGES.to_vec(),
        }
    }

    /// The approved entry for `sha256`, bound to the built-in profile version.
    pub fn approved(&self, sha256: [u8; 32]) -> Option<&TrustedImage> {
        self.images
            .iter()
            .find(|image| image.sha256 == sha256 && image.profile_version == PROFILE_VERSION)
    }

    /// Every conformance-verified image entry in this manifest.
    pub fn entries(&self) -> &[TrustedImage] {
        &self.images
    }
}

/// The identity a consent card discloses and an authorization binds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEditImageIdentity {
    path: PathBuf,
    digest_hex: String,
    sha256: [u8; 32],
}

impl AgentEditImageIdentity {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Lowercase hexadecimal SHA-256 of the verified image.
    pub fn digest_hex(&self) -> &str {
        &self.digest_hex
    }

    pub const fn sha256(&self) -> [u8; 32] {
        self.sha256
    }

    pub const fn profile(&self) -> &'static str {
        PROFILE_NAME
    }

    pub const fn profile_version(&self) -> &'static str {
        PROFILE_VERSION
    }
}

/// What the consent card discloses for one prepared run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEditDisclosure {
    identity: AgentEditImageIdentity,
    argv: Vec<String>,
    model: String,
    endpoint: String,
    selection_bytes: u64,
    context_bytes: u64,
}

impl AgentEditDisclosure {
    pub fn image(&self) -> &AgentEditImageIdentity {
        &self.identity
    }

    /// The exact argument list the authorized run will receive.
    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    /// The configured model id the run asks `pi` for.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// The configured provider base URL the run talks to.
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// The mandatory read-only flags, for the card's disclosure rows.
    pub fn mandatory_flags(&self) -> &'static [&'static str] {
        &MANDATORY_FLAGS
    }

    pub const fn selection_bytes(&self) -> u64 {
        self.selection_bytes
    }

    pub const fn context_bytes(&self) -> u64 {
        self.context_bytes
    }
}

/// One-use consent for exactly one prepared inline agent edit.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AgentEditConsent {
    spent: bool,
}

impl AgentEditConsent {
    pub const fn new() -> Self {
        Self { spent: false }
    }

    pub const fn is_spent(self) -> bool {
        self.spent
    }

    fn spend(&mut self) -> Result<(), AgentEditError> {
        if self.spent {
            return Err(AgentEditError::ConsentAlreadyUsed);
        }
        self.spent = true;
        Ok(())
    }
}

/// Proof that one consent authorized one exact prepared run. Its fields are
/// private: only [`PreparedAgentEdit::authorize`] produces one.
#[derive(Debug)]
pub struct AgentEditAuthorization {
    binding: [u8; 32],
}

impl AgentEditAuthorization {
    #[cfg(any(test, feature = "test-support"))]
    pub fn binding(&self) -> [u8; 32] {
        self.binding
    }
}

/// A verified request, image and argv, waiting for consent.
pub struct PreparedAgentEdit {
    request: AgentEditRequest,
    identity: AgentEditImageIdentity,
    image: FrozenImage,
    argv: Vec<String>,
    model: String,
    endpoint: String,
    environment: Vec<(String, String)>,
    scratch: ScratchDirs,
    limits: RunLimits,
    binding: [u8; 32],
}

impl std::fmt::Debug for PreparedAgentEdit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PreparedAgentEdit")
            .field("identity", &self.identity)
            .field("selection_bytes", &self.request.selection_bytes())
            .field("context_bytes", &self.request.context_bytes())
            .finish_non_exhaustive()
    }
}

impl PreparedAgentEdit {
    /// What the consent card shows: verified path and digest, the exact argv,
    /// and the byte counts that would leave the device.
    pub fn disclosure(&self) -> AgentEditDisclosure {
        AgentEditDisclosure {
            identity: self.identity.clone(),
            argv: self.argv.clone(),
            model: self.model.clone(),
            endpoint: self.endpoint.clone(),
            selection_bytes: self.request.selection_bytes(),
            context_bytes: self.request.context_bytes(),
        }
    }

    /// Spend one consent on this exact run. A second call with the same
    /// consent fails; a consent is never reusable across runs.
    pub fn authorize(
        &self,
        consent: &mut AgentEditConsent,
    ) -> Result<AgentEditAuthorization, AgentEditError> {
        consent.spend()?;
        Ok(AgentEditAuthorization {
            binding: self.binding,
        })
    }

    /// Run the contained adapter. Consumes the preparation: the scratch tree
    /// and the verified image handles are released when it returns.
    pub fn execute(
        self,
        authorization: AgentEditAuthorization,
        cancelled: &AtomicBool,
    ) -> Result<AgentEditReplacement, AgentEditError> {
        if authorization.binding != self.binding {
            return Err(AgentEditError::AuthorizationMismatch);
        }
        super::execute::run(self, cancelled)
    }

    pub fn request(&self) -> &AgentEditRequest {
        &self.request
    }

    /// The exact argv the authorized run receives (without the program).
    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    pub fn work_dir(&self) -> &Path {
        self.scratch.work()
    }

    pub fn agent_dir(&self) -> &Path {
        self.scratch.agent_dir()
    }

    pub fn limits(&self) -> RunLimits {
        self.limits
    }

    pub(super) fn image(&self) -> &FrozenImage {
        &self.image
    }

    pub(super) fn environment(&self) -> &[(String, String)] {
        &self.environment
    }
}

/// The built-in adapter runtime: one provider configuration, the built-in
/// manifest, and the discovery hints.
#[derive(Clone)]
pub struct AgentEditRuntime {
    provider: AgentEditProvider,
    limits: RunLimits,
    manifest: TrustedReleaseManifest,
    candidate: Option<PathBuf>,
}

impl std::fmt::Debug for AgentEditRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AgentEditRuntime")
            .field("provider", &self.provider)
            .field("limits", &self.limits)
            .field("manifest", &self.manifest)
            .field("candidate", &self.candidate)
            .finish()
    }
}

impl AgentEditRuntime {
    /// The shipped runtime: built-in manifest and discovery, default limits.
    pub fn new(provider: AgentEditProvider) -> Self {
        Self {
            provider,
            limits: RunLimits::default(),
            manifest: TrustedReleaseManifest::built_in(),
            candidate: None,
        }
    }

    pub fn with_limits(mut self, limits: RunLimits) -> Self {
        self.limits = limits;
        self
    }

    /// A runtime with a test-only manifest and a fixed candidate: the
    /// deterministic compiled stubs of the headless suites. Never reachable
    /// from a shipped build.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_tests(
        provider: AgentEditProvider,
        limits: RunLimits,
        candidate: PathBuf,
        images: Vec<TrustedImage>,
    ) -> Self {
        Self {
            provider,
            limits,
            manifest: TrustedReleaseManifest { images },
            candidate: Some(candidate),
        }
    }

    /// Verify, isolate and freeze everything one invocation needs. Runs no
    /// process.
    pub fn prepare(
        &self,
        request: &AgentEditRequest,
        workspace: Option<&Path>,
    ) -> Result<PreparedAgentEdit, AgentEditError> {
        let mut candidates: Vec<PathBuf> = match &self.candidate {
            Some(candidate) => vec![candidate.clone()],
            None => discover_candidates(),
        };
        if candidates.is_empty() {
            return Err(AgentEditError::ImageNotDiscoverable);
        }
        candidates.dedup();
        let mut refusal = AgentEditError::ImageNotDiscoverable;
        let mut verified = None;
        for candidate in candidates {
            let outcome = verify_candidate(&candidate, workspace)
                .and_then(|path| FrozenImage::open(&path))
                .and_then(|image| {
                    verify_candidate(image.canonical(), workspace)?;
                    Ok(image)
                });
            match outcome {
                Ok(image) => match self.manifest.approved(image.digest()) {
                    Some(approved) => {
                        verified = Some((image, *approved));
                        break;
                    }
                    None => refusal = AgentEditError::ImageNotApproved,
                },
                Err(error) => refusal = error,
            }
        }
        let Some((image, approved)) = verified else {
            return Err(refusal);
        };
        let identity = AgentEditImageIdentity {
            path: image.canonical().to_path_buf(),
            digest_hex: crate::hex::encode(&image.digest()),
            sha256: image.digest(),
        };
        let scratch = ScratchDirs::create(&self.provider.models_json())?;
        let profile = PiProfile;
        let argv = profile.argv(scratch.agent_dir(), &self.provider);
        profile.verify_argv(&argv, scratch.agent_dir(), self.provider.model())?;
        let environment = profile.environment(
            scratch.agent_dir(),
            scratch.home(),
            scratch.temp(),
            &self.provider,
        )?;
        let binding = bind(request, &identity, &argv, &self.provider, &approved);
        Ok(PreparedAgentEdit {
            request: request.clone(),
            identity,
            image,
            argv,
            model: self.provider.model().to_owned(),
            endpoint: self.provider.base_url().to_owned(),
            environment,
            scratch,
            limits: self.limits,
            binding,
        })
    }
}

/// Hash everything the authorization is bound to, with length-prefixed
/// fields so no two different runs share a digest.
fn bind(
    request: &AgentEditRequest,
    identity: &AgentEditImageIdentity,
    argv: &[String],
    provider: &AgentEditProvider,
    approved: &TrustedImage,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    field(&mut hasher, b"markturbo.agent-edit.binding.v1");
    let snapshot = request.snapshot();
    field(&mut hasher, &snapshot.revision.to_le_bytes());
    field(&mut hasher, &snapshot.source_generation.to_le_bytes());
    field(&mut hasher, &request.source_len().to_le_bytes());
    field(&mut hasher, &request.range().start.to_le_bytes());
    field(&mut hasher, &request.range().end.to_le_bytes());
    field(&mut hasher, request.action().id().as_bytes());
    field(&mut hasher, request.instruction().as_bytes());
    field(&mut hasher, request.selection().as_bytes());
    match request.context() {
        Some(context) => {
            field(&mut hasher, b"context");
            field(&mut hasher, context.as_bytes());
        }
        None => field(&mut hasher, b"no-context"),
    }
    field(&mut hasher, identity.sha256.as_slice());
    field(&mut hasher, approved.profile_version.as_bytes());
    field(&mut hasher, provider.api().id().as_bytes());
    field(&mut hasher, provider.base_url().as_bytes());
    field(&mut hasher, provider.model().as_bytes());
    for token in argv {
        field(&mut hasher, token.as_bytes());
    }
    hasher.finalize().into()
}

fn field(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

/// Canonicalize a candidate and apply the path-only gates: absolute, regular,
/// not a shell shim, outside the workspace, executable.
fn verify_candidate(path: &Path, workspace: Option<&Path>) -> Result<PathBuf, AgentEditError> {
    if !path.is_absolute() {
        return Err(AgentEditError::ImagePathInvalid);
    }
    let link = std::fs::symlink_metadata(path).map_err(|_| AgentEditError::ImagePathInvalid)?;
    if link.file_type().is_symlink() {
        return Err(AgentEditError::ImagePathInvalid);
    }
    let metadata = std::fs::metadata(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::PermissionDenied => AgentEditError::ImageAccessDenied,
        _ => AgentEditError::ImagePathInvalid,
    })?;
    if !metadata.is_file() {
        return Err(AgentEditError::ImagePathInvalid);
    }
    refuse_shell(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(AgentEditError::ImagePathInvalid);
        }
    }
    let canonical = std::fs::canonicalize(path).map_err(|_| AgentEditError::ImageAccessDenied)?;
    refuse_shell(&canonical)?;
    if let Some(workspace) = workspace {
        let Ok(workspace) = std::fs::canonicalize(workspace) else {
            return Err(AgentEditError::ImageInsideWorkspace);
        };
        if path_within(&canonical, &workspace) {
            return Err(AgentEditError::ImageInsideWorkspace);
        }
    }
    Ok(canonical)
}

fn refuse_shell(path: &Path) -> Result<(), AgentEditError> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if SHELL_NAMES.contains(&name.as_str()) {
        return Err(AgentEditError::ImageShellShim);
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if SHELL_EXTENSIONS.contains(&extension.as_str()) {
        return Err(AgentEditError::ImageShellShim);
    }
    Ok(())
}

fn path_within(candidate: &Path, root: &Path) -> bool {
    let candidate = comparison_path(candidate);
    let root = comparison_path(root);
    let root = root.trim_end_matches(std::path::MAIN_SEPARATOR);
    candidate == root
        || candidate
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with(std::path::MAIN_SEPARATOR))
}

fn comparison_path(path: &Path) -> String {
    let path = crate::workspace::comparison_path(&crate::workspace::long_path(path));
    #[cfg(windows)]
    {
        path.to_string_lossy().replace('/', "\\").to_lowercase()
    }
    #[cfg(not(windows))]
    {
        path.to_string_lossy().into_owned()
    }
}

/// Known install locations, in order: discovery hints only, never trust.
fn discover_candidates() -> Vec<PathBuf> {
    let mut hints = Vec::new();
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            hints.push(PathBuf::from(&local).join("mise/installs/pi/latest/pi.exe"));
            hints.push(
                PathBuf::from(&local)
                    .join("mise/installs/pi")
                    .join(PROFILE_VERSION)
                    .join("pi.exe"),
            );
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            hints.push(PathBuf::from(&profile).join(".local/bin/pi.exe"));
        }
        if let Some(programs) = std::env::var_os("ProgramFiles") {
            hints.push(PathBuf::from(programs).join("pi/pi.exe"));
        }
        for entry in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
            hints.push(entry.join("pi.exe"));
        }
    }
    #[cfg(unix)]
    {
        if let Some(home) = dirs::home_dir() {
            hints.push(home.join(".local/bin/pi"));
        }
        hints.push(PathBuf::from("/usr/local/bin/pi"));
        hints.push(PathBuf::from("/opt/homebrew/bin/pi"));
        hints.push(PathBuf::from("/usr/bin/pi"));
        for entry in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
            hints.push(entry.join("pi"));
        }
    }
    hints
        .into_iter()
        .filter(|hint| {
            hint.is_absolute()
                && std::fs::symlink_metadata(hint).is_ok()
                && std::fs::metadata(hint)
                    .map(|metadata| metadata.is_file())
                    .unwrap_or(false)
        })
        .collect()
}
