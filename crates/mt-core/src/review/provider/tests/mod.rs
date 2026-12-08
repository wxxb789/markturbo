mod framing;
mod schema_and_diagnostics;
#[cfg(feature = "model-transport")]
mod transport;

use crate::review as doc_review;

pub(super) fn effective_context_fixture() -> crate::agent_artifacts::context::SelectedContext {
    crate::test_support::fixtures::two_source_context(&[0])
}

pub(super) fn effective_context_skill_fixture() -> doc_review::ReviewRequest {
    crate::test_support::fixtures::skill_request(
        "supporting-package-sentinel",
        doc_review::SourceSnapshot::new(7, 3),
        Some(effective_context_fixture()),
    )
}
