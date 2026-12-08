use crate::test_faults as faults;

use super::*;

#[test]
fn save_as_writes_a_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.md");
    let saved = save_as(&path, "content\n", Newline::Lf, false).unwrap();
    assert_eq!(saved.path, crate::workspace::long_path(&path));
    assert_eq!(saved.text, "content\n");
    assert_eq!(saved.stamp, FileStamp::of(&path).unwrap());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "content\n");
}

#[cfg(windows)]
#[test]
fn load_and_save_as_keep_a_verbatim_trailing_dot_path_distinct() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let real = root.join("note");
    std::fs::write(&real, b"real\n").unwrap();
    let dotted = root.join("note.");

    let error = load(&dotted).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);

    let saved = save_as(&dotted, "dotted\n", Newline::Lf, false).unwrap();
    assert_eq!(saved.path, dotted);
    assert_eq!(std::fs::read(&dotted).unwrap(), b"dotted\n");
    assert_eq!(std::fs::read(&real).unwrap(), b"real\n");
}

#[test]
fn save_as_captures_a_new_skill_origin_from_the_committed_source() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("SKILL.md");

    let saved = save_as(&path, "saved skill\n", Newline::Lf, false).unwrap();

    let origin = saved
        .skill_origin()
        .expect("Save As binds its new Skill source");
    assert_eq!(origin.entrypoint_stamp(), &saved.stamp);
    assert_eq!(
        origin.canonical_root(),
        std::fs::canonicalize(dir.path()).unwrap()
    );
}

#[cfg(windows)]
fn short_path(path: &Path) -> Option<PathBuf> {
    use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;
    use windows::core::PCWSTR;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut buffer = vec![0u16; wide.len()];
    loop {
        // SAFETY: `wide` is NUL-terminated and `buffer` is a live buffer whose length is passed in.
        let written = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buffer)) };
        if written == 0 {
            return None;
        }
        if (written as usize) < buffer.len() {
            buffer.truncate(written as usize);
            return Some(std::ffi::OsString::from_wide(&buffer).into());
        }
        buffer.resize(written as usize + 1, 0);
    }
}

#[cfg(windows)]
#[test]
fn save_as_through_a_short_parent_keeps_frozen_supporting_reads() {
    use crate::agent_artifacts::package::{
        ReviewRequestBuildRequest, ReviewTarget, build_review_request,
    };
    use crate::review::{ArtifactLens, SourceSnapshot};
    use crate::workspace::long_path;

    let directory = tempfile::tempdir().unwrap();
    let long = directory
        .path()
        .join("a-long-workspace-name-for-an-8-3-alias");
    std::fs::create_dir(&long).unwrap();
    std::fs::write(long.join("guide.md"), "first\n").unwrap();
    let Some(short) = short_path(&long) else {
        eprintln!(
            "skipping short-name test: no 8.3 alias for {}",
            long.display()
        );
        return;
    };
    if short == long {
        eprintln!(
            "skipping short-name test: no 8.3 alias for {}",
            long.display()
        );
        return;
    }

    let short_skill = short.join("SKILL.md");
    let saved = save_as(&short_skill, "saved entrypoint", Newline::Lf, false).unwrap();
    let (_, frozen) = build_review_request(
        ReviewRequestBuildRequest::new(
            ReviewTarget::Document,
            ArtifactLens::AgentSkill,
            Some(&saved.path),
            &saved.text,
            None,
            SourceSnapshot::default(),
            false,
        )
        .with_skill_origin(saved.skill_origin()),
    )
    .unwrap()
    .into_parts();
    let frozen = frozen.expect("Agent Skill request owns its frozen package");

    for candidate in [short.join("guide.md"), long.join("guide.md")] {
        assert_eq!(
            frozen.read_frozen_path(&candidate).as_deref(),
            Some(b"first\n".as_slice()),
            "frozen read through {}",
            candidate.display()
        );
        assert!(
            frozen.load_frozen_supporting_file(&candidate).is_some(),
            "frozen supporting load through {}",
            candidate.display()
        );
    }
    assert_eq!(saved.path, long_path(&short_skill));
}

#[test]
fn save_as_refuses_an_existing_destination_without_modifying_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "existing.md", b"external bytes\xFF\n");

    let error = save_as(&path, "editor text\n", Newline::Lf, false).unwrap_err();

    assert!(matches!(error, SaveError::DestinationExists));
    assert_eq!(std::fs::read(&path).unwrap(), b"external bytes\xFF\n");
}

#[cfg(any(target_os = "windows", unix))]
#[test]
fn save_as_refuses_an_existing_symbolic_link_without_modifying_its_target() {
    let dir = tempfile::tempdir().unwrap();
    let target = write_file(dir.path(), "target.md", b"external version\n");
    let link = dir.path().join("existing.md");

    #[cfg(target_os = "windows")]
    if let Err(error) = std::os::windows::fs::symlink_file(&target, &link) {
        eprintln!("skipping file-symlink test: {error}");
        return;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let error = save_as(&link, "editor text\n", Newline::Lf, false).unwrap_err();

    assert!(matches!(error, SaveError::DestinationExists));
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"external version\n");
}

#[test]
fn save_as_confirmation_can_be_cancelled_without_mutating_the_destination() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "existing.md", b"external version\n");

    let error = save_as(&path, "editor text\n", Newline::Lf, false).unwrap_err();

    assert!(matches!(error, SaveError::DestinationExists));
    // A cancelled confirmation deliberately does not call `overwrite_as`.
    assert_eq!(std::fs::read(&path).unwrap(), b"external version\n");
}

#[test]
fn overwrite_as_replaces_an_existing_destination() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "existing.md", b"external version\n");

    let saved = overwrite_as(&path, "editor text\n", Newline::Lf, false).unwrap();

    assert_eq!(saved.path, crate::workspace::long_path(&path));
    assert_eq!(std::fs::read(&path).unwrap(), b"editor text\n");
}

#[test]
fn overwrite_as_authorization_refuses_a_destination_changed_while_confirming() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "existing.md", b"version shown in the prompt\n");
    let authorization = SaveAsOverwriteAuthorization::capture(&path).unwrap();
    std::fs::write(&path, b"later external version\n").unwrap();

    let error =
        overwrite_as_authorized(&authorization, "editor text\n", Newline::Lf, false).unwrap_err();

    assert!(matches!(error, SaveError::Conflict));
    assert_eq!(std::fs::read(&path).unwrap(), b"later external version\n");
}

#[test]
fn overwrite_as_authorization_refuses_a_destination_removed_while_confirming() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "existing.md", b"version shown in the prompt\n");
    let authorization = SaveAsOverwriteAuthorization::capture(&path).unwrap();
    std::fs::remove_file(&path).unwrap();

    let error =
        overwrite_as_authorized(&authorization, "editor text\n", Newline::Lf, false).unwrap_err();

    assert!(matches!(error, SaveError::Conflict));
    assert!(!path.exists());
}

#[cfg(any(target_os = "windows", unix))]
#[test]
fn overwrite_as_authorization_refuses_a_symlink_retargeted_while_confirming() {
    let dir = tempfile::tempdir().unwrap();
    let target = write_file(dir.path(), "target-a.md", b"version shown in the prompt\n");
    let alternate = write_file(dir.path(), "target-b.md", b"other version\n");
    let link = dir.path().join("existing.md");

    #[cfg(target_os = "windows")]
    if let Err(error) = std::os::windows::fs::symlink_file(&target, &link) {
        eprintln!("skipping file-symlink test: {error}");
        return;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let authorization = SaveAsOverwriteAuthorization::capture(&link).unwrap();
    std::fs::remove_file(&link).unwrap();
    #[cfg(target_os = "windows")]
    std::os::windows::fs::symlink_file(&alternate, &link).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&alternate, &link).unwrap();

    let error =
        overwrite_as_authorized(&authorization, "editor text\n", Newline::Lf, false).unwrap_err();

    assert!(matches!(error, SaveError::Conflict));
    assert_eq!(
        std::fs::read(&target).unwrap(),
        b"version shown in the prompt\n"
    );
    assert_eq!(std::fs::read(&alternate).unwrap(), b"other version\n");
}

#[test]
fn overwrite_as_refuses_a_destination_changed_after_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "existing.md", b"confirmed version\n");
    let external_path = path.clone();
    faults::install(&faults::SAVE_COMMIT, move |()| {
        std::fs::write(external_path, b"later external version\n").unwrap();
    });

    let error = overwrite_as(&path, "editor text\n", Newline::Lf, false).unwrap_err();

    assert!(matches!(error, SaveError::Conflict));
    assert_eq!(std::fs::read(&path).unwrap(), b"later external version\n");
}

#[test]
fn save_as_refuses_a_destination_created_after_preflight() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.md");
    let external_path = path.clone();
    faults::install(&faults::SAVE_COMMIT, move |()| {
        std::fs::write(external_path, b"external version\n").unwrap();
    });

    let error = save_as(&path, "editor text\n", Newline::Lf, false).unwrap_err();

    assert!(matches!(error, SaveError::Conflict));
    assert_eq!(std::fs::read(&path).unwrap(), b"external version\n");
}

#[cfg(any(target_os = "windows", unix))]
#[test]
fn save_as_refuses_a_post_commit_symlink_retarget() {
    let dir = tempfile::tempdir().unwrap();
    let target = write_file(dir.path(), "target-a.md", b"old\n");
    let alternate = write_file(dir.path(), "target-b.md", b"other\n");
    let link = dir.path().join("save-as.md");

    #[cfg(target_os = "windows")]
    if let Err(err) = std::os::windows::fs::symlink_file(&target, &link) {
        eprintln!("skipping file-symlink test: {err}");
        return;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();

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
        overwrite_as(&link, "editor text\n", Newline::Lf, false).unwrap();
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
    let error = overwrite_as(&link, "editor text\n", Newline::Lf, false).unwrap_err();
    #[cfg(unix)]
    assert!(matches!(error, SaveError::ConcurrentCommit { .. }));
    #[cfg(unix)]
    assert_eq!(std::fs::read(&target).unwrap(), b"editor text\n");
    #[cfg(unix)]
    assert_eq!(std::fs::read(&link).unwrap(), b"other\n");
}
