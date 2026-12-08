#[cfg(unix)]
use crate::test_faults as faults;

use super::*;

#[test]
fn skill_load_captures_origin_while_ordinary_documents_remain_unbound() {
    let directory = tempfile::tempdir().unwrap();
    let skill = write_file(directory.path(), "SKILL.md", b"entrypoint\n");
    let loaded_skill = load(&skill).unwrap();
    let origin = loaded_skill
        .skill_origin()
        .expect("loaded Skill has an origin");
    assert_eq!(
        origin.canonical_root(),
        std::fs::canonicalize(directory.path()).unwrap()
    );

    let ordinary = write_file(directory.path(), "notes.md", b"ordinary\n");
    assert!(load(&ordinary).unwrap().skill_origin().is_none());
}

#[cfg(unix)]
#[test]
fn skill_origin_failure_keeps_text_editable_for_a_symlinked_root_leaf() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let actual_root = directory.path().join("actual");
    std::fs::create_dir(&actual_root).unwrap();
    write_file(&actual_root, "SKILL.md", b"still editable\n");
    let linked_root = directory.path().join("linked-root");
    symlink(&actual_root, &linked_root).unwrap();

    let loaded = load(&linked_root.join("SKILL.md")).unwrap();
    assert_eq!(loaded.text, "still editable\n");
    assert!(loaded.skill_origin().is_none());
}

#[cfg(any(unix, windows))]
#[test]
fn skill_save_rejects_a_retargeted_ancestor_before_writing_the_alternate_root() {
    let directory = tempfile::tempdir().unwrap();
    let original_tree = directory.path().join("original");
    let alternate_tree = directory.path().join("alternate");
    let original_skill_root = original_tree.join("skill");
    let alternate_skill_root = alternate_tree.join("skill");
    std::fs::create_dir_all(&original_skill_root).unwrap();
    std::fs::create_dir_all(&alternate_skill_root).unwrap();
    let original_skill = write_file(&original_skill_root, "SKILL.md", b"original\n");
    let alternate_skill = alternate_skill_root.join("SKILL.md");
    std::fs::hard_link(&original_skill, &alternate_skill).unwrap();

    let alias = directory.path().join("alias");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&original_tree, &alias).unwrap();
    #[cfg(windows)]
    let uses_symlink = if std::os::windows::fs::symlink_dir(&original_tree, &alias).is_ok() {
        true
    } else {
        std::fs::rename(&original_tree, &alias).unwrap();
        false
    };
    let loaded = load(&alias.join("skill/SKILL.md")).unwrap();
    assert!(loaded.skill_origin().is_some());

    #[cfg(unix)]
    {
        std::fs::remove_file(&alias).unwrap();
        std::os::unix::fs::symlink(&alternate_tree, &alias).unwrap();
    }
    #[cfg(windows)]
    if uses_symlink {
        std::fs::remove_dir(&alias).unwrap();
        std::os::windows::fs::symlink_dir(&alternate_tree, &alias).unwrap();
    } else {
        std::fs::rename(&alias, directory.path().join("retained-original")).unwrap();
        std::fs::rename(&alternate_tree, &alias).unwrap();
    }

    assert!(matches!(
        save_with(
            &loaded,
            "must not overwrite alternate\n",
            &SaveAuthorization::normal()
        ),
        Err(SaveError::SourceIdentityChanged)
    ));
    assert_eq!(
        std::fs::read(alias.join("skill/SKILL.md")).unwrap(),
        b"original\n"
    );
}

#[cfg(unix)]
#[test]
fn relocated_skill_root_never_reports_stale_preservation_paths() {
    let directory = tempfile::tempdir().unwrap();
    let original_tree = directory.path().join("original");
    let alternate_tree = directory.path().join("alternate");
    let original_skill_root = original_tree.join("skill");
    let alternate_skill_root = alternate_tree.join("skill");
    std::fs::create_dir_all(&original_skill_root).unwrap();
    std::fs::create_dir_all(&alternate_skill_root).unwrap();
    let original_skill = write_file(&original_skill_root, "SKILL.md", b"original\n");
    let alternate_skill = alternate_skill_root.join("SKILL.md");
    std::fs::hard_link(&original_skill, &alternate_skill).unwrap();
    let loaded = load(&original_skill).unwrap();
    let late_writer_directory = tempfile::tempdir().unwrap();
    let late_writer = write_file(late_writer_directory.path(), "late.md", b"late writer\n");
    let original_tree_for_hook = original_tree.clone();
    let alternate_tree_for_hook = alternate_tree.clone();
    let retained_tree = directory.path().join("retained-original");
    let retained_tree_for_hook = retained_tree.clone();
    let late_writer_for_hook = late_writer.clone();
    faults::install(&faults::SAVE_POST_COMMIT, move |()| {
        std::fs::rename(&original_tree_for_hook, &retained_tree_for_hook).unwrap();
        std::fs::rename(&alternate_tree_for_hook, &original_tree_for_hook).unwrap();
        std::fs::rename(
            &late_writer_for_hook,
            retained_tree_for_hook.join("skill/SKILL.md"),
        )
        .unwrap();
    });

    let error = save_with(&loaded, "editor version\n", &SaveAuthorization::normal()).unwrap_err();
    let SaveError::ConcurrentCommit {
        preserved_paths, ..
    } = error
    else {
        panic!("post-commit root relocation must be reported as indeterminate")
    };
    assert!(preserved_paths.is_empty());
    assert_eq!(
        std::fs::read(original_tree.join("skill/SKILL.md")).unwrap(),
        b"original\n"
    );
    assert_eq!(
        std::fs::read(retained_tree.join("skill/SKILL.md")).unwrap(),
        b"late writer\n"
    );
    assert!(
        std::fs::read_dir(retained_tree.join("skill"))
            .unwrap()
            .any(|entry| {
                let entry = entry.unwrap();
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".markturbo-editor-")
                    && std::fs::read(entry.path()).is_ok_and(|bytes| bytes == b"editor version\n")
            })
    );
}

#[cfg(unix)]
#[test]
fn normal_skill_save_rechecks_the_loaded_entrypoint_identity_before_commit() {
    let directory = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let skill = write_file(directory.path(), "SKILL.md", b"same source\n");
    let identical = write_file(external.path(), "same.md", b"same source\n");
    let loaded = load(&skill).unwrap();
    let skill_for_hook = skill.clone();
    faults::install(&faults::SAVE_COMMIT, move |()| {
        std::fs::remove_file(&skill_for_hook).unwrap();
        std::fs::hard_link(&identical, &skill_for_hook).unwrap();
    });

    assert!(matches!(
        save_with(&loaded, "changed\n", &SaveAuthorization::normal()),
        Err(SaveError::SourceIdentityChanged)
    ));
    assert_eq!(std::fs::read(&skill).unwrap(), b"same source\n");
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
fn preserved_path_with_bytes(paths: &[PathBuf], expected: &[u8]) -> PathBuf {
    paths
        .iter()
        .find(|path| std::fs::read(path).is_ok_and(|bytes| bytes == expected))
        .cloned()
        .expect("the exact file bytes must remain at a reported preserved path")
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
#[test]
fn skill_save_preserves_destination_replaced_after_the_final_precheck() {
    let directory = tempfile::tempdir().unwrap();
    let skill = write_file(directory.path(), "SKILL.md", b"loaded version\n");
    let loaded = load(&skill).unwrap();
    let external_directory = tempfile::tempdir().unwrap();
    let external = write_file(
        external_directory.path(),
        "writer.md",
        b"concurrent version\n",
    );
    let external_identity =
        skill_object_identity(&std::fs::File::open(&external).unwrap()).unwrap();
    let skill_for_hook = skill.clone();
    let external_for_hook = external.clone();
    let editor_identity = std::rc::Rc::new(std::cell::Cell::new(None));
    let editor_identity_for_hook = editor_identity.clone();
    faults::install(&faults::SKILL_BEFORE_EXCHANGE, move |(_, staged_path)| {
        let staged = std::fs::File::open(&staged_path).unwrap();
        editor_identity_for_hook.set(Some(skill_object_identity(&staged).unwrap()));
        std::fs::rename(&external_for_hook, &skill_for_hook).unwrap();
    });

    let error = save_with(&loaded, "editor version\n", &SaveAuthorization::normal()).unwrap_err();
    let SaveError::ConcurrentCommit {
        preserved_paths, ..
    } = error
    else {
        panic!("race must be reported as an indeterminate commit")
    };
    let writer_path = preserved_path_with_bytes(&preserved_paths, b"concurrent version\n");
    let editor_path = preserved_path_with_bytes(&preserved_paths, b"editor version\n");
    assert_eq!(
        skill_object_identity(&std::fs::File::open(writer_path).unwrap()).unwrap(),
        external_identity
    );
    assert_eq!(
        skill_object_identity(&std::fs::File::open(editor_path).unwrap()).unwrap(),
        editor_identity.get().unwrap()
    );
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
#[test]
fn skill_save_preserves_in_place_writer_bytes_after_the_final_precheck() {
    let directory = tempfile::tempdir().unwrap();
    let skill = write_file(directory.path(), "SKILL.md", b"loaded version\n");
    let loaded = load(&skill).unwrap();
    let skill_for_hook = skill.clone();
    faults::install(&faults::SKILL_BEFORE_EXCHANGE, move |(_, _)| {
        std::fs::write(&skill_for_hook, b"concurrent in-place version\n").unwrap();
    });

    let error = save_with(&loaded, "editor version\n", &SaveAuthorization::normal()).unwrap_err();
    let SaveError::ConcurrentCommit {
        preserved_paths, ..
    } = error
    else {
        panic!("in-place writer must be detected before replacement")
    };
    assert_eq!(
        std::fs::read(&skill).unwrap(),
        b"concurrent in-place version\n"
    );
    assert!(
        preserved_paths
            .iter()
            .any(|path| { std::fs::read(path).is_ok_and(|bytes| bytes == b"editor version\n") })
    );
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
#[test]
fn skill_save_preserves_editor_bytes_when_the_staged_name_is_substituted() {
    let directory = tempfile::tempdir().unwrap();
    let skill = write_file(directory.path(), "SKILL.md", b"loaded version\n");
    let loaded = load(&skill).unwrap();
    let staged_substitute = directory.path().join("attacker-file.md");
    let editor_identity = std::rc::Rc::new(std::cell::Cell::new(None));
    let editor_identity_for_hook = editor_identity.clone();
    let substitute_for_hook = staged_substitute.clone();
    faults::install(&faults::SKILL_BEFORE_EXCHANGE, move |(_, staged_path)| {
        let staged = std::fs::File::open(&staged_path).unwrap();
        editor_identity_for_hook.set(Some(skill_object_identity(&staged).unwrap()));
        std::fs::rename(&staged_path, &substitute_for_hook).unwrap();
        std::fs::write(&staged_path, b"substituted staged name\n").unwrap();
    });

    let error = save_with(&loaded, "editor version\n", &SaveAuthorization::normal()).unwrap_err();
    let SaveError::ConcurrentCommit {
        preserved_paths, ..
    } = error
    else {
        panic!("substituted staged name must fail closed")
    };
    let editor_path = preserved_path_with_bytes(&preserved_paths, b"editor version\n");
    assert_eq!(
        skill_object_identity(&std::fs::File::open(editor_path).unwrap()).unwrap(),
        editor_identity.get().unwrap()
    );
    assert_eq!(std::fs::read(&skill).unwrap(), b"loaded version\n");
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
#[test]
fn unsupported_skill_exchange_does_not_fall_back_to_rename() {
    let directory = tempfile::tempdir().unwrap();
    let skill = write_file(directory.path(), "SKILL.md", b"loaded version\n");
    let loaded = load(&skill).unwrap();
    faults::force_skill_exchange_unsupported();

    let error = save_with(&loaded, "editor version\n", &SaveAuthorization::normal()).unwrap_err();
    let SaveError::ConcurrentCommit {
        preserved_paths, ..
    } = error
    else {
        panic!("unsupported exchange must retain both versions and fail closed")
    };
    assert_eq!(std::fs::read(&skill).unwrap(), b"loaded version\n");
    assert!(
        preserved_paths
            .iter()
            .any(|path| { std::fs::read(path).is_ok_and(|bytes| bytes == b"editor version\n") })
    );
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
#[test]
fn skill_recreation_does_not_clobber_a_creator_after_precheck() {
    let directory = tempfile::tempdir().unwrap();
    let skill = write_file(directory.path(), "SKILL.md", b"loaded version\n");
    let loaded = load(&skill).unwrap();
    std::fs::remove_file(&skill).unwrap();
    let recreate = SaveAuthorization::normal()
        .authorize_missing_recreation(&loaded)
        .unwrap();
    let skill_for_hook = skill.clone();
    faults::install(&faults::SKILL_BEFORE_EXCHANGE, move |(_, _)| {
        std::fs::write(&skill_for_hook, b"concurrent creator\n").unwrap();
    });

    let error = save_with(&loaded, "editor version\n", &recreate).unwrap_err();
    let SaveError::ConcurrentCommit {
        preserved_paths, ..
    } = error
    else {
        panic!("create-only link must not replace a concurrent entry")
    };
    assert_eq!(std::fs::read(&skill).unwrap(), b"concurrent creator\n");
    assert!(
        preserved_paths
            .iter()
            .any(|path| { std::fs::read(path).is_ok_and(|bytes| bytes == b"editor version\n") })
    );
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
#[test]
fn skill_save_keeps_recovery_until_outer_post_commit_verification() {
    let directory = tempfile::tempdir().unwrap();
    let skill = write_file(directory.path(), "SKILL.md", b"loaded version\n");
    let external_directory = tempfile::tempdir().unwrap();
    let external = write_file(external_directory.path(), "writer.md", b"late writer\n");
    let skill_for_hook = skill.clone();
    let external_for_hook = external.clone();
    faults::install(&faults::SAVE_POST_COMMIT, move |()| {
        std::fs::rename(&external_for_hook, &skill_for_hook).unwrap();
    });
    let loaded = load(&skill).unwrap();

    let error = save_with(&loaded, "editor version\n", &SaveAuthorization::normal()).unwrap_err();
    let SaveError::ConcurrentCommit {
        preserved_paths, ..
    } = error
    else {
        panic!("post-commit writer must leave a stale result and retained versions")
    };
    assert_eq!(std::fs::read(&skill).unwrap(), b"late writer\n");
    assert!(
        preserved_paths
            .iter()
            .any(|path| { std::fs::read(path).is_ok_and(|bytes| bytes == b"editor version\n") })
    );
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
#[test]
fn skill_save_keeps_recovery_when_a_writer_arrives_before_cleanup() {
    let directory = tempfile::tempdir().unwrap();
    let skill = write_file(directory.path(), "SKILL.md", b"loaded version\n");
    let external_directory = tempfile::tempdir().unwrap();
    let external = write_file(
        external_directory.path(),
        "writer.md",
        b"late cleanup writer\n",
    );
    let external_for_hook = external.clone();
    let skill_parent_for_hook = directory.path().to_path_buf();
    faults::install(&faults::SKILL_BEFORE_CLEANUP, move |_| {
        std::fs::rename(&external_for_hook, skill_parent_for_hook.join("SKILL.md")).unwrap();
    });
    let loaded = load(&skill).unwrap();

    let error = save_with(&loaded, "editor version\n", &SaveAuthorization::normal()).unwrap_err();
    let SaveError::ConcurrentCommit {
        preserved_paths, ..
    } = error
    else {
        panic!("cleanup-window writer must preserve the staged editor version")
    };
    assert_eq!(std::fs::read(&skill).unwrap(), b"late cleanup writer\n");
    assert!(
        preserved_paths
            .iter()
            .any(|path| { std::fs::read(path).is_ok_and(|bytes| bytes == b"editor version\n") })
    );
}

#[test]
fn successful_skill_save_refreshes_only_an_existing_origin() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "SKILL.md", b"before\n");
    let loaded = load(&path).unwrap();
    let original_origin = loaded.skill_origin().unwrap().clone();

    let saved = save_with(&loaded, "after\n", &SaveAuthorization::normal()).unwrap();

    let refreshed = saved
        .skill_origin
        .as_ref()
        .expect("a valid in-place save refreshes its existing origin");
    assert_eq!(refreshed.root_identity(), original_origin.root_identity());
    assert_eq!(refreshed.entrypoint_stamp(), &saved.stamp);

    let mut unbound = load(&path).unwrap();
    unbound.skill_origin = None;
    let saved_unbound = save_with(&unbound, "again\n", &SaveAuthorization::normal()).unwrap();
    assert!(saved_unbound.skill_origin.is_none());
}
