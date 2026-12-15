use super::*;
use crate::state::manifest::ManifestSources;
use mt_core::translate::{Scope, TranslationRequest};

/// A bound document Review over `text`, as the prepare path builds it.
fn document_request(state: &AppState, path: &Path, text: &str) -> PreparedDocumentReviewRequest {
    let settings = state.settings.get();
    let prepared =
        PreparedReview::from_settings(&settings, &state.vault).expect("a prepared review");
    let built = build_review_request(ReviewRequestBuildRequest::new(
        ReviewTarget::Document,
        ArtifactLens::infer_from_path(path),
        Some(path),
        text,
        None,
        SourceSnapshot::new(0, 0),
        false,
    ))
    .expect("a review request");
    prepared
        .bind_document_request(built.into_parts().0, ReviewLanguage::English)
        .expect("a bound request")
}

/// A manifest row is the item's own fields: origin, display path, byte
/// figure and whether its content crosses the boundary.
static MANIFEST_OUTCOMES: std::sync::Mutex<Option<Vec<bool>>> = std::sync::Mutex::new(None);

#[component]
fn ManifestProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    configure_endpoint(&state);
    state
        .store_session_credential("probe-key")
        .expect("a session credential");
    let dir = tempfile::tempdir().expect("the fixture");
    let root = dir.path().to_path_buf();
    let path = root.join("plan.md");
    std::fs::write(&path, SOURCE).expect("the fixture file");

    let mut out = Vec::new();
    let sources = ManifestSources {
        root: Some(&root),
        home: None,
        context: None,
        selected: &[],
    };

    // A document Review discloses exactly the document, under its relative
    // path and its own byte size.
    let bound = document_request(&state, &path, SOURCE);
    let manifest = sources.review_manifest(&bound, Some(&path), Vec::new());
    out.push(
        manifest
            .items
            .first()
            .is_some_and(|item| item.origin == OutboundOrigin::Document),
    );
    out.push(
        manifest
            .items
            .first()
            .is_some_and(|item| item.path.as_deref() == Some("plan.md")),
    );
    out.push(
        manifest.items.first().is_some_and(|item| {
            item.bytes == manifest.disclosure.scope().primary_content_byte_size()
        }),
    );
    out.push(
        manifest
            .items
            .first()
            .is_some_and(|item| item.content_leaves),
    );
    out.push(manifest.items.len() == 1 && manifest.stays.is_empty());

    // A Revision of that Review carries the document, the Review context and
    // the answers it builds on.
    let settings = state.settings.get();
    let prepared =
        PreparedReview::from_settings(&settings, &state.vault).expect("a prepared review");
    let built = build_review_request(ReviewRequestBuildRequest::new(
        ReviewTarget::Document,
        ArtifactLens::infer_from_path(&path),
        Some(&path),
        SOURCE,
        None,
        SourceSnapshot::new(0, 0),
        false,
    ))
    .expect("a review request");
    let answers = RevisionAnswers::new(vec![RevisionAnswer::Answered(String::from("answer"))])
        .expect("answers");
    let revision = prepared
        .bind_revision_request(
            built.into_parts().0,
            revision_output("the goal", "which one?"),
            answers,
            ReviewLanguage::English,
        )
        .expect("a bound revision");
    let revision_manifest = sources.revision_manifest(&revision, Some(&path));
    out.push(
        revision_manifest
            .items
            .first()
            .is_some_and(|item| item.origin == OutboundOrigin::Document),
    );
    out.push(
        revision_manifest
            .items
            .iter()
            .any(|item| item.origin == OutboundOrigin::ReviewContext),
    );
    out.push(
        revision_manifest
            .items
            .iter()
            .any(|item| item.origin == OutboundOrigin::Answers),
    );
    out.push(revision_manifest.items.len() == 3);

    // Translation shares the projection: the document, under its path.
    let translation = PreparedTranslation::from_settings(&settings, &state.vault)
        .expect("a prepared translation");
    let request = TranslationRequest::prepare(
        &Document::new(Some(path.clone()), SOURCE.to_owned()),
        &Scope::Document,
    );
    let translation = translation.bind_request(request);
    let translation_manifest =
        sources.bilingual_translation_manifest(&translation, &path, &[(0, 42)]);
    out.push(translation_manifest.items.first().is_some_and(|item| {
        item.origin == OutboundOrigin::TranslationBlock && item.bytes == 42 && item.path.is_none()
    }));
    out.push(translation_manifest.stays.is_empty());

    *MANIFEST_OUTCOMES.lock().expect("the outcome") = Some(out);
    view()
}

#[test]
fn a_manifest_projection_names_what_leaves_with_its_own_bytes() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ManifestProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let outcomes = MANIFEST_OUTCOMES
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert_eq!(outcomes.len(), 11, "every outcome recorded");
    for (index, passed) in outcomes.iter().enumerate() {
        assert!(*passed, "outcome {index} failed");
    }
}

#[test]
fn display_path_prefers_the_root_then_the_home_directory() {
    let root = PathBuf::from("workspace");
    let home = PathBuf::from("home").join("probe");
    let sources = ManifestSources {
        root: Some(&root),
        home: Some(&home),
        context: None,
        selected: &[],
    };
    assert_eq!(
        sources.display_path(&root.join("docs").join("plan.md")),
        "docs/plan.md"
    );
    assert_eq!(
        sources.display_path(&home.join("notes").join("a.md")),
        "~/notes/a.md"
    );
    assert_eq!(
        sources.display_path(Path::new("elsewhere/notes.md")),
        "elsewhere/notes.md"
    );
}
