use std::fs;
#[cfg(any(unix, windows))]
use std::path::{Path, PathBuf};

use crate::document::io as document_io;
use crate::review::{ArtifactLens, SourceSnapshot};

#[cfg(any(unix, windows))]
use super::super::FrozenSkillPackage;
#[cfg(any(unix, windows))]
use super::super::source::read_regular_skill_supporting_file;
use super::super::{
    ReviewRequestBuildError, ReviewRequestBuildRequest, ReviewTarget, build_review_request,
};
#[cfg(unix)]
use super::build_skill_request;
#[cfg(any(unix, windows))]
use super::opened_test_skill_root;
use super::{build_skill_request_with_origin, frozen_skill_package};

#[cfg(any(unix, windows))]
#[test]
fn frozen_skill_rejects_retargeted_ancestor_with_identical_files() {
    let directory = tempfile::tempdir().unwrap();
    let original_tree = directory.path().join("original");
    let alternate_tree = directory.path().join("alternate");
    let original = original_tree.join("skill");
    let alternate = alternate_tree.join("skill");
    fs::create_dir_all(&original).unwrap();
    fs::create_dir_all(&alternate).unwrap();
    fs::write(original.join("SKILL.md"), "entrypoint").unwrap();
    fs::write(original.join("notes.md"), "same supporting source").unwrap();
    for name in ["SKILL.md", "notes.md"] {
        fs::hard_link(original.join(name), alternate.join(name)).unwrap();
    }

    let alias = directory.path().join("alias");
    #[cfg(unix)]
    std::os::unix::fs::symlink(directory.path().join("original"), &alias).unwrap();
    #[cfg(windows)]
    let uses_symlink = if std::os::windows::fs::symlink_dir(&original_tree, &alias).is_ok() {
        true
    } else {
        // A directory rename still exercises ancestor retargeting on
        // Windows installations without symbolic-link privileges.
        fs::rename(&original_tree, &alias).unwrap();
        false
    };
    let frozen = frozen_skill_package(&alias.join("skill"), "entrypoint", false).unwrap();

    #[cfg(unix)]
    fs::remove_file(&alias).unwrap();
    #[cfg(windows)]
    if uses_symlink {
        fs::remove_dir(&alias).unwrap();
    } else {
        fs::rename(&alias, directory.path().join("retained-original")).unwrap();
        fs::rename(&alternate_tree, &alias).unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(directory.path().join("alternate"), &alias).unwrap();
    #[cfg(windows)]
    if uses_symlink {
        std::os::windows::fs::symlink_dir(&alternate_tree, &alias).unwrap();
    }

    assert!(matches!(
        frozen.revalidate(),
        Err(ReviewRequestBuildError::AgentSkillSourceChanged)
    ));
}

#[cfg(any(unix, windows))]
#[test]
fn loaded_origin_rejects_ancestor_retargeted_before_freeze() {
    let directory = tempfile::tempdir().unwrap();
    let original_tree = directory.path().join("original");
    let alternate_tree = directory.path().join("alternate");
    let original = original_tree.join("skill");
    let alternate = alternate_tree.join("skill");
    fs::create_dir_all(&original).unwrap();
    fs::create_dir_all(&alternate).unwrap();
    fs::write(original.join("SKILL.md"), "same entrypoint").unwrap();
    fs::write(original.join("notes.md"), "same supporting source").unwrap();
    for name in ["SKILL.md", "notes.md"] {
        fs::hard_link(original.join(name), alternate.join(name)).unwrap();
    }

    let alias = directory.path().join("alias");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&original_tree, &alias).unwrap();
    #[cfg(windows)]
    let uses_symlink = if std::os::windows::fs::symlink_dir(&original_tree, &alias).is_ok() {
        true
    } else {
        fs::rename(&original_tree, &alias).unwrap();
        false
    };
    let skill = alias.join("skill/SKILL.md");
    let loaded = document_io::load(&skill).unwrap();
    let origin = loaded.skill_origin().unwrap().clone();

    #[cfg(unix)]
    {
        fs::remove_file(&alias).unwrap();
        std::os::unix::fs::symlink(&alternate_tree, &alias).unwrap();
    }
    #[cfg(windows)]
    if uses_symlink {
        fs::remove_dir(&alias).unwrap();
        std::os::windows::fs::symlink_dir(&alternate_tree, &alias).unwrap();
    } else {
        fs::rename(&alias, directory.path().join("retained-original")).unwrap();
        fs::rename(&alternate_tree, &alias).unwrap();
    }

    assert!(matches!(
        build_skill_request_with_origin(&skill, &loaded.text, false, Some(&origin)),
        Err(ReviewRequestBuildError::AgentSkillSourceChanged)
    ));
}

#[test]
fn agent_skill_review_requires_a_load_time_origin() {
    let directory = tempfile::tempdir().unwrap();
    let skill = directory.path().join("SKILL.md");
    fs::write(&skill, "entrypoint").unwrap();

    assert!(matches!(
        build_review_request(ReviewRequestBuildRequest::new(
            ReviewTarget::Document,
            ArtifactLens::AgentSkill,
            Some(&skill),
            "entrypoint",
            None,
            SourceSnapshot::default(),
            false,
        )),
        Err(ReviewRequestBuildError::AgentSkillSourceUnavailable)
    ));
}

#[test]
fn clean_skill_entrypoint_must_match_the_loaded_source_identity() {
    let directory = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let skill = directory.path().join("SKILL.md");
    let identical = external.path().join("same-bytes.md");
    fs::write(&skill, "same entrypoint").unwrap();
    fs::write(&identical, "same entrypoint").unwrap();
    let loaded = document_io::load(&skill).unwrap();
    let origin = loaded.skill_origin().unwrap().clone();
    fs::remove_file(&skill).unwrap();
    fs::hard_link(&identical, &skill).unwrap();

    assert!(matches!(
        build_skill_request_with_origin(&skill, &loaded.text, false, Some(&origin)),
        Err(ReviewRequestBuildError::AgentSkillSourceChanged)
    ));
}

#[cfg(unix)]
#[test]
fn a_stable_symlinked_ancestor_keeps_its_loaded_skill_origin() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let actual_root = directory.path().join("actual");
    fs::create_dir_all(actual_root.join("skill")).unwrap();
    fs::write(actual_root.join("skill/SKILL.md"), "entrypoint").unwrap();
    fs::write(actual_root.join("skill/guide.md"), "guide").unwrap();
    let alias = directory.path().join("alias");
    symlink(&actual_root, &alias).unwrap();
    let skill = alias.join("skill/SKILL.md");
    let loaded = document_io::load(&skill).unwrap();
    let origin = loaded.skill_origin().unwrap();

    let frozen = build_skill_request_with_origin(&skill, &loaded.text, false, Some(origin))
        .unwrap()
        .into_parts()
        .1
        .unwrap();
    assert_eq!(
        frozen.root(),
        actual_root.join("skill").canonicalize().unwrap()
    );
    assert!(frozen.revalidate().is_ok());
}

#[cfg(any(unix, windows))]
#[test]
fn frozen_reads_match_a_linked_directory_in_the_canonical_spelling() {
    let directory = tempfile::tempdir().unwrap();
    let real_root = directory.path().join("real");
    let skill_root = real_root.join("skill");
    fs::create_dir_all(&skill_root).unwrap();
    fs::write(skill_root.join("SKILL.md"), "entrypoint").unwrap();
    fs::write(skill_root.join("guide.md"), "guide\n").unwrap();
    let alias = directory.path().join("alias");
    link_test_directory(&real_root, &alias);

    let lexical_skill = alias.join("skill");
    let entrypoint = lexical_skill.join("SKILL.md");
    let loaded = document_io::load(&entrypoint).unwrap();
    let frozen =
        build_skill_request_with_origin(&entrypoint, &loaded.text, false, loaded.skill_origin())
            .unwrap()
            .into_parts()
            .1
            .unwrap();

    for candidate in [
        lexical_skill.join("guide.md"),
        skill_root.join("guide.md"),
        fs::canonicalize(skill_root.join("guide.md")).unwrap(),
    ] {
        assert_eq!(
            frozen.read_frozen_path(&candidate).as_deref(),
            Some(b"guide\n".as_slice()),
            "{}",
            candidate.display()
        );
        assert!(
            frozen.load_frozen_supporting_file(&candidate).is_some(),
            "{}",
            candidate.display()
        );
    }
}

/// Build the macOS temp-root shape on every platform: the package lives at
/// `real-base/real/skill`, the base is reached as `lexical-base`, and the
/// package is opened through `lexical-base/alias/skill`. A caller can
/// therefore name the package as `lexical-base/real/skill`, which combines
/// the lexical ancestor prefix with the real directory tail and matches
/// neither root spelling stored in the origin.
#[cfg(any(unix, windows))]
struct AliasedSkillPackage {
    _directory: tempfile::TempDir,
    real_root: PathBuf,
    aliased_root: PathBuf,
    loaded_root: PathBuf,
    frozen: FrozenSkillPackage,
}

/// A directory link the platform lets an unprivileged test create: a
/// symbolic link on Unix, a junction on Windows.
#[cfg(any(unix, windows))]
fn link_test_directory(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let target: PathBuf = target.components().collect();
        let link: PathBuf = link.components().collect();
        let output = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "junction creation failed: {:?}",
            output.status
        );
    }
}

#[cfg(any(unix, windows))]
fn frozen_skill_package_under_an_aliased_temp_root() -> AliasedSkillPackage {
    let directory = tempfile::tempdir().unwrap();
    let real_base = directory.path().join("real-base");
    let lexical_base = directory.path().join("lexical-base");
    let real_root = real_base.join("real").join("skill");
    fs::create_dir_all(&real_root).unwrap();
    fs::write(real_root.join("SKILL.md"), "entrypoint").unwrap();
    fs::write(real_root.join("guide.md"), "guide\n").unwrap();
    link_test_directory(&real_base.join("real"), &real_base.join("alias"));
    link_test_directory(&real_base, &lexical_base);

    let loaded_root = lexical_base.join("alias").join("skill");
    let entrypoint = loaded_root.join("SKILL.md");
    let loaded = document_io::load(&entrypoint).unwrap();
    let frozen =
        build_skill_request_with_origin(&entrypoint, &loaded.text, false, loaded.skill_origin())
            .unwrap()
            .into_parts()
            .1
            .unwrap();
    AliasedSkillPackage {
        _directory: directory,
        real_root,
        aliased_root: lexical_base.join("real").join("skill"),
        loaded_root,
        frozen,
    }
}

#[cfg(any(unix, windows))]
#[test]
fn frozen_reads_accept_the_real_tail_under_an_aliased_temp_root() {
    let package = frozen_skill_package_under_an_aliased_temp_root();

    for root in [
        &package.loaded_root,
        &package.aliased_root,
        &package.real_root,
    ] {
        let candidate = root.join("guide.md");
        assert_eq!(
            package.frozen.read_frozen_path(&candidate).as_deref(),
            Some(b"guide\n".as_slice()),
            "{}",
            candidate.display()
        );
        assert!(
            package
                .frozen
                .load_frozen_supporting_file(&candidate)
                .is_some(),
            "{}",
            candidate.display()
        );
    }
}

#[cfg(any(unix, windows))]
#[test]
fn frozen_reads_refuse_links_inside_a_root_spelled_through_an_ancestor_alias() {
    let package = frozen_skill_package_under_an_aliased_temp_root();
    link_test_directory(&package.real_root, &package.real_root.join("self"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("guide.md", package.real_root.join("linked-guide.md")).unwrap();
    }
    #[cfg(unix)]
    let candidates = [
        package.aliased_root.join("self").join("guide.md"),
        package.aliased_root.join("linked-guide.md"),
    ];
    #[cfg(windows)]
    let candidates = [package.aliased_root.join("self").join("guide.md")];

    for candidate in candidates {
        assert!(
            package.frozen.read_frozen_path(&candidate).is_none(),
            "{} must not resolve through a link inside the root",
            candidate.display()
        );
        assert!(
            package
                .frozen
                .load_frozen_supporting_file(&candidate)
                .is_none(),
            "{}",
            candidate.display()
        );
    }

    // The frozen inventory entry keeps the name and the object identity, so
    // only the no-follow open of the tail can refuse it.
    let same_object = package._directory.path().join("same-object.md");
    fs::hard_link(package.real_root.join("guide.md"), &same_object).unwrap();
    fs::remove_file(package.real_root.join("guide.md")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&same_object, package.real_root.join("guide.md")).unwrap();
    #[cfg(windows)]
    if std::os::windows::fs::symlink_file(&same_object, package.real_root.join("guide.md")).is_err()
    {
        eprintln!("skipping frozen leaf-link fixture: no symlink privilege");
        return;
    }
    let leaf = package.aliased_root.join("guide.md");
    assert!(
        package.frozen.read_frozen_path(&leaf).is_none(),
        "{} must not be read through a replaced leaf",
        leaf.display()
    );
    assert!(package.frozen.load_frozen_supporting_file(&leaf).is_none());
}

#[cfg(any(unix, windows))]
#[test]
fn ancestor_retarget_during_revalidation_never_inventories_the_alternate_tree() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let original_tree = directory.path().join("original");
    let alternate_tree = directory.path().join("alternate");
    let original_root = original_tree.join("skill");
    let alternate_root = alternate_tree.join("skill");
    fs::create_dir_all(&original_root).unwrap();
    fs::create_dir_all(&alternate_root).unwrap();
    fs::write(original_root.join("SKILL.md"), "original entrypoint").unwrap();
    fs::write(original_root.join("notes.md"), "original support").unwrap();
    fs::write(alternate_root.join("SKILL.md"), "alternate entrypoint").unwrap();
    fs::write(alternate_root.join("secret.md"), "alternate-only name").unwrap();
    let alias = directory.path().join("alias");
    #[cfg(unix)]
    {
        symlink(&original_tree, &alias).unwrap();
    }
    #[cfg(windows)]
    let uses_symlink = std::os::windows::fs::symlink_dir(&original_tree, &alias).is_ok();
    #[cfg(unix)]
    let loaded_root = alias.join("skill");
    #[cfg(windows)]
    let loaded_root = if uses_symlink {
        alias.join("skill")
    } else {
        original_root.clone()
    };
    let frozen = frozen_skill_package(&loaded_root, "original entrypoint", false).unwrap();

    #[cfg(unix)]
    {
        let alias_for_hook = alias.clone();
        crate::test_faults::install(&crate::test_faults::SKILL_ROOT_VALIDATED, move |()| {
            fs::remove_file(&alias_for_hook).unwrap();
            symlink(&alternate_tree, &alias_for_hook).unwrap();
        });
        assert!(matches!(
            frozen.revalidate(),
            Err(ReviewRequestBuildError::AgentSkillSourceChanged)
        ));
    }
    #[cfg(windows)]
    if uses_symlink {
        let alias_for_hook = alias.clone();
        crate::test_faults::install(&crate::test_faults::SKILL_ROOT_VALIDATED, move |()| {
            fs::remove_dir(&alias_for_hook).unwrap();
            std::os::windows::fs::symlink_dir(&alternate_tree, &alias_for_hook).unwrap();
        });
        assert!(matches!(
            frozen.revalidate(),
            Err(ReviewRequestBuildError::AgentSkillSourceChanged)
        ));
    } else {
        let original_for_hook = original_root.clone();
        let retained_for_hook = directory.path().join("retained-original");
        crate::test_faults::install(&crate::test_faults::SKILL_ROOT_VALIDATED, move |()| {
            assert!(fs::rename(&original_for_hook, &retained_for_hook).is_err());
        });
        assert!(frozen.revalidate().is_ok());
    }
    assert!(
        frozen
            .package()
            .files()
            .iter()
            .all(|file| file.path != "secret.md")
    );
}

#[cfg(unix)]
#[test]
fn symbolic_links_are_disclosed_as_omissions_without_being_followed() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    let external = tempfile::tempdir().unwrap();
    fs::write(external.path().join("secret.md"), "must not be read").unwrap();
    symlink(
        external.path().join("secret.md"),
        directory.path().join("linked.md"),
    )
    .unwrap();

    let (request, _) = build_skill_request(directory.path(), "entrypoint", false)
        .unwrap()
        .into_parts();
    let package = request.source.package().unwrap();
    assert!(package.files().iter().all(|file| file.path != "linked.md"));
    assert_eq!(package.omissions().len(), 1);
    assert_eq!(package.omissions()[0].path, "linked.md");
    assert!(package.omissions()[0].symlink);
}

#[cfg(unix)]
#[test]
fn supporting_file_reader_refuses_a_symlink_target() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    let external = tempfile::tempdir().unwrap();
    let target = external.path().join("secret.md");
    fs::write(&target, "must not be read").unwrap();
    symlink(&target, directory.path().join("linked.md")).unwrap();
    let root = opened_test_skill_root(directory.path());

    assert!(matches!(
        read_regular_skill_supporting_file(&root, "linked.md"),
        Err(ReviewRequestBuildError::AgentSkillReadFailed)
            | Err(ReviewRequestBuildError::AgentSkillSourceChanged)
    ));
}

#[cfg(windows)]
#[test]
fn supporting_file_reader_refuses_a_symlink_target() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    let external = tempfile::tempdir().unwrap();
    let target = external.path().join("secret.md");
    let link = directory.path().join("linked.md");
    fs::write(&target, "must not be read").unwrap();
    if let Err(error) = std::os::windows::fs::symlink_file(&target, &link) {
        eprintln!("skipping symlink no-follow test: {error}");
        return;
    }
    let root = opened_test_skill_root(directory.path());

    assert!(matches!(
        read_regular_skill_supporting_file(&root, "linked.md"),
        Err(ReviewRequestBuildError::AgentSkillReadFailed)
            | Err(ReviewRequestBuildError::AgentSkillSourceChanged)
    ));
}

#[cfg(windows)]
#[test]
fn frozen_reads_a_long_supporting_file_under_a_short_canonical_root() {
    use std::os::windows::ffi::OsStrExt as _;

    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("SKILL.md"), "entrypoint").unwrap();
    let mut parent = directory.path().to_path_buf();
    while parent.join("guide.md").as_os_str().encode_wide().count() <= 260 {
        parent.push("d".repeat(80));
    }
    fs::create_dir_all(&parent).unwrap();
    let guide = parent.join("guide.md");
    fs::write(&guide, "long support").unwrap();
    let canonical = fs::canonicalize(&guide).unwrap();
    assert!(
        canonical.as_os_str().encode_wide().count() > 260,
        "the fixture must exceed MAX_PATH to keep its verbatim spelling"
    );

    let frozen = frozen_skill_package(directory.path(), "entrypoint", false).unwrap();
    assert_eq!(
        frozen.read_frozen_path(&canonical).as_deref(),
        Some(b"long support".as_slice())
    );
    assert!(frozen.load_frozen_supporting_file(&canonical).is_some());
}

#[cfg(any(unix, windows))]
#[test]
fn frozen_navigation_refuses_a_symlink_to_the_same_frozen_file() {
    let directory = tempfile::tempdir().unwrap();
    let skill = directory.path().join("SKILL.md");
    let guide = directory.path().join("guide.md");
    fs::write(&skill, "entrypoint").unwrap();
    fs::write(&guide, "frozen support").unwrap();
    let frozen = frozen_skill_package(directory.path(), "entrypoint", false).unwrap();

    let external = tempfile::tempdir().unwrap();
    let same_object = external.path().join("same-object.md");
    fs::hard_link(&guide, &same_object).unwrap();
    fs::remove_file(&guide).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&same_object, &guide).unwrap();
    #[cfg(windows)]
    if let Err(error) = std::os::windows::fs::symlink_file(&same_object, &guide) {
        eprintln!("skipping frozen navigation leaf-symlink fixture: {error}");
        return;
    }

    assert!(frozen.read_frozen_path(&guide).is_none());
    assert!(frozen.load_frozen_supporting_file(&guide).is_none());
}
