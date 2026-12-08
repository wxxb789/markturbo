use std::fs;

use crate::document::io as document_io;
use crate::review::{
    ArtifactLens, ByteRange, ReviewScope, SourceAnchor, SourceLocation, SourceSnapshot,
};
use crate::workspace::long_path;

use super::super::{
    ReviewRequestBuildError, ReviewRequestBuildRequest, ReviewTarget, build_review_request,
    resolve_document_anchor_offset,
};
use super::frozen_skill_package;

#[test]
fn selection_review_of_skill_entrypoint_is_explicitly_unsupported() {
    let directory = tempfile::tempdir().unwrap();
    let skill = directory.path().join("SKILL.md");
    fs::write(&skill, "entrypoint").unwrap();

    let selection = 0..5;
    let loaded = document_io::load(&skill).unwrap();
    assert!(matches!(
        build_review_request(
            ReviewRequestBuildRequest::new(
                ReviewTarget::Selection,
                ArtifactLens::AgentSkill,
                Some(&skill),
                "entrypoint",
                Some(&selection),
                SourceSnapshot::default(),
                false,
            )
            .with_skill_origin(loaded.skill_origin())
        ),
        Err(ReviewRequestBuildError::AgentSkillSelectionUnsupported)
    ));
}

#[test]
fn agent_skill_lens_requires_a_whole_skill_entrypoint_document() {
    let directory = tempfile::tempdir().unwrap();
    let not_a_skill = directory.path().join("prompt.md");
    fs::write(&not_a_skill, "prompt").unwrap();

    assert!(matches!(
        build_review_request(ReviewRequestBuildRequest::new(
            ReviewTarget::Document,
            ArtifactLens::AgentSkill,
            Some(&not_a_skill),
            "prompt",
            None,
            SourceSnapshot::default(),
            false,
        )),
        Err(ReviewRequestBuildError::AgentSkillEntrypointUnavailable)
    ));
    let selection = 0..5;
    assert!(matches!(
        build_review_request(ReviewRequestBuildRequest::new(
            ReviewTarget::Selection,
            ArtifactLens::AgentSkill,
            Some(&not_a_skill),
            "0123456789",
            Some(&selection),
            SourceSnapshot::default(),
            false,
        )),
        Err(ReviewRequestBuildError::AgentSkillEntrypointUnavailable)
    ));
}

#[test]
fn frozen_package_anchor_navigation_only_resolves_listed_relative_files() {
    let directory = tempfile::tempdir().unwrap();
    let skill = directory.path().join("SKILL.md");
    fs::write(&skill, "entrypoint").unwrap();
    fs::create_dir(directory.path().join("references")).unwrap();
    let guide = directory.path().join("references").join("guide.md");
    fs::write(&guide, "first\nsecond\n").unwrap();
    let frozen = frozen_skill_package(directory.path(), "entrypoint", false).unwrap();
    assert_eq!(
        frozen.read_frozen_path(&guide).unwrap().as_slice(),
        b"first\nsecond\n"
    );
    let supporting_document = frozen.load_frozen_supporting_file(&guide).unwrap();
    assert_eq!(supporting_document.text, "first\nsecond\n");
    assert!(supporting_document.skill_origin().is_none());

    let navigate_guide = long_path(&guide);
    let anchor =
        SourceAnchor::agent_skill_file("references/guide.md", SourceLocation::lines(2, 2)).unwrap();
    assert_eq!(
        frozen.resolve_anchor(&anchor),
        Some((navigate_guide.clone(), 6))
    );
    assert_eq!(
        frozen.resolve_anchor(
            &SourceAnchor::agent_skill_file("references/guide.md", SourceLocation::bytes(6, 12))
                .unwrap(),
        ),
        Some((navigate_guide, 6))
    );
    assert_eq!(
        frozen.resolve_anchor(
            &SourceAnchor::agent_skill_file("SKILL.md", SourceLocation::bytes(0, 0)).unwrap(),
        ),
        Some((long_path(&skill), 0))
    );
    assert!(
        frozen
            .resolve_anchor(&SourceAnchor::AgentSkillFile {
                path: "../outside.md".into(),
                location: SourceLocation::bytes(0, 1),
            })
            .is_none()
    );
    assert!(frozen.resolve_anchor(&SourceAnchor::DocumentWide).is_none());

    let alternate = tempfile::tempdir().unwrap();
    let identical_guide = alternate.path().join("guide.md");
    fs::write(&identical_guide, "first\nsecond\n").unwrap();
    fs::remove_file(&guide).unwrap();
    fs::hard_link(&identical_guide, &guide).unwrap();
    assert!(frozen.read_frozen_path(&guide).is_none());
    assert!(frozen.load_frozen_supporting_file(&guide).is_none());
    assert_eq!(supporting_document.text, "first\nsecond\n");
}

#[test]
fn frozen_package_anchor_navigation_maps_bom_and_crlf_to_editor_offsets() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    let guide = directory.path().join("guide.md");
    fs::write(
        &guide,
        [&b"\xef\xbb\xbf"[..], &b"first\r\nsecond\r\n"[..]].concat(),
    )
    .unwrap();
    let frozen = frozen_skill_package(directory.path(), "entrypoint", false).unwrap();
    let navigate_guide = long_path(&guide);

    assert_eq!(
        frozen.resolve_anchor(
            &SourceAnchor::agent_skill_file("guide.md", SourceLocation::bytes(10, 16)).unwrap(),
        ),
        Some((navigate_guide.clone(), 6))
    );
    assert_eq!(
        frozen.resolve_anchor(
            &SourceAnchor::agent_skill_file("guide.md", SourceLocation::lines(2, 2)).unwrap(),
        ),
        Some((navigate_guide, 6))
    );
}

#[test]
fn editor_anchor_mapping_uses_only_the_transform_applied_to_each_source() {
    let directory = tempfile::tempdir().unwrap();
    let skill = directory.path().join("SKILL.md");
    fs::write(&skill, "entrypoint").unwrap();
    let mixed = directory.path().join("mixed.md");
    fs::write(&mixed, "first\r\nsecond\nthird\n").unwrap();
    let frozen = frozen_skill_package(directory.path(), "entrypoint", false).unwrap();
    let navigate_mixed = long_path(&mixed);
    let mixed_offset = "first\r\nsecond\nthird\n".find("second").unwrap();
    assert_eq!(
        frozen.resolve_anchor(
            &SourceAnchor::agent_skill_file(
                "mixed.md",
                SourceLocation::bytes(mixed_offset as u64, (mixed_offset + 6) as u64),
            )
            .unwrap(),
        ),
        Some((navigate_mixed, mixed_offset))
    );

    let editor_text = "\u{feff}first\r\nsecond";
    let dirty = frozen_skill_package(directory.path(), editor_text, true).unwrap();
    assert_eq!(
        dirty.resolve_anchor(
            &SourceAnchor::agent_skill_file("SKILL.md", SourceLocation::bytes(3, 8)).unwrap(),
        ),
        Some((long_path(&skill), 3))
    );
}

#[test]
fn selection_review_uses_full_document_coordinates_for_anchor_navigation() {
    let selection = 10..20;
    let request = build_review_request(ReviewRequestBuildRequest::new(
        ReviewTarget::Selection,
        ArtifactLens::Prompt,
        None,
        "0123456789abcdefghij",
        Some(&selection),
        SourceSnapshot::default(),
        false,
    ))
    .unwrap();
    let (request, package) = request.into_parts();
    assert!(package.is_none());
    assert_eq!(request.outbound_text(), Some("abcdefghij"));
    assert!(matches!(
        request.scope,
        ReviewScope::Selection { range, .. }
            if range == ByteRange::new(10, 20).unwrap()
    ));
    assert_eq!(
        resolve_document_anchor_offset(
            &SourceAnchor::document(SourceLocation::bytes(13, 18)),
            "0123456789abcdefghij",
        ),
        Some(13)
    );
    assert_eq!(
        resolve_document_anchor_offset(
            &SourceAnchor::document(SourceLocation::lines(2, 2)),
            "first\nsecond\n",
        ),
        Some(6)
    );
    assert_eq!(
        resolve_document_anchor_offset(&SourceAnchor::DocumentWide, "whole document"),
        Some(0)
    );
}

#[test]
fn empty_or_out_of_bounds_selection_is_rejected_before_provider_resolution() {
    let source = "0123456789abcdefghij";
    let reversed = (source.len() / 2 + 1)..(source.len() / 2);
    for selection in [0..0, 9..(source.len() + 1), reversed] {
        assert!(matches!(
            build_review_request(ReviewRequestBuildRequest::new(
                ReviewTarget::Selection,
                ArtifactLens::Prompt,
                None,
                source,
                Some(&selection),
                SourceSnapshot::default(),
                false,
            )),
            Err(ReviewRequestBuildError::InvalidSelection)
        ));
    }
}

#[test]
fn supporting_path_membership_excludes_entrypoint_and_omissions() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    fs::write(directory.path().join("guide.md"), "guide").unwrap();
    let frozen = frozen_skill_package(directory.path(), "entrypoint", false).unwrap();

    assert!(frozen.contains_supporting_path(&directory.path().join("guide.md")));
    assert!(!frozen.contains_supporting_path(&directory.path().join("SKILL.md")));
    assert!(!frozen.contains_supporting_path(&directory.path().join("absent.md")));
}
