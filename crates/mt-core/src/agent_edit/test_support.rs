//! Deterministic compiled stubs for the inline agent-edit suites.
//!
//! The stub is compiled from [`STUB_SOURCE`] with the toolchain's own
//! `rustc`, then copied once per protocol mode; each copy's exact SHA-256 is
//! what a test-only manifest trusts. Nothing here is reachable from a shipped
//! build: the module exists only under `test` or the `test-support` feature.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use sha2::{Digest as _, Sha256};

use super::execute::RunLimits;
use super::profile::{AgentEditApi, AgentEditProvider};
use super::trust::{AgentEditRuntime, TrustedImage};

/// The stub program's source.
pub const STUB_SOURCE: &str = include_str!("tests/stub_source.rs");

static SHARED_STUB: LazyLock<(tempfile::TempDir, PathBuf)> = LazyLock::new(|| {
    let directory = tempfile::tempdir().expect("a shared stub directory");
    let compiled = compile_stub(directory.path()).expect("the stub compiles");
    (directory, compiled)
});

/// The stub compiled once per test process.
pub fn compiled_stub() -> &'static Path {
    &SHARED_STUB.1
}

/// Compile the stub into `directory` and return the image path.
pub fn compile_stub(directory: &Path) -> std::io::Result<PathBuf> {
    let source = directory.join("mt_inline_agent_stub.rs");
    std::fs::write(&source, STUB_SOURCE)?;
    let image = directory.join(stub_executable_name("stub"));
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc)
        .arg("--edition=2021")
        .arg("-O")
        .arg("--crate-name")
        .arg("mt_inline_agent_stub")
        .arg("-o")
        .arg(&image)
        .arg(&source)
        .output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "stub compilation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(image)
}

/// Copy the compiled stub to a mode-selecting file name.
pub fn stub_copy(directory: &Path, mode: &str) -> std::io::Result<PathBuf> {
    let copy = directory.join(stub_executable_name(&format!("stub-{mode}")));
    std::fs::copy(compiled_stub(), &copy)?;
    Ok(copy)
}

/// The platform file name a copy of the stub carries.
pub fn stub_executable_name(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_owned()
    }
}

/// A test manifest entry trusting exactly this file's bytes.
pub fn trusted_image(path: &Path) -> std::io::Result<TrustedImage> {
    let bytes = std::fs::read(path)?;
    Ok(TrustedImage::new(Sha256::digest(bytes).into()))
}

/// The provider configuration the stubs ignore but the profile still writes.
pub fn provider() -> AgentEditProvider {
    AgentEditProvider::new(
        AgentEditApi::OpenAiCompletions,
        "http://127.0.0.1:9/v1",
        "inline-edit-stub",
        "stub-key-not-a-secret",
    )
    .expect("the stub provider configuration is valid")
}

/// A runtime whose only trust source is the given test manifest.
pub fn runtime(
    candidate: PathBuf,
    images: Vec<TrustedImage>,
    limits: RunLimits,
) -> AgentEditRuntime {
    AgentEditRuntime::for_tests(provider(), limits, candidate, images)
}
