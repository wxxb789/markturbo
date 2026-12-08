use super::*;
use crate::workspace::walk::is_noise_path as is_noise;
use std::io::Write as _;

fn event(kind: notify::EventKind, paths: &[PathBuf]) -> DebouncedEvent {
    let event = paths.iter().fold(notify::Event::new(kind), |event, path| {
        event.add_path(path.clone())
    });
    DebouncedEvent::new(event, std::time::Instant::now())
}

/// The watcher shape every rooted test had before the root became optional:
/// no watches, then one recursive root watch. The flush waits for the worker
/// to apply it, so a write that follows cannot race the registration.
fn rooted(root: &Path) -> Watcher {
    let mut watcher = Watcher::new().unwrap();
    watcher.set_root(root).unwrap();
    watcher.flush();
    watcher
}

#[cfg(windows)]
#[test]
fn long_path_keeps_a_verbatim_spelling_usable() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("guide.md");
    std::fs::write(&file, "guide").unwrap();
    let canonical = std::fs::canonicalize(&file).unwrap();
    assert!(
        canonical.as_os_str().to_string_lossy().starts_with(r"\\?\"),
        "canonicalize is expected to return a verbatim spelling"
    );

    let long = long_path(&canonical);

    assert_eq!(long, normalize_path(&canonical));
    assert!(long.exists());
}

#[test]
fn context_marker_creation_and_removal_bypass_noise_filtering() {
    use notify::EventKind;
    use notify::event::{CreateKind, RemoveKind};

    let dir = tempfile::tempdir().unwrap();
    let marker = normalize_path(&dir.path().join(".git"));
    let mut watcher = rooted(dir.path());
    watcher.sync_context_paths([marker.clone()]);
    let (tx, rx) = channel();
    watcher.rx = rx;

    for kind in [
        EventKind::Create(CreateKind::Folder),
        EventKind::Create(CreateKind::File),
    ] {
        tx.send(vec![event(kind, std::slice::from_ref(&marker))])
            .unwrap();
        assert_eq!(watcher.poll(), vec![Change::Created(marker.clone())]);
    }
    for kind in [
        EventKind::Remove(RemoveKind::Folder),
        EventKind::Remove(RemoveKind::File),
    ] {
        tx.send(vec![event(kind, std::slice::from_ref(&marker))])
            .unwrap();
        assert_eq!(watcher.poll(), vec![Change::Removed(marker.clone())]);
    }
}

#[test]
fn context_marker_rename_reports_both_registered_paths() {
    use notify::EventKind;
    use notify::event::{ModifyKind, RenameMode};

    let dir = tempfile::tempdir().unwrap();
    let from = normalize_path(&dir.path().join(".git"));
    let to = normalize_path(&dir.path().join("nested/.git"));
    std::fs::create_dir(dir.path().join("nested")).unwrap();
    std::fs::create_dir(&from).unwrap();
    let context_paths = HashSet::from([from.clone(), to.clone()]);
    let rename = event(
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
        &[from.clone(), to.clone()],
    );

    std::fs::rename(&from, &to).unwrap();
    assert_eq!(
        classify(&rename, Some(dir.path()), &HashSet::new(), &context_paths),
        vec![Change::Removed(from.clone()), Change::Created(to.clone())]
    );
    std::fs::rename(&to, &from).unwrap();
    let reverse = event(
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
        &[to.clone(), from.clone()],
    );
    assert_eq!(
        classify(&reverse, Some(dir.path()), &HashSet::new(), &context_paths),
        vec![Change::Removed(to), Change::Created(from)]
    );
}

#[test]
fn context_paths_do_not_allow_descendants_or_unregistered_noise() {
    use notify::EventKind;
    use notify::event::ModifyKind;

    let dir = tempfile::tempdir().unwrap();
    let marker = normalize_path(&dir.path().join(".git"));
    let candidate = normalize_path(&dir.path().join("node_modules/AGENTS.md"));
    let real = normalize_path(&dir.path().join("real.md"));
    let changed = event(
        EventKind::Modify(ModifyKind::Any),
        &[
            marker.clone(),
            marker.join("HEAD"),
            normalize_path(&dir.path().join("nested/.git")),
            candidate.clone(),
            normalize_path(&dir.path().join("node_modules/pkg.md")),
            normalize_path(&dir.path().join(".venv/AGENTS.md")),
            real.clone(),
        ],
    );
    let mut watcher = rooted(dir.path());
    let (tx, rx) = channel();
    watcher.rx = rx;
    watcher.sync_context_paths([marker.clone(), candidate.clone()]);
    tx.send(vec![changed.clone()]).unwrap();
    assert_eq!(
        watcher.poll(),
        vec![
            Change::Modified(marker),
            Change::Modified(candidate.clone()),
            Change::Modified(real.clone()),
        ]
    );

    watcher.sync_context_paths([candidate.clone()]);
    tx.send(vec![changed.clone()]).unwrap();
    assert_eq!(
        watcher.poll(),
        vec![Change::Modified(candidate), Change::Modified(real.clone())]
    );
    watcher.sync_context_paths([]);
    tx.send(vec![changed]).unwrap();
    assert_eq!(watcher.poll(), vec![Change::Modified(real)]);
}

/// Receive a matching change for the exact path from the pre-write subscription.
fn receive_change(
    watcher: &Watcher,
    path: &Path,
    matches_change: impl Fn(&Change) -> bool,
) -> Change {
    let path = normalize_path(path);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut observed = Vec::new();
    loop {
        let events = watcher
            .rx
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            .unwrap_or_else(|error| {
                panic!(
                    "expected filesystem notification before the deadline: {error:?}; \
                     observed event kinds and exact path matches: {observed:?}"
                )
            });
        observed.extend(events.iter().map(|event| {
            (
                event.kind,
                event.paths.iter().any(|event_path| event_path == &path),
            )
        }));
        let changes = dedup(
            events
                .iter()
                .flat_map(|event| {
                    let applied = watcher
                        .applied
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    classify(
                        event,
                        applied.root.as_deref(),
                        &applied.document_directories,
                        &watcher.context_paths,
                    )
                })
                .collect(),
        );
        if let Some(found) = changes
            .into_iter()
            .find(|change| change.path() == path.as_path() && matches_change(change))
        {
            return found;
        }
    }
}

#[test]
fn detects_an_external_modification() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = normalize_path(&root).join("a.md");

    let watcher = rooted(&root);
    std::fs::write(&path, "one\n").unwrap();
    let created = Change::Created(path.clone());
    assert_eq!(
        receive_change(&watcher, &path, |change| matches!(
            change,
            Change::Created(_)
        )),
        created
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"one\n");

    // A fresh subscription excludes queued fixture notifications. Native
    // FSEvents kinds are hints: a content change can still include Created.
    drop(watcher);
    let watcher = rooted(&root);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .write_all(b"two\n")
        .unwrap();

    let changed = receive_change(&watcher, &path, |change| {
        matches!(change, Change::Created(_) | Change::Modified(_))
    });
    assert_eq!(changed.path(), path);
    assert_eq!(std::fs::read(changed.path()).unwrap(), b"two\n");
}

#[test]
fn detects_a_change_in_an_added_directory_outside_the_primary_root() {
    let primary = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let primary_root = primary.path().canonicalize().unwrap();
    let external_root = normalize_path(&external.path().canonicalize().unwrap());
    let path = external_root.join("saved-as.md");

    let mut watcher = rooted(&primary_root);
    watcher
        .sync_document_directories([external_root.clone()])
        .unwrap();
    watcher.flush();
    std::fs::write(&path, "one\n").unwrap();
    let created = Change::Created(path.clone());
    assert_eq!(
        receive_change(&watcher, &path, |change| matches!(
            change,
            Change::Created(_)
        )),
        created
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"one\n");

    drop(watcher);
    let mut watcher = rooted(&primary_root);
    watcher.sync_document_directories([external_root]).unwrap();
    watcher.flush();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .write_all(b"two\n")
        .unwrap();

    let changed = receive_change(&watcher, &path, |change| {
        matches!(change, Change::Created(_) | Change::Modified(_))
    });
    assert_eq!(changed.path(), path);
    assert_eq!(std::fs::read(changed.path()).unwrap(), b"two\n");
}

#[test]
fn content_modification_events_keep_the_exact_modified_classification() {
    use notify::EventKind;
    use notify::event::{DataChange, ModifyKind};

    let root = Path::new("/w");
    let path = root.join("a.md");
    let changed = event(
        EventKind::Modify(ModifyKind::Data(DataChange::Content)),
        std::slice::from_ref(&path),
    );
    assert_eq!(
        classify(&changed, Some(root), &HashSet::new(), &HashSet::new()),
        vec![Change::Modified(path)]
    );
}

#[test]
fn syncing_document_directories_drops_roots_no_open_document_uses() {
    let primary = tempfile::tempdir().unwrap();
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let mut watcher = rooted(primary.path());

    watcher
        .sync_document_directories([first.path().to_path_buf(), second.path().to_path_buf()])
        .unwrap();
    assert_eq!(watcher.watched_document_directories().len(), 2);

    watcher
        .sync_document_directories([second.path().to_path_buf()])
        .unwrap();
    let watched = watcher.watched_document_directories();
    assert_eq!(watched.len(), 1);
    assert!(watched.contains(&normalize_path(second.path())));
}

#[test]
fn ignores_noise_directories() {
    let root = Path::new("/w");
    let real = root.join("real.md");
    let created = event(
        notify::EventKind::Create(notify::event::CreateKind::File),
        &[root.join("node_modules/pkg.md"), real.clone()],
    );
    assert_eq!(
        classify(&created, Some(root), &HashSet::new(), &HashSet::new()),
        vec![Change::Created(real)]
    );
}

#[test]
fn poll_is_non_blocking_when_idle() {
    let dir = tempfile::tempdir().unwrap();
    let watcher = rooted(dir.path());
    let start = std::time::Instant::now();
    assert!(watcher.poll().is_empty());
    assert!(start.elapsed() < Duration::from_millis(100), "poll blocked");
}

#[test]
fn a_rootless_watcher_reports_a_document_directory_it_was_given() {
    let dir = tempfile::tempdir().unwrap();
    let root = normalize_path(&dir.path().canonicalize().unwrap());
    let path = root.join("dropped.md");

    let mut watcher = Watcher::new().unwrap();
    assert_eq!(watcher.root(), None);
    watcher.sync_document_directories([root.clone()]).unwrap();
    watcher.flush();
    std::fs::write(&path, "one\n").unwrap();
    assert_eq!(
        receive_change(&watcher, &path, |change| matches!(
            change,
            Change::Created(_)
        )),
        Change::Created(path.clone())
    );
}

#[test]
fn setting_a_new_root_moves_the_recursive_watch_and_drops_covered_directories() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let first_root = first.path().canonicalize().unwrap();
    let second_root = normalize_path(&second.path().canonicalize().unwrap());
    let inner = second_root.join("notes");
    std::fs::create_dir(&inner).unwrap();

    let mut watcher = rooted(&first_root);
    watcher.sync_document_directories([inner.clone()]).unwrap();
    assert!(watcher.watched_document_directories().contains(&inner));

    watcher.set_root(&second_root).unwrap();
    watcher.flush();
    assert_eq!(watcher.root(), Some(second_root.clone()));
    assert!(
        !watcher.watched_document_directories().contains(&inner),
        "a directory the new root covers keeps no separate watch"
    );

    let path = inner.join("a.md");
    std::fs::write(&path, "one\n").unwrap();
    assert_eq!(
        receive_change(&watcher, &path, |change| matches!(
            change,
            Change::Created(_)
        )),
        Change::Created(path.clone())
    );
}

#[test]
fn upgrading_a_document_directory_to_the_root_keeps_the_recursive_watch() {
    let dir = tempfile::tempdir().unwrap();
    let root = normalize_path(&dir.path().canonicalize().unwrap());
    let nested = root.join("notes");
    std::fs::create_dir(&nested).unwrap();
    std::fs::write(root.join("plan.md"), "one\n").unwrap();

    let mut watcher = Watcher::new().unwrap();
    watcher.sync_document_directories([root.clone()]).unwrap();
    watcher.flush();
    assert!(watcher.watched_document_directories().contains(&root));

    watcher.set_root(&root).unwrap();
    watcher.flush();
    assert_eq!(watcher.root(), Some(root.clone()));
    assert!(
        watcher.watched_document_directories().is_empty(),
        "the recursive root replaces the same path's document watch"
    );

    // The removed document watch took the recursive one with it unless
    // the removal ran before the recursive registration.
    let path = nested.join("later.md");
    std::fs::write(&path, "two\n").unwrap();
    assert_eq!(
        receive_change(&watcher, &path, |change| matches!(
            change,
            Change::Created(_)
        )),
        Change::Created(path.clone())
    );
}

#[test]
fn a_document_subdirectory_becoming_covered_keeps_the_recursive_watch() {
    let dir = tempfile::tempdir().unwrap();
    let root = normalize_path(&dir.path().canonicalize().unwrap());
    let notes = root.join("notes");
    std::fs::create_dir(&notes).unwrap();
    let plan = notes.join("plan.md");
    std::fs::write(&plan, "one\n").unwrap();

    // A document opened before its ancestor is the workspace: `notes`
    // holds its own non-recursive watch until the root arrives.
    let mut watcher = Watcher::new().unwrap();
    watcher.sync_document_directories([notes.clone()]).unwrap();
    watcher.flush();
    assert!(watcher.watched_document_directories().contains(&notes));

    watcher.set_root(&root).unwrap();
    watcher.flush();
    assert_eq!(watcher.root(), Some(root.clone()));
    assert!(
        !watcher.watched_document_directories().contains(&notes),
        "a directory the recursive root covers keeps no separate watch"
    );

    // On inotify the two registrations of `notes` share a descriptor:
    // removing the document watch after the recursive registration would
    // remove the recursive coverage with it.
    std::fs::OpenOptions::new()
        .write(true)
        .open(&plan)
        .unwrap()
        .write_all(b"two\n")
        .unwrap();
    let modified = receive_change(&watcher, &plan, |change| {
        matches!(change, Change::Created(_) | Change::Modified(_))
    });
    assert_eq!(modified.path(), plan);
    assert_eq!(std::fs::read(&plan).unwrap(), b"two\n");

    let fresh = notes.join("later.md");
    std::fs::write(&fresh, "three\n").unwrap();
    assert_eq!(
        receive_change(&watcher, &fresh, |change| matches!(
            change,
            Change::Created(_)
        )),
        Change::Created(fresh.clone())
    );
}

#[test]
fn a_failed_root_registration_is_retried_by_a_later_request() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("later");
    let mut watcher = Watcher::new().unwrap();
    watcher.set_root(&missing).unwrap();
    watcher.flush();
    assert_eq!(watcher.root(), None);
    assert!(
        watcher
            .drain_problems()
            .iter()
            .any(|problem| problem.contains("watch the workspace")),
        "the failed registration is reported"
    );

    // The same path again, now that it exists, must reach the worker:
    // the failed request is not a reason to skip the next one.
    std::fs::create_dir(&missing).unwrap();
    watcher.set_root(&missing).unwrap();
    watcher.flush();
    assert_eq!(watcher.root(), Some(normalize_path(&missing)));
}

#[test]
fn a_fast_root_round_trip_keeps_the_newest_root_watched() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let first_root = normalize_path(&first.path().canonicalize().unwrap());
    let second_root = normalize_path(&second.path().canonicalize().unwrap());
    let release = first.path().join("release-second-root-watch");
    crate::test_probe::gate_watch_registration(&second_root, &release);

    let mut watcher = rooted(&first_root);
    watcher.set_root(&second_root).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !crate::test_probe::watch_registration_reached(&second_root) {
        assert!(
            std::time::Instant::now() < deadline,
            "the second root's registration never reached its gate"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    // The worker is parked before applying B: the applied root is still A
    // while the newest requested root is B. The request back to A must
    // not be dropped just because A is still the applied root.
    watcher.set_root(&first_root).unwrap();
    std::fs::write(&release, b"").unwrap();
    watcher.flush();
    assert_eq!(watcher.root(), Some(first_root.clone()));

    let path = first_root.join("after.md");
    std::fs::write(&path, "one\n").unwrap();
    assert_eq!(
        receive_change(&watcher, &path, |change| matches!(
            change,
            Change::Created(_)
        )),
        Change::Created(path.clone())
    );
}

#[test]
fn a_canonical_spelling_of_a_rooted_directory_is_not_watched_twice() {
    let root = tempfile::tempdir().unwrap();
    let canonical = root.path().canonicalize().unwrap();
    let mut watcher = rooted(root.path());

    // `canonicalize` on Windows yields the verbatim (`\\?\C:\…`) spelling;
    // the root was set from the user's own spelling.
    watcher
        .sync_document_directories([canonical.clone()])
        .unwrap();
    assert!(
        watcher.watched_document_directories().is_empty(),
        "one directory must not hold a recursive and a non-recursive watch"
    );
}

#[test]
fn a_path_under_no_watch_is_kept() {
    let mut watcher = Watcher::new().unwrap();
    let (tx, rx) = channel();
    watcher.rx = rx;
    let path = PathBuf::from("/somewhere/else/a.md");
    tx.send(vec![event(
        notify::EventKind::Modify(notify::event::ModifyKind::Data(
            notify::event::DataChange::Content,
        )),
        std::slice::from_ref(&path),
    )])
    .unwrap();
    assert_eq!(watcher.poll(), vec![Change::Modified(path)]);
}

#[test]
fn setting_a_root_that_cannot_be_watched_is_a_problem_the_callers_drain() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("no-such-folder");
    let mut watcher = Watcher::new().unwrap();
    watcher.set_root(&missing).unwrap();
    watcher.flush();
    assert!(
        watcher
            .drain_problems()
            .iter()
            .any(|problem| problem.contains("watch the workspace")),
        "a failed root watch is reported to the caller"
    );
    assert_eq!(
        watcher.root(),
        None,
        "a root that could not be watched is never kept"
    );
}

#[test]
fn starting_a_watch_does_not_walk_the_tree() {
    // On Windows the debouncer's default `FileIdMap` cache walks every file
    // under the root before `new` returns. `NoCache` skips the walk.
    let dir = tempfile::tempdir().unwrap();
    let deep = dir.path().join("a").join("b").join("c");
    std::fs::create_dir_all(&deep).unwrap();
    for i in 0..200 {
        std::fs::write(deep.join(format!("f{i}.md")), "x").unwrap();
    }

    let start = std::time::Instant::now();
    let watcher = rooted(dir.path());
    let elapsed = start.elapsed();
    drop(watcher);

    assert!(
        elapsed < Duration::from_millis(500),
        "registering the watch took {elapsed:?}; it must not scan the tree"
    );
}

#[cfg(windows)]
#[test]
fn verbatim_windows_paths_normalize_to_the_plain_spelling_keeping_case() {
    assert_eq!(
        normalize_path(Path::new(r"\\?\C:\notes\plan.md")),
        PathBuf::from(r"C:\notes\plan.md")
    );
    assert_eq!(
        normalize_path(Path::new(r"\\?\UNC\server\share\Plan.MD")),
        PathBuf::from(r"\\server\share\Plan.MD")
    );
    assert_eq!(
        normalize_path(Path::new(r"C:\Notes\Plan.MD")),
        PathBuf::from(r"C:\Notes\Plan.MD")
    );
    assert_eq!(
        normalize_path(Path::new(r"\\?\Volume{8f2a}\Plan.MD")),
        PathBuf::from(r"\\?\Volume{8f2a}\Plan.MD")
    );
}

#[cfg(windows)]
#[test]
fn verbatim_windows_paths_that_win32_would_rewrite_stay_verbatim() {
    for path in [
        r"\\?\C:\notes\plan.",
        r"\\?\C:\notes\plan ",
        r"\\?\C:\notes\CON",
        r"\\?\C:\notes\con.txt",
        r"\\?\C:\notes\plan:stream",
        r"\\?\C:\notes\plan*",
        r"\\?\C:\notes\..\plan.md",
        r"\\?\C:\Windows\\win.ini",
        r"\\?\C:\Windows\..\win.ini",
        r"\\?\C:\notes\NUL.md",
        r"\\?\UNC\server\share\plan.",
        r"\\?\C:",
    ] {
        assert_eq!(
            normalize_path(Path::new(path)),
            PathBuf::from(path),
            "{path} must keep the verbatim spelling"
        );
    }
    let long = format!(r"\\?\C:\notes\{}", "x".repeat(260));
    assert_eq!(normalize_path(Path::new(&long)), PathBuf::from(&long));
}

#[cfg(windows)]
#[test]
fn verbatim_windows_paths_strip_only_under_max_path() {
    let under = format!(r"\\?\C:\{}\y", "x".repeat(254));
    assert_eq!(
        normalize_path(Path::new(&under)),
        PathBuf::from(format!(r"C:\{}\y", "x".repeat(254)))
    );
    let at = format!(r"\\?\C:\{}\y", "x".repeat(255));
    assert_eq!(normalize_path(Path::new(&at)), PathBuf::from(&at));
}

#[cfg(windows)]
#[test]
fn long_path_never_rebuilds_a_verbatim_path_from_its_parents() {
    let path = Path::new(r"\\?\C:\Windows\..\win.ini");
    assert_eq!(long_path(path), path);
}

#[cfg(windows)]
#[test]
fn a_long_verbatim_path_is_covered_by_its_short_root() {
    let descendant = format!(r"\\?\C:\ws\src\{}", "x".repeat(260));
    assert!(path_is_covered(
        Path::new(&descendant),
        Path::new(r"C:\ws\src")
    ));
}

#[cfg(windows)]
#[test]
fn windows_keys_keep_case_and_match_exactly() {
    let identity = WatchIdentity::of(
        Path::new(r"C:\Notes\Link.md"),
        Some(Path::new(r"\\?\C:\NOTES\Real.md")),
    );
    assert!(identity.reads_exactly(&normalize_path(Path::new(r"C:\Notes\Link.md"))));
    assert!(identity.reads_exactly(&normalize_path(Path::new(r"C:\NOTES\Real.md"))));
    assert!(!identity.reads_exactly(&normalize_path(Path::new(r"c:\notes\link.md"))));
    assert!(!identity.reads_exactly(&normalize_path(Path::new(r"c:\notes\link.MD"))));
    assert!(!identity.reads_exactly(&normalize_path(Path::new(r"C:\notes\REAL.md"))));
    assert!(!identity.reads_exactly(&normalize_path(Path::new(r"c:\notes\other.md"))));
}

#[cfg(windows)]
#[test]
fn two_names_that_differ_only_in_case_are_two_documents() {
    let upper = WatchIdentity::of(Path::new(r"C:\Notes\Plan.md"), None);
    let lower = WatchIdentity::of(Path::new(r"C:\Notes\plan.md"), None);
    assert_ne!(upper, lower, "a case-sensitive directory holds two files");
    assert!(upper.reads_exactly(&normalize_path(Path::new(r"C:\Notes\Plan.md"))));
    assert!(!upper.reads_exactly(&normalize_path(Path::new(r"C:\Notes\plan.md"))));
    assert!(lower.reads_exactly(&normalize_path(Path::new(r"C:\Notes\plan.md"))));
}

#[test]
fn an_exact_match_is_the_only_match_when_two_documents_differ_in_case() {
    let upper = WatchIdentity::of(Path::new("Plan.md"), None);
    let lower = WatchIdentity::of(Path::new("plan.md"), None);
    let identities = [upper, lower];
    let key = normalize_path(Path::new("Plan.md"));
    assert_eq!(
        identities
            .iter()
            .position(|identity| identity.reads_exactly(&key)),
        Some(0),
        "the exact spelling names the first document only"
    );
    let miss = normalize_path(Path::new("PLAN.MD"));
    assert!(
        !identities
            .iter()
            .any(|identity| identity.reads_exactly(&miss)),
        "a spelling no document matches exactly is never another document"
    );
}

#[test]
fn paths_match_by_the_exact_spelling_and_cover_exact_prefixes() {
    assert!(paths_match(
        Path::new("/notes/plan.md"),
        Path::new("/notes/plan.md")
    ));
    assert!(
        !paths_match(Path::new("/notes/plan.md"), Path::new("/notes/plan.MD")),
        "a case-only difference is a different document"
    );
    assert!(path_is_covered(
        Path::new("/notes/a/b.md"),
        Path::new("/notes")
    ));
    assert!(!path_is_covered(
        Path::new("/customize/a.md"),
        Path::new("/custom")
    ));
    assert!(
        !path_is_covered(Path::new("/notes/a.md"), Path::new("/NOTES")),
        "a case-only difference is outside the root"
    );
}

#[cfg(not(windows))]
#[test]
fn a_plain_path_normalizes_to_itself() {
    let path = Path::new("/notes/plan.md");
    assert_eq!(normalize_path(path), path);
}

#[cfg(not(windows))]
#[test]
fn unix_keys_keep_their_case_through_a_link_and_its_target() {
    let identity = WatchIdentity::of(
        Path::new("/notes/Link.md"),
        Some(Path::new("/Notes/Real.md")),
    );
    assert!(identity.reads_exactly(Path::new("/notes/Link.md")));
    assert!(identity.reads_exactly(Path::new("/Notes/Real.md")));
    assert!(!identity.reads_exactly(Path::new("/notes/link.md")));
}

#[test]
fn dedup_keeps_the_last_verdict_per_path() {
    let a = PathBuf::from("a");
    let b = PathBuf::from("b");
    let out = dedup(vec![
        Change::Created(a.clone()),
        Change::Modified(a.clone()),
        Change::Created(b.clone()),
    ]);
    assert_eq!(out, vec![Change::Modified(a), Change::Created(b)]);
}

#[test]
fn dedup_keeps_paths_that_differ_only_in_case_separate() {
    let upper = PathBuf::from("Plan.md");
    let lower = PathBuf::from("plan.md");
    let out = dedup(vec![
        Change::Modified(upper.clone()),
        Change::Modified(lower.clone()),
    ]);
    assert_eq!(out, vec![Change::Modified(upper), Change::Modified(lower)]);
}

#[test]
fn tree_shape_changes_are_flagged() {
    let p = PathBuf::from("x");
    assert!(!Change::Modified(p.clone()).affects_tree());
    assert!(Change::Created(p.clone()).affects_tree());
    assert!(Change::Removed(p).affects_tree());
}

#[test]
fn noise_detection_matches_nested_paths() {
    let root = Path::new("/w");
    assert!(is_noise(Path::new("/w/a/node_modules/b/c.md"), root));
    assert!(is_noise(Path::new("/w/.git/HEAD"), root));
    assert!(!is_noise(Path::new("/w/docs/target-audience.md"), root));
    assert!(is_noise(Path::new("/w/.venv/lib/x.py"), root));
    assert!(is_noise(Path::new("/w/src/__pycache__/m.pyc"), root));
}
