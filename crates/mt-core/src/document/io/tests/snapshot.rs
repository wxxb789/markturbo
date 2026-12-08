use std::io::Write as _;

use crate::test_faults as faults;

use super::*;

/// Rename `replacement` over `target` while the read of `target` between
/// its bytes and its verification is live; return where the rename's
/// result was recorded.
fn rename_over_during_read(
    target: &Path,
    replacement: &Path,
) -> std::rc::Rc<std::cell::RefCell<Option<std::io::Result<()>>>> {
    let outcome = std::rc::Rc::new(std::cell::RefCell::new(None));
    let recorded = outcome.clone();
    let target = target.to_path_buf();
    let replacement = replacement.to_path_buf();
    faults::install(&faults::READ_RACE, move |()| {
        *recorded.borrow_mut() = Some(std::fs::rename(&replacement, &target));
    });
    outcome
}

fn rename_outcome(
    outcome: &std::rc::Rc<std::cell::RefCell<Option<std::io::Result<()>>>>,
) -> std::io::Result<()> {
    let run = outcome.borrow();
    match run.as_ref() {
        Some(result) => match result {
            Ok(()) => Ok(()),
            Err(error) => Err(std::io::Error::new(error.kind(), error.to_string())),
        },
        None => panic!("the read race hook did not run"),
    }
}

/// The defect: a read holding a handle that denies write and delete made
/// another editor's atomic save (write a temp file, rename it over the
/// path) fail while the read was live. The read must also never hand back
/// a snapshot stitched from the two files.
#[test]
fn an_external_rename_over_during_a_read_neither_fails_the_writer_nor_tears_the_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let path = write_file(directory.path(), "plan.md", b"aaaa aaaa\n");
    let replacement = write_file(directory.path(), "replacement.md", b"bbbb bbbb\n");

    let outcome = rename_over_during_read(&path, &replacement);
    let loaded = load(&path).expect("the read completes with a consistent snapshot");
    rename_outcome(&outcome).expect("the external writer's rename-over must not fail");

    assert!(
        !(loaded.text.contains('a') && loaded.text.contains('b')),
        "a snapshot mixing the two versions is corrupt: {:?}",
        loaded.text
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"bbbb bbbb\n");
    // A later read never races and must see the writer's bytes.
    assert_eq!(load(&path).unwrap().text, "bbbb bbbb\n");
    // The rename changed the object on every platform: Windows by its
    // object id, Unix by its device and inode. The snapshot must be the
    // replacement, not the object the first handle kept open.
    assert_eq!(loaded.text, "bbbb bbbb\n");
}

/// Rename `replacement` over `target` after the second content read and
/// before the path check that follows it; return where the rename's
/// result was recorded.
fn rename_over_during_reread(
    target: &Path,
    replacement: &Path,
) -> std::rc::Rc<std::cell::RefCell<Option<std::io::Result<()>>>> {
    let outcome = std::rc::Rc::new(std::cell::RefCell::new(None));
    let recorded = outcome.clone();
    let target = target.to_path_buf();
    let replacement = replacement.to_path_buf();
    faults::install(&faults::READ_REREAD, move |()| {
        *recorded.borrow_mut() = Some(std::fs::rename(&replacement, &target));
    });
    outcome
}

/// The defect: the path's identity was checked before the second content
/// read, so a replacement during that read passed because the first
/// handle kept returning the old bytes; the snapshot then named the old
/// object while the path pointed at the replacement.
#[test]
fn an_external_rename_over_during_the_final_reread_is_read_again() {
    let directory = tempfile::tempdir().unwrap();
    let path = write_file(directory.path(), "plan.md", b"aaaa aaaa\n");
    let replacement = write_file(directory.path(), "replacement.md", b"bbbb bbbb\n");

    let outcome = rename_over_during_reread(&path, &replacement);
    let loaded = load(&path).expect("the read retries and completes");
    rename_outcome(&outcome).expect("the external writer's rename-over must not fail");

    assert_eq!(
        loaded.text, "bbbb bbbb\n",
        "the snapshot must be the object the path names now"
    );
    assert_eq!(loaded.stamp, FileStamp::of(&path).unwrap());
}

/// The same final-reread race through the Agent Skill entrypoint: the
/// origin is dropped (never bound to bytes the path no longer names) and
/// the fallback editable read sees the replacement.
#[test]
fn an_external_rename_over_of_a_skill_entrypoint_during_the_final_reread_keeps_both_sides_consistent()
 {
    let directory = tempfile::tempdir().unwrap();
    let skill_root = directory.path().join("skill");
    std::fs::create_dir(&skill_root).unwrap();
    let path = write_file(&skill_root, "SKILL.md", b"aaaa aaaa\n");
    let replacement = write_file(&skill_root, "staged.md", b"bbbb bbbb\n");

    let outcome = rename_over_during_reread(&path, &replacement);
    let loaded = load(&path).expect("the read retries and completes");
    rename_outcome(&outcome).expect("the external writer's rename-over must not fail");

    assert_eq!(loaded.text, "bbbb bbbb\n");
    assert!(
        loaded.skill_origin().is_none(),
        "the entrypoint's bytes stopped matching the package, so the \
         fallback must carry no provenance"
    );
    assert_eq!(load(&path).unwrap().text, "bbbb bbbb\n");
}

/// A FIFO substituted for a document name must be refused by the opened
/// handle, without waiting for a writer the drop never has.
#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
#[test]
fn a_fifo_with_a_document_name_is_refused_without_waiting_for_a_writer() {
    let directory = tempfile::tempdir().unwrap();
    let fifo = directory.path().join("notes.md");
    let status = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(
        status.is_ok_and(|status| status.success()),
        "mkfifo must create {fifo:?}"
    );

    let start = std::time::Instant::now();
    let error = load(&fifo).expect_err("a FIFO is never read");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "the open must not wait for a writer"
    );
}

/// The probe the conflict banner uses accepts a regular file and refuses
/// a directory, whoever named the path first.
#[test]
fn the_readable_probe_accepts_a_regular_file_and_refuses_a_directory() {
    let directory = tempfile::tempdir().unwrap();
    let path = write_file(directory.path(), "plan.md", b"plan\n");

    assert!(readable_regular_file(&path).is_ok());
    assert!(
        readable_regular_file(directory.path()).is_err(),
        "a directory is never read as a document"
    );
    assert!(
        readable_regular_file(&directory.path().join("absent.md")).is_err(),
        "a missing path is never read as a document"
    );
}

/// The same FIFO race through that probe: no writer ever appears, so the
/// open must return at once.
#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
#[test]
fn the_readable_probe_refuses_a_fifo_without_waiting_for_a_writer() {
    let directory = tempfile::tempdir().unwrap();
    let fifo = directory.path().join("notes.md");
    let status = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(
        status.is_ok_and(|status| status.success()),
        "mkfifo must create {fifo:?}"
    );

    let start = std::time::Instant::now();
    let error = readable_regular_file(&fifo).expect_err("a FIFO is never read");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "the open must not wait for a writer"
    );
}

/// A regular document replaced by a FIFO between the check and the open:
/// the open must refuse from its handle without waiting for a writer, and
/// the wait must be bounded from outside the call.
#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
#[test]
fn a_fifo_replaced_between_the_check_and_the_open_is_refused_without_waiting() {
    let directory = tempfile::tempdir().unwrap();
    let path = write_file(directory.path(), "notes.md", b"plan\n");
    assert!(
        readable_regular_file(&path).is_ok(),
        "the probe must see a readable regular file"
    );
    let fifo = directory.path().join("replacement.md");
    let status = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(
        status.is_ok_and(|status| status.success()),
        "mkfifo must create {fifo:?}"
    );

    let (sender, receiver) = std::sync::mpsc::channel();
    let opener_path = path.clone();
    let opener = std::thread::spawn(move || {
        let swapped = opener_path.clone();
        faults::install(&faults::SNAPSHOT_BEFORE_OPEN, move |()| {
            std::fs::rename(&fifo, &swapped).unwrap();
        });
        let outcome = load(&opener_path).map(|_| ()).map_err(|error| error.kind());
        let _ = sender.send(outcome);
    });
    let outcome = receiver
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the open must refuse the FIFO instead of waiting for a writer");
    assert_eq!(outcome, Err(std::io::ErrorKind::InvalidInput));
    opener.join().expect("the open ends");
}

/// Write `bytes` into `path` in place (the same object) and put its
/// modification time back, while the read between its bytes and its
/// verification is live: object id, length and mtime all still match.
fn overwrite_in_place_during_read(path: &Path, bytes: &[u8]) {
    let path = path.to_path_buf();
    let bytes = bytes.to_vec();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    faults::install(&faults::READ_RACE, move |()| {
        let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.write_all(&bytes).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
    });
}

/// The defect: an in-place overwrite that preserves the object, the
/// length and the modification time passes every metadata check, so the
/// snapshot kept the bytes read before the write.
#[test]
fn an_in_place_overwrite_with_the_same_length_and_mtime_is_read_again() {
    let directory = tempfile::tempdir().unwrap();
    let path = write_file(directory.path(), "plan.md", b"aaaa aaaa\n");

    overwrite_in_place_during_read(&path, b"bbbb bbbb\n");
    let loaded = load(&path).expect("the read retries and completes");

    assert_eq!(
        loaded.text, "bbbb bbbb\n",
        "the retry must return the bytes that are on disk now"
    );
    assert_eq!(loaded.stamp, FileStamp::of(&path).unwrap());
}

/// The same in-place race through the Agent Skill entrypoint: the
/// snapshot is refused and the fallback read carries the new bytes and no
/// provenance.
#[test]
fn an_in_place_overwrite_of_a_skill_entrypoint_during_a_read_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    let skill_root = directory.path().join("skill");
    std::fs::create_dir(&skill_root).unwrap();
    let path = write_file(&skill_root, "SKILL.md", b"aaaa aaaa\n");

    overwrite_in_place_during_read(&path, b"bbbb bbbb\n");
    let loaded = load(&path).expect("the read retries and completes");

    assert_eq!(loaded.text, "bbbb bbbb\n");
    assert!(
        loaded.skill_origin().is_none(),
        "the entrypoint's bytes stopped matching the package, so the \
         fallback must carry no provenance"
    );
    assert_eq!(load(&path).unwrap().text, "bbbb bbbb\n");
}

/// The same race through the Agent Skill entrypoint, which `SKILL.md`
/// loads through first; the origin is dropped (never bound to replaced
/// bytes) and the fallback editable read sees the replacement.
#[test]
fn an_external_rename_over_of_a_skill_entrypoint_read_keeps_both_sides_consistent() {
    let directory = tempfile::tempdir().unwrap();
    let skill_root = directory.path().join("skill");
    std::fs::create_dir(&skill_root).unwrap();
    let path = write_file(&skill_root, "SKILL.md", b"aaaa aaaa\n");
    let replacement = write_file(&skill_root, "staged.md", b"bbbb bbbb\n");

    let outcome = rename_over_during_read(&path, &replacement);
    let loaded = load(&path).expect("the read completes with a consistent snapshot");
    rename_outcome(&outcome).expect("the external writer's rename-over must not fail");

    assert!(
        !(loaded.text.contains('a') && loaded.text.contains('b')),
        "a snapshot mixing the two versions is corrupt: {:?}",
        loaded.text
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"bbbb bbbb\n");
    assert_eq!(load(&path).unwrap().text, "bbbb bbbb\n");
    assert!(
        loaded.skill_origin().is_none(),
        "the entrypoint's bytes stopped matching the package, so the \
         fallback must carry no provenance"
    );
}

#[cfg(windows)]
#[test]
fn recovery_match_rejects_a_regular_source_replaced_by_a_locked_target_symlink() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let source = write_file(dir.path(), "source.md", b"original\n");
    let loaded = load(&source).unwrap();
    let target = write_file(dir.path(), "locked.md", b"locked\n");
    std::fs::remove_file(&source).unwrap();
    if let Err(error) = std::os::windows::fs::symlink_file(&target, &source) {
        eprintln!("skipping file-symlink test: {error}");
        return;
    }
    let _target_lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&target)
        .unwrap();

    assert!(
        !recovery_source_matches(&source, &loaded.stamp, &loaded.source_identity).unwrap(),
        "the entry-kind mismatch must be returned before opening the locked target"
    );
}

#[cfg(windows)]
#[test]
fn recovery_match_guard_prevents_retarget_until_the_check_returns() {
    let dir = tempfile::tempdir().unwrap();
    let target = write_file(dir.path(), "target-a.md", b"original\n");
    let alternate = write_file(dir.path(), "target-b.md", b"alternate\n");
    let link = dir.path().join("source.md");
    if let Err(error) = std::os::windows::fs::symlink_file(&target, &link) {
        eprintln!("skipping file-symlink test: {error}");
        return;
    }
    let loaded = load(&link).unwrap();
    let retarget_failure = std::rc::Rc::new(std::cell::RefCell::new(None));
    let retarget_failure_for_hook = retarget_failure.clone();
    let guarded_link = link.clone();
    faults::install(&faults::RECOVERY_SOURCE_MATCH, move |()| {
        let error = std::fs::remove_file(&guarded_link)
            .expect_err("the live recovery guard must reject a retarget");
        *retarget_failure_for_hook.borrow_mut() = Some(error.kind());
    });

    assert!(recovery_source_matches(&link, &loaded.stamp, &loaded.source_identity).unwrap());
    assert!(retarget_failure.borrow().is_some());

    std::fs::remove_file(&link).unwrap();
    std::os::windows::fs::symlink_file(&alternate, &link).unwrap();
    assert_eq!(std::fs::read(&link).unwrap(), b"alternate\n");
}

#[cfg(windows)]
#[test]
fn recovery_match_accepts_an_unchanged_symlinked_legacy_source() {
    let dir = tempfile::tempdir().unwrap();
    let target = write_file(dir.path(), "legacy.txt", b"\xD6\xD0\xCE\xC4\r\n");
    let link = dir.path().join("source.txt");
    if let Err(error) = std::os::windows::fs::symlink_file(&target, &link) {
        eprintln!("skipping file-symlink test: {error}");
        return;
    }
    let loaded = load(&link).unwrap();

    assert_eq!(loaded.encoding.name(), "GBK");
    assert!(matches!(
        &loaded.source_identity,
        SourceIdentity::SymbolicLink { .. }
    ));
    assert!(recovery_source_matches(&link, &loaded.stamp, &loaded.source_identity).unwrap());
}
