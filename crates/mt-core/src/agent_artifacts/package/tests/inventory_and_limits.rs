use std::fs;

use crate::document::io as document_io;
use crate::review::{MAX_SKILL_FILE_BYTES, ReviewScope, SkillFilePayload};

use super::super::ReviewRequestBuildError;
use super::super::source::{MAX_AGENT_SKILL_INVENTORY_ENTRIES, read_regular_skill_supporting_file};
use super::{
    build_skill_request, build_skill_request_with_origin, frozen_skill_package,
    opened_test_skill_root,
};

#[test]
fn skill_document_review_uses_a_frozen_package_with_deterministic_inventory() {
    let directory = tempfile::tempdir().unwrap();
    let skill = directory.path().join("SKILL.md");
    fs::write(&skill, "disk entrypoint").unwrap();
    fs::create_dir(directory.path().join("references")).unwrap();
    fs::write(
        directory.path().join("references").join("guide.md"),
        "guide",
    )
    .unwrap();
    fs::create_dir(directory.path().join("assets")).unwrap();
    fs::write(
        directory.path().join("assets").join("blob.bin"),
        [0xff, 0x00],
    )
    .unwrap();

    let (request, frozen) = build_skill_request(directory.path(), "frozen entrypoint", false)
        .unwrap()
        .into_parts();
    assert!(matches!(request.scope, ReviewScope::AgentSkillPackage));
    let frozen = frozen.expect("Agent Skill request owns its frozen package");
    let package = request.source.package().unwrap();
    assert_eq!(frozen.package(), package);
    assert_eq!(
        package
            .files()
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        ["SKILL.md", "assets/blob.bin", "references/guide.md"]
    );
    assert!(matches!(
        &package.files()[0].payload,
        SkillFilePayload::Utf8 { content } if content == "disk entrypoint"
    ));
    assert!(package.files()[1].is_binary_metadata_only());
}

#[test]
fn a_missing_referenced_supporting_file_is_disclosed_as_an_omission() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(
        directory.path().join("SKILL.md"),
        "---
name: tool
description: d
---
Read [the guide](references/guide.md),
             [the api](./references/api.md#usage), [run](scripts/run.py) and              [the web](https://example.invalid/x.md); see [above](#top) and [assets](assets/).
",
    )
    .unwrap();
    fs::create_dir(directory.path().join("references")).unwrap();
    fs::write(
        directory.path().join("references").join("guide.md"),
        "guide",
    )
    .unwrap();
    fs::create_dir(directory.path().join("assets")).unwrap();
    fs::write(directory.path().join("assets").join("logo.txt"), "logo").unwrap();

    let package = frozen_skill_package(directory.path(), "", false).unwrap();
    let package = package.package();
    assert_eq!(
        package
            .omissions()
            .iter()
            .map(|omission| (omission.path.as_str(), omission.reason.as_str()))
            .collect::<Vec<_>>(),
        [
            ("references/api.md", "referenced file not found"),
            ("scripts/run.py", "referenced file not found"),
        ]
    );
    assert!(package.is_partial());
    assert!(
        package
            .files()
            .iter()
            .all(|file| !file.path.starts_with("scripts")),
        "nothing is invented for a missing file"
    );

    fs::write(directory.path().join("references").join("api.md"), "api").unwrap();
    fs::create_dir(directory.path().join("scripts")).unwrap();
    fs::write(directory.path().join("scripts").join("run.py"), "print()").unwrap();
    let complete = frozen_skill_package(directory.path(), "", false).unwrap();
    assert!(!complete.package().is_partial());
}

#[test]
fn a_reference_resolves_as_the_platform_file_system_does() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(
        directory.path().join("SKILL.md"),
        "Read [the guide](References/Guide.md).\n",
    )
    .unwrap();
    fs::create_dir(directory.path().join("references")).unwrap();
    fs::write(
        directory.path().join("references").join("guide.md"),
        "guide",
    )
    .unwrap();

    let package = frozen_skill_package(directory.path(), "", false).unwrap();
    // Windows and macOS open `References/Guide.md` as the packaged
    // `references/guide.md`; elsewhere that link names a missing file.
    assert_eq!(
        package.package().is_partial(),
        !cfg!(any(windows, target_os = "macos"))
    );
}

#[test]
fn missing_reference_disclosures_stay_inside_the_inventory_bound() {
    let directory = tempfile::tempdir().unwrap();
    let links = (0..MAX_AGENT_SKILL_INVENTORY_ENTRIES + 8)
        .map(|index| format!("[{index}](missing/{index}.md)\n"))
        .collect::<String>();
    fs::write(directory.path().join("SKILL.md"), links).unwrap();

    let package = frozen_skill_package(directory.path(), "", false).unwrap();
    let package = package.package();
    assert!(package.is_partial());
    assert_eq!(
        package.files().len() + package.omissions().len(),
        MAX_AGENT_SKILL_INVENTORY_ENTRIES - 1
    );
}

#[test]
fn clean_skill_entrypoint_preserves_raw_bytes_and_revalidates_identity() {
    let directory = tempfile::tempdir().unwrap();
    let skill = directory.path().join("SKILL.md");
    let raw = b"\xef\xbb\xbf# Skill\r\n";
    fs::write(&skill, raw).unwrap();

    let frozen = frozen_skill_package(directory.path(), "# Skill\n", false).unwrap();
    assert!(!frozen.entrypoint_is_editor_text());
    let entrypoint = &frozen.package().files()[0];
    assert!(matches!(
        &entrypoint.payload,
        SkillFilePayload::Utf8 { content } if content.as_bytes() == raw
    ));

    fs::write(&skill, "# Skill\n").unwrap();
    assert!(matches!(
        frozen.revalidate(),
        Err(ReviewRequestBuildError::AgentSkillSourceChanged)
    ));
}

#[test]
fn valid_utf8_binary_supporting_file_is_metadata_only() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    fs::write(directory.path().join("asset.bin"), b"valid\0utf8").unwrap();

    let frozen = frozen_skill_package(directory.path(), "entrypoint", false).unwrap();
    let asset = frozen
        .package()
        .files()
        .iter()
        .find(|file| file.path == "asset.bin")
        .unwrap();
    assert!(asset.is_binary_metadata_only());
    assert_eq!(asset.raw_bytes(), None);
}

#[test]
fn non_utf8_skill_entrypoint_uses_raw_metadata_and_revalidates_the_raw_source() {
    let directory = tempfile::tempdir().unwrap();
    let skill = directory.path().join("SKILL.md");
    let original = [0xff, 0x81, 0x40];
    fs::write(&skill, original).unwrap();

    let frozen = frozen_skill_package(directory.path(), "decoded entrypoint", false).unwrap();
    let entrypoint = &frozen.package().files()[0];
    assert_eq!(entrypoint.path, "SKILL.md");
    assert_eq!(entrypoint.byte_size, original.len() as u64);
    let expected_digest = crate::hex::sha256(&original);
    assert!(matches!(
        &entrypoint.payload,
        SkillFilePayload::Binary { sha256 } if sha256 == &expected_digest
    ));

    fs::write(&skill, [0xff, 0x81, 0x41]).unwrap();
    assert!(matches!(
        frozen.revalidate(),
        Err(ReviewRequestBuildError::AgentSkillSourceChanged)
    ));
}

#[test]
fn dirty_non_utf8_skill_entrypoint_sends_explicit_unsaved_utf8_text() {
    let directory = tempfile::tempdir().unwrap();
    let skill = directory.path().join("SKILL.md");
    fs::write(&skill, [0xff, 0x81, 0x40]).unwrap();

    let frozen = frozen_skill_package(directory.path(), "unsaved UTF-8 text", true).unwrap();
    assert!(frozen.entrypoint_is_editor_text());
    let entrypoint = &frozen.package().files()[0];
    assert!(matches!(
        &entrypoint.payload,
        SkillFilePayload::Utf8 { content } if content == "unsaved UTF-8 text"
    ));
    assert_eq!(entrypoint.byte_size, "unsaved UTF-8 text".len() as u64);
    fs::write(&skill, [0xff, 0x81, 0x41]).unwrap();
    assert!(
        frozen.revalidate().is_ok(),
        "the frozen editor snapshot must not be recategorized from disk while the document remains unchanged"
    );
}

#[test]
fn dirty_skill_entrypoint_ignores_deleted_or_oversized_disk_entrypoint() {
    let directory = tempfile::tempdir().unwrap();
    let skill = directory.path().join("SKILL.md");
    fs::write(&skill, vec![b'x'; (MAX_SKILL_FILE_BYTES + 1) as usize]).unwrap();
    let loaded = document_io::load(&skill).unwrap();
    let origin = loaded.skill_origin().unwrap().clone();

    for remove_disk_entrypoint in [false, true] {
        if remove_disk_entrypoint {
            fs::remove_file(&skill).unwrap();
        }
        let frozen =
            build_skill_request_with_origin(&skill, "unsaved entrypoint", true, Some(&origin))
                .unwrap()
                .into_parts()
                .1
                .unwrap();
        assert!(matches!(
            &frozen.package().files()[0].payload,
            SkillFilePayload::Utf8 { content } if content == "unsaved entrypoint"
        ));
        assert!(
            frozen
                .package()
                .omissions()
                .iter()
                .all(|omission| omission.path != "SKILL.md")
        );
        if remove_disk_entrypoint {
            assert!(frozen.revalidate().is_ok());
        }
    }
}

#[cfg(unix)]
#[test]
fn dirty_skill_entrypoint_replaces_a_symlinked_disk_entrypoint() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("outside.md");
    let skill = directory.path().join("SKILL.md");
    fs::write(&target, "disk target").unwrap();
    fs::write(&skill, "original entrypoint").unwrap();
    let loaded = document_io::load(&skill).unwrap();
    let origin = loaded.skill_origin().unwrap().clone();
    fs::remove_file(&skill).unwrap();
    symlink(&target, &skill).unwrap();

    let frozen = build_skill_request_with_origin(&skill, "unsaved entrypoint", true, Some(&origin))
        .unwrap()
        .into_parts()
        .1
        .unwrap();
    assert!(matches!(
        &frozen.package().files()[0].payload,
        SkillFilePayload::Utf8 { content } if content == "unsaved entrypoint"
    ));
    assert!(
        frozen
            .package()
            .omissions()
            .iter()
            .all(|omission| omission.path != "SKILL.md")
    );
    assert!(frozen.read_frozen_path(&skill).is_none());
    assert!(frozen.revalidate().is_ok());
}

#[cfg(any(unix, windows))]
#[test]
fn dirty_skill_entrypoint_does_not_inventory_a_replacement_directory() {
    let directory = tempfile::tempdir().unwrap();
    let skill = directory.path().join("SKILL.md");
    fs::write(&skill, "original entrypoint").unwrap();
    let loaded = document_io::load(&skill).unwrap();
    let origin = loaded.skill_origin().unwrap().clone();
    fs::remove_file(&skill).unwrap();
    fs::create_dir(&skill).unwrap();
    fs::write(skill.join("alternate-only.md"), "must not be inventoried").unwrap();

    assert!(matches!(
        build_skill_request_with_origin(&skill, "unsaved entrypoint", true, Some(&origin)),
        Err(ReviewRequestBuildError::AgentSkillSourceChanged)
    ));
}

#[cfg(unix)]
#[test]
fn unix_skill_inventory_rejects_a_backslash_path_component() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    fs::write(directory.path().join(r"support\name.md"), "supporting").unwrap();

    assert!(matches!(
        build_skill_request(directory.path(), "entrypoint", false),
        Err(ReviewRequestBuildError::AgentSkillPathIsNotUtf8)
    ));
}

#[test]
fn frozen_skill_package_rejects_changed_supporting_sources_before_send() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    let guide = directory.path().join("guide.md");
    fs::write(&guide, "original supporting source").unwrap();

    let frozen = frozen_skill_package(directory.path(), "entrypoint", false).unwrap();
    fs::write(&guide, "changed supporting source").unwrap();

    assert!(matches!(
        frozen.revalidate(),
        Err(ReviewRequestBuildError::AgentSkillSourceChanged)
    ));
}

#[test]
fn skill_package_size_limits_abort_before_a_request_is_built() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    fs::write(
        directory.path().join("oversize.md"),
        vec![b'x'; (MAX_SKILL_FILE_BYTES + 1) as usize],
    )
    .unwrap();

    assert!(matches!(
        build_skill_request(directory.path(), "entrypoint", false),
        Err(ReviewRequestBuildError::AgentSkillFileTooLarge { .. })
    ));
}

#[test]
fn supporting_file_reader_rejects_an_oversize_file_before_allocating_its_length() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    fs::write(
        directory.path().join("oversize.md"),
        vec![b'x'; (MAX_SKILL_FILE_BYTES + 1) as usize],
    )
    .unwrap();
    let root = opened_test_skill_root(directory.path());

    assert!(matches!(
        read_regular_skill_supporting_file(&root, "oversize.md"),
        Err(ReviewRequestBuildError::AgentSkillFileTooLarge { byte_size })
            if byte_size == MAX_SKILL_FILE_BYTES + 1
    ));
}

#[test]
fn skill_package_aggregate_limit_aborts_before_a_request_is_built() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    for index in 0..9 {
        fs::write(
            directory.path().join(format!("support-{index}.md")),
            vec![b'x'; MAX_SKILL_FILE_BYTES as usize],
        )
        .unwrap();
    }

    assert!(matches!(
        build_skill_request(directory.path(), "entrypoint", false),
        Err(ReviewRequestBuildError::AgentSkillPackageTooLarge { .. })
    ));
}

#[test]
fn inventory_limit_allows_empty_directories_at_the_entry_cap() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    for index in 0..MAX_AGENT_SKILL_INVENTORY_ENTRIES - 1 {
        fs::write(
            directory.path().join(format!("support-{index:04}.md")),
            b"x",
        )
        .unwrap();
    }
    fs::create_dir(directory.path().join("zz-empty")).unwrap();

    let frozen = frozen_skill_package(directory.path(), "entrypoint", false).unwrap();
    assert_eq!(
        frozen.package().files().len(),
        MAX_AGENT_SKILL_INVENTORY_ENTRIES
    );
}

#[test]
fn skill_inventory_bounds_empty_directory_traversal() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    for index in 0..MAX_AGENT_SKILL_INVENTORY_ENTRIES {
        fs::create_dir(directory.path().join(format!("empty-{index:04}"))).unwrap();
    }

    assert!(matches!(
        frozen_skill_package(directory.path(), "entrypoint", false),
        Err(ReviewRequestBuildError::AgentSkillPackageTooLarge { .. })
    ));
}
