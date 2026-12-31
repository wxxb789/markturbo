use sha2::{Digest as _, Sha256};

use super::execute::RunLimits;
use super::profile::{AgentEditApi, AgentEditProvider};
use super::{
    AgentEditAction, AgentEditConsent, AgentEditError, AgentEditRequest, AgentEditRuntime,
    TrustedImage,
};
use crate::review::SourceSnapshot;

const SOURCE: &str = "Title\n\n  alpha\tbeta  \n\nEnding\n";

fn selection_bounds() -> (usize, usize) {
    let start = SOURCE.find("  alpha").expect("the selection starts");
    let end = SOURCE.find("\n\nEnding").expect("the paragraph ends") + 1;
    (start, end)
}

fn request(action: AgentEditAction, include_context: bool) -> AgentEditRequest {
    let (start, end) = selection_bounds();
    AgentEditRequest::new(
        SOURCE,
        SourceSnapshot::new(3, 0),
        start,
        end,
        action,
        "",
        include_context,
    )
    .expect("the probe selection is a strict proper range")
}

#[test]
fn one_consent_authorizes_exactly_one_run() {
    let directory = tempfile::tempdir().expect("a probe directory");
    let candidate = directory.path().join("pi.exe");
    std::fs::write(&candidate, b"MZ").expect("a probe image");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o755))
            .expect("an executable bit");
    }
    let runtime = AgentEditRuntime::for_tests(
        AgentEditProvider::new(
            AgentEditApi::OpenAiCompletions,
            "http://127.0.0.1:9/v1",
            "inline-edit-stub",
            "stub-key-not-a-secret",
        )
        .expect("the stub provider configuration is valid"),
        RunLimits::default(),
        candidate,
        vec![TrustedImage::new(Sha256::digest(b"MZ").into())],
    );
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
