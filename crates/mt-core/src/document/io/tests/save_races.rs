#[cfg(windows)]
use sha2::{Digest, Sha256};

use crate::test_faults as faults;

use super::*;

#[test]
fn external_change_blocks_a_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"original\n");
    let file = load(&path).unwrap();

    // An agent rewrites the file behind our back.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&path, b"rewritten by an agent, much longer than before\n").unwrap();

    let err = save(&file, "my edit\n", false).unwrap_err();
    assert!(matches!(err, SaveError::Conflict));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "rewritten by an agent, much longer than before\n",
        "the external change must survive"
    );
}

#[test]
fn same_length_rewrite_with_restored_mtime_blocks_a_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"original\n");
    let file = load(&path).unwrap();
    let original_modified = std::fs::metadata(&path).unwrap().modified().unwrap();

    std::fs::write(&path, b"changed!\n").unwrap();
    let handle = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    handle
        .set_times(std::fs::FileTimes::new().set_modified(original_modified))
        .unwrap();
    drop(handle);
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        original_modified,
        "the test must neutralize the stamp optimization"
    );

    assert!(matches!(
        save(&file, "my edit\n", false),
        Err(SaveError::Conflict)
    ));
    assert_eq!(std::fs::read(&path).unwrap(), b"changed!\n");
}

#[cfg(windows)]
#[test]
fn same_bytes_and_mtime_path_replacement_blocks_a_save_by_object_identity() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"original\n");
    let file = load(&path).unwrap();
    let original_id = file
        .stamp
        .object_id
        .expect("a normal Windows file must provide an object identity");
    let original_modified = file.stamp.modified.expect("test file has an mtime");

    // Keep the first object alive under another name, then recreate the
    // original path with byte-for-byte identical data and its old mtime.
    let preserved_original = dir.path().join("original-aside.md");
    std::fs::rename(&path, &preserved_original).unwrap();
    std::fs::write(&path, b"original\n").unwrap();
    let replacement = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    replacement
        .set_times(std::fs::FileTimes::new().set_modified(original_modified))
        .unwrap();
    drop(replacement);

    let replacement_stamp = FileStamp::of(&path).unwrap();
    assert_eq!(replacement_stamp.digest, file.stamp.digest);
    assert_eq!(replacement_stamp.len, file.stamp.len);
    assert_eq!(replacement_stamp.modified, file.stamp.modified);
    assert_ne!(
        replacement_stamp
            .object_id
            .expect("a normal Windows file must provide an object identity"),
        original_id
    );

    assert!(matches!(
        save(&file, "my edit\n", false),
        Err(SaveError::Conflict)
    ));
    assert_eq!(std::fs::read(&path).unwrap(), b"original\n");
}

#[test]
fn forced_save_overwrites_after_the_user_decides() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"original\n");
    let file = load(&path).unwrap();
    std::fs::write(&path, b"external change\n").unwrap();

    save(&file, "my edit\n", true).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "my edit\n");
}

#[cfg(windows)]
#[test]
fn post_approval_regular_rewrite_is_rejected_before_commit() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"original\n");
    let file = load(&path).unwrap();
    std::fs::write(&path, b"approved external version\n").unwrap();
    let external = b"newer external writer\n";
    let editor = "my exact editor text\n";
    let rewritten_path = path.clone();
    faults::install(&faults::SAVE_COMMIT, move |()| {
        std::fs::write(rewritten_path, external).unwrap()
    });

    let error = save(&file, editor, true).unwrap_err();
    assert!(matches!(error, SaveError::Conflict));
    assert_eq!(std::fs::read(&path).unwrap(), external);
    assert!(
        std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .all(|entry| entry.file_name() == "a.md"),
        "a pre-commit rejection must not leave a staged editor version behind"
    );
}

#[cfg(windows)]
#[test]
fn post_commit_regular_path_replacement_is_not_reported_as_a_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"original\n");
    let file = load(&path).unwrap();
    let replaced_path = path.clone();
    faults::install(&faults::SAVE_POST_COMMIT, move |()| {
        let aside = replaced_path.with_extension("committed-by-markturbo");
        std::fs::rename(&replaced_path, aside).unwrap();
        std::fs::write(&replaced_path, b"external after commit\n").unwrap();
    });

    let error = save(&file, "editor text\n", false).unwrap_err();
    let SaveError::ConcurrentCommit {
        preserved_paths,
        outcome,
    } = error
    else {
        panic!("a post-commit replacement must not report success");
    };
    assert_eq!(outcome, ConcurrentCommitOutcome::Indeterminate);
    assert_eq!(std::fs::read(&path).unwrap(), b"external after commit\n");
    assert!(preserved_paths.contains(&file.path));
}

#[cfg(any(target_os = "windows", unix))]
#[test]
fn post_commit_symlink_retarget_is_not_reported_as_a_save() {
    let dir = tempfile::tempdir().unwrap();
    let target = write_file(dir.path(), "target-a.md", b"old\n");
    let alternate = write_file(dir.path(), "target-b.md", b"other\n");
    let link = dir.path().join("linked.md");

    #[cfg(target_os = "windows")]
    if let Err(err) = std::os::windows::fs::symlink_file(&target, &link) {
        eprintln!("skipping file-symlink test: {err}");
        return;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let file = load(&link).unwrap();
    let retargeted_link = link.clone();
    #[cfg(windows)]
    let retarget_failure = std::rc::Rc::new(std::cell::RefCell::new(None));
    #[cfg(windows)]
    let retarget_failure_for_hook = retarget_failure.clone();
    faults::install(&faults::SAVE_POST_COMMIT, move |()| {
        #[cfg(windows)]
        {
            let error = std::fs::remove_file(&retargeted_link)
                .expect_err("the guarded link must reject a post-commit retarget");
            *retarget_failure_for_hook.borrow_mut() = Some(error.kind());
        }
        #[cfg(unix)]
        {
            std::fs::remove_file(&retargeted_link).unwrap();
            std::os::unix::fs::symlink(&alternate, &retargeted_link).unwrap();
        }
    });

    #[cfg(windows)]
    {
        save(&file, "editor text\n", false).unwrap();
        assert!(
            retarget_failure.borrow().is_some(),
            "the guarded link must reject the retarget attempt"
        );
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"editor text\n");
        assert_eq!(std::fs::read(&link).unwrap(), b"editor text\n");
        assert_eq!(std::fs::read(&alternate).unwrap(), b"other\n");
    }

    #[cfg(unix)]
    let error = save(&file, "editor text\n", false).unwrap_err();
    #[cfg(unix)]
    let SaveError::ConcurrentCommit {
        preserved_paths,
        outcome,
    } = error
    else {
        panic!("a post-commit retarget must not report success");
    };
    #[cfg(unix)]
    assert_eq!(outcome, ConcurrentCommitOutcome::Indeterminate);
    #[cfg(unix)]
    assert_eq!(std::fs::read(&target).unwrap(), b"editor text\n");
    #[cfg(unix)]
    assert_eq!(std::fs::read(&link).unwrap(), b"other\n");
    #[cfg(unix)]
    assert!(preserved_paths.contains(&link));
    #[cfg(unix)]
    assert!(
        preserved_paths
            .iter()
            .any(|path| std::fs::read(path).is_ok_and(|bytes| bytes == b"editor text\n")),
        "the committed target must be one of the reported paths: {preserved_paths:?}"
    );
}

#[cfg(any(target_os = "windows", unix))]
#[test]
fn pre_commit_symlink_retarget_is_rejected_before_mutating_the_original_target() {
    let dir = tempfile::tempdir().unwrap();
    let target = write_file(dir.path(), "target-a.md", b"old\n");
    let alternate = write_file(dir.path(), "target-b.md", b"other\n");
    let link = dir.path().join("linked.md");

    #[cfg(target_os = "windows")]
    if let Err(err) = std::os::windows::fs::symlink_file(&target, &link) {
        eprintln!("skipping file-symlink test: {err}");
        return;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let file = load(&link).unwrap();
    let retargeted_link = link.clone();
    faults::install(&faults::SAVE_COMMIT, move |()| {
        std::fs::remove_file(&retargeted_link).unwrap();
        #[cfg(target_os = "windows")]
        std::os::windows::fs::symlink_file(&alternate, &retargeted_link).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&alternate, &retargeted_link).unwrap();
    });

    let error = save(&file, "editor text\n", false).unwrap_err();
    assert!(matches!(error, SaveError::SourceIdentityChanged));
    assert_eq!(std::fs::read(&target).unwrap(), b"old\n");
    assert_eq!(std::fs::read(&link).unwrap(), b"other\n");
}

#[cfg(windows)]
#[test]
fn reservation_failure_reports_the_still_existing_placeholder() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"original\n");
    let file = load(&path).unwrap();
    faults::install(&faults::SAVE_RESERVATION, |_| {
        Err(std::io::Error::other(
            "injected placeholder deletion failure",
        ))
    });

    let error = save(&file, "editor text\n", false).unwrap_err();
    let SaveError::ConcurrentCommit {
        preserved_paths,
        outcome,
    } = error
    else {
        panic!("an unremoved reservation must be reported");
    };
    assert_eq!(outcome, ConcurrentCommitOutcome::Indeterminate);
    assert!(
        preserved_paths.iter().any(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(".markturbo-backup-"))
                && path.exists()
        }),
        "the residual placeholder must be retained and reported: {preserved_paths:?}"
    );
}

#[cfg(windows)]
#[test]
fn normal_and_explicit_overwrite_verify_the_returned_stamp_and_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"original\n");
    let file = load(&path).unwrap();

    let normal = save(&file, "normal\n", false).unwrap();
    assert_eq!(normal, FileStamp::of(&path).unwrap());
    let normal_digest: [u8; 32] = Sha256::digest(b"normal\n").into();
    assert_eq!(normal.digest, normal_digest);
    assert!(normal.object_id.is_some());
    assert!(
        std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .all(|entry| entry.file_name() == "a.md"),
        "a successful normal save must clean its temp and backup"
    );

    std::fs::write(&path, b"external\n").unwrap();
    let overwrite = save(&file, "overwritten\n", true).unwrap();
    assert_eq!(overwrite, FileStamp::of(&path).unwrap());
    let overwrite_digest: [u8; 32] = Sha256::digest(b"overwritten\n").into();
    assert_eq!(overwrite.digest, overwrite_digest);
    assert!(overwrite.object_id.is_some());
    assert!(
        std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .all(|entry| entry.file_name() == "a.md"),
        "a successful explicit overwrite must clean its temp and backup"
    );
}

#[test]
fn saving_an_unchanged_file_succeeds_and_updates_the_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"one\n");
    let mut file = load(&path).unwrap();

    let new_stamp = save(&file, "one\ntwo\n", false).unwrap();
    file.stamp = new_stamp;
    // A second save with the refreshed stamp must not report a conflict.
    save(&file, "one\ntwo\nthree\n", false).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\nthree\n");
}

#[test]
fn no_temp_file_is_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"x\n");
    let file = load(&path).unwrap();
    save(&file, "y\n", false).unwrap();

    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != "a.md")
        .collect();
    assert!(leftovers.is_empty(), "found {leftovers:?}");
}

#[test]
fn deleted_file_requires_an_explicit_recreate_decision() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"x\n");
    let file = load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();

    assert!(save(&file, "restored\n", false).is_err());
    assert!(
        !path.exists(),
        "ordinary Save must not resurrect the old path"
    );
}

#[test]
fn an_explicit_recreate_decision_restores_a_deleted_regular_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"x\n");
    let file = load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();

    let recreate = SaveAuthorization::normal()
        .authorize_missing_recreation(&file)
        .unwrap();
    save_with(&file, "restored\n", &recreate).unwrap();

    assert_eq!(std::fs::read_to_string(path).unwrap(), "restored\n");
}

#[test]
fn recreate_never_overwrites_a_path_that_reappeared_after_the_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"original\n");
    let file = load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let recreate = SaveAuthorization::normal()
        .authorize_missing_recreation(&file)
        .unwrap();
    let reappeared_path = path.clone();
    faults::install(&faults::SAVE_COMMIT, move |()| {
        std::fs::write(reappeared_path, "external\n").unwrap()
    });

    let error = save_with(&file, "my edit\n", &recreate).unwrap_err();

    assert!(matches!(error, SaveError::Conflict));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "external\n");
}

#[cfg(any(target_os = "windows", unix))]
#[test]
fn saving_through_a_symbolic_link_preserves_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let target = write_file(dir.path(), "AGENTS.md", b"old\n");
    let link = dir.path().join("CLAUDE.md");

    #[cfg(target_os = "windows")]
    if let Err(err) = std::os::windows::fs::symlink_file(&target, &link) {
        eprintln!("skipping file-symlink test: {err}");
        return;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let file = load(&link).unwrap();
    save(&file, "new\n", false).unwrap();

    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "Save must not replace the link with a regular file"
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "new\n");
}

#[cfg(any(target_os = "windows", unix))]
#[test]
fn a_missing_symbolic_link_target_is_never_recreated_implicitly() {
    let dir = tempfile::tempdir().unwrap();
    let target = write_file(dir.path(), "AGENTS.md", b"old\n");
    let link = dir.path().join("CLAUDE.md");

    #[cfg(target_os = "windows")]
    if let Err(err) = std::os::windows::fs::symlink_file(&target, &link) {
        eprintln!("skipping file-symlink test: {err}");
        return;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let file = load(&link).unwrap();
    std::fs::remove_file(&target).unwrap();
    let error = save_with(&file, "new\n", &SaveAuthorization::normal()).unwrap_err();

    assert!(matches!(error, SaveError::SourceIdentityChanged));
    assert!(!target.exists());
    assert!(
        std::fs::symlink_metadata(link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}
