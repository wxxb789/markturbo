//! Execution-free trust: path gates, the manifest, one-use consent, and the
//! isolated scratch tree.

use std::fs;
use std::path::{Path, PathBuf};

use super::super::{AgentEditAction, AgentEditError, RunLimits, TrustedReleaseManifest};
#[cfg(any(windows, target_os = "linux"))]
use super::super::{AgentEditConsent, MANDATORY_FLAGS, PROVIDER_ID};
use super::{Stubs, request, short_limits};

fn executable(path: &Path, bytes: &[u8]) -> PathBuf {
    fs::write(path, bytes).expect("a probe file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("an executable bit");
    }
    path.to_path_buf()
}

#[test]
fn the_built_in_manifest_fails_closed_for_unlisted_and_tampered_digests() {
    let manifest = TrustedReleaseManifest::built_in();
    assert!(manifest.approved([0_u8; 32]).is_none());
    assert!(manifest.approved([0xff_u8; 32]).is_none());
    // Every approved entry must be bound to the built-in profile version and
    // must reject single-bit perturbations without trusting nearby digests.
    for entry in manifest.entries() {
        assert_eq!(entry.profile_version(), super::super::PROFILE_VERSION);
        assert_eq!(manifest.approved(entry.sha256()), Some(entry));
        for bit in [0_usize, 15, 31] {
            let mut tampered = entry.sha256();
            tampered[bit] ^= 0x01;
            assert!(manifest.approved(tampered).is_none());
        }
    }
    assert!(!manifest.entries().is_empty());
}

#[test]
fn shell_shims_and_interpreters_are_refused() {
    let directory = tempfile::tempdir().expect("a probe directory");
    let request = request(AgentEditAction::Tighten, false);
    for name in [
        "tool.cmd",
        "tool.bat",
        "run.ps1",
        "x.vbs",
        "x.js",
        "x.wsf",
        "cmd.exe",
        "powershell.exe",
        "pwsh",
        "sh",
        "bash",
        "wsl",
    ] {
        let path = executable(&directory.path().join(name), b"MZ");
        let runtime = super::test_support::runtime(path, Vec::new(), RunLimits::default());
        assert_eq!(
            runtime.prepare(&request, None).unwrap_err(),
            AgentEditError::ImageShellShim,
            "{name}"
        );
    }
}

#[test]
fn missing_relative_directory_and_link_paths_are_refused() {
    let directory = tempfile::tempdir().expect("a probe directory");
    let request = request(AgentEditAction::Tighten, false);
    let runtime_at =
        |path: PathBuf| super::test_support::runtime(path, Vec::new(), RunLimits::default());
    assert_eq!(
        runtime_at(PathBuf::from("pi"))
            .prepare(&request, None)
            .unwrap_err(),
        AgentEditError::ImagePathInvalid
    );
    assert_eq!(
        runtime_at(directory.path().join("absent"))
            .prepare(&request, None)
            .unwrap_err(),
        AgentEditError::ImagePathInvalid
    );
    assert_eq!(
        runtime_at(directory.path().to_path_buf())
            .prepare(&request, None)
            .unwrap_err(),
        AgentEditError::ImagePathInvalid
    );
    #[cfg(unix)]
    {
        let plain = directory.path().join("plain");
        fs::write(&plain, b"not executable").expect("a plain file");
        assert_eq!(
            runtime_at(plain).prepare(&request, None).unwrap_err(),
            AgentEditError::ImagePathInvalid
        );
        std::os::unix::fs::symlink(directory.path(), directory.path().join("target"))
            .expect("link");
        let link = directory.path().join("pi");
        std::os::unix::fs::symlink(directory.path().join("plain"), &link).expect("link");
        assert_eq!(
            runtime_at(link).prepare(&request, None).unwrap_err(),
            AgentEditError::ImagePathInvalid
        );
    }
}

#[test]
fn a_workspace_planted_image_is_refused() {
    let mut stubs = Stubs::new();
    let candidate = stubs.mode("echo");
    let runtime = stubs.runtime(candidate, short_limits());
    let request = request(AgentEditAction::Tighten, false);
    let workspace = stubs.directory.path();
    assert_eq!(
        runtime.prepare(&request, Some(workspace)).unwrap_err(),
        AgentEditError::ImageInsideWorkspace
    );
    assert!(
        !stubs.any_spawned(),
        "verification never runs the candidate"
    );
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn unapproved_and_tampered_images_are_refused_without_spawning() {
    let mut stubs = Stubs::new();
    let candidate = stubs.mode("echo");
    let request = request(AgentEditAction::Tighten, false);
    let untrusted = super::test_support::runtime(candidate.clone(), Vec::new(), short_limits());
    assert_eq!(
        untrusted.prepare(&request, None).unwrap_err(),
        AgentEditError::ImageNotApproved
    );
    assert!(!stubs.any_spawned());

    let trusted = stubs.runtime(candidate.clone(), short_limits());
    fs::write(&candidate, b"tampered").expect("the copy is replaced");
    assert_eq!(
        trusted.prepare(&request, None).unwrap_err(),
        AgentEditError::ImageNotApproved
    );
    assert!(!stubs.any_spawned());
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn an_approved_image_discloses_its_identity_argv_and_bytes() {
    let mut stubs = Stubs::new();
    let candidate = stubs.mode("echo");
    let trusted = stubs.images.last().copied().expect("one trusted copy");
    let runtime = stubs.runtime(candidate.clone(), short_limits());
    let request = super::context_request();
    let prepared = runtime.prepare(&request, None).expect("a prepared run");
    let disclosure = prepared.disclosure();
    assert_eq!(disclosure.image().sha256(), trusted.sha256());
    assert_eq!(
        disclosure.image().digest_hex(),
        crate::hex::encode(&trusted.sha256())
    );
    assert_eq!(
        fs::canonicalize(disclosure.image().path()).expect("canonical"),
        fs::canonicalize(&candidate).expect("canonical")
    );
    assert_eq!(disclosure.image().profile(), "pi");
    assert_eq!(disclosure.image().profile_version(), "1.10.0");
    assert_eq!(disclosure.selection_bytes(), request.selection_bytes());
    assert_eq!(disclosure.context_bytes(), request.context_bytes());
    assert!(disclosure.context_bytes() > 0);

    let argv = disclosure.argv();
    for flag in MANDATORY_FLAGS {
        assert!(
            argv.iter().any(|token| token == flag),
            "{flag} is mandatory"
        );
    }
    assert_eq!(
        argv.windows(2)
            .find(|pair| pair[0] == "--mode")
            .map(|pair| pair[1].as_str()),
        Some("json")
    );
    assert_eq!(
        argv.windows(2)
            .find(|pair| pair[0] == "--agent-dir")
            .map(|pair| pair[1].as_str()),
        Some(prepared.agent_dir().to_string_lossy().as_ref())
    );
    assert_eq!(
        argv.windows(2)
            .find(|pair| pair[0] == "--provider")
            .map(|pair| pair[1].as_str()),
        Some(PROVIDER_ID)
    );
    assert!(
        !argv.iter().any(|token| token.contains("alpha")),
        "the selection never travels in argv"
    );
    assert_ne!(
        fs::canonicalize(prepared.work_dir()).expect("work"),
        fs::canonicalize(stubs.directory.path()).expect("stub root")
    );
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn one_consent_authorizes_exactly_one_run() {
    let mut stubs = Stubs::new();
    let (runtime, _candidate) = stubs.runtime_for("echo");
    let request = request(AgentEditAction::Tighten, false);
    let prepared = runtime.prepare(&request, None).expect("a prepared run");
    let mut consent = AgentEditConsent::new();
    assert!(!consent.is_spent());
    let authorization = prepared.authorize(&mut consent).expect("first use");
    assert!(consent.is_spent());
    assert_eq!(
        prepared.authorize(&mut consent).unwrap_err(),
        AgentEditError::ConsentAlreadyUsed
    );
    assert!(!authorization.binding().iter().all(|byte| *byte == 0));
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn the_scratch_tree_is_isolated_and_has_no_command_hooks() {
    let mut stubs = Stubs::new();
    let (runtime, _candidate) = stubs.runtime_for("echo");
    let request = request(AgentEditAction::Translate, true);
    let prepared = runtime.prepare(&request, None).expect("a prepared run");
    let agent_dir = prepared.agent_dir().to_path_buf();
    let work = prepared.work_dir().to_path_buf();
    let root = agent_dir.parent().expect("scratch root").to_path_buf();
    assert!(work.is_dir() && agent_dir.is_dir());
    assert_eq!(fs::read_dir(&work).expect("work lists").count(), 0);
    assert_eq!(
        fs::read_dir(&agent_dir).expect("agent dir lists").count(),
        1,
        "only models.json"
    );
    let models = fs::read_to_string(agent_dir.join("models.json")).expect("models.json");
    let value: serde_json::Value = serde_json::from_str(&models).expect("models.json is JSON");
    let provider = &value["providers"][PROVIDER_ID];
    assert_eq!(provider["apiKey"], "$MARKTURBO_AGENT_EDIT_KEY");
    assert_eq!(provider["api"], "openai-completions");
    assert_eq!(provider["models"][0]["id"], "inline-edit-stub");
    assert!(!models.contains("!command") && !models.contains("\"command\""));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(agent_dir.join("models.json"))
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let home = prepared.work_dir().parent().expect("root").join("home");
    assert_eq!(fs::read_dir(&home).expect("home lists").count(), 0);

    drop(prepared);
    assert!(!root.exists(), "the scratch tree is deleted with the run");
}
