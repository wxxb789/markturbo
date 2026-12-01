use super::*;

#[cfg(all(not(windows), feature = "test-support"))]
#[test]
fn test_support_open_requires_an_explicit_root() {
    assert!(matches!(
        RecoveryStore::open(),
        Err(RecoveryError::Unavailable(_))
    ));
}

#[cfg(windows)]
#[test]
fn production_root_rejects_unc_paths_without_network_access() {
    for root in [
        PathBuf::from(r"\\missing-host\missing-share\recovery"),
        PathBuf::from(r"\\?\UNC\missing-host\missing-share\recovery"),
    ] {
        assert!(matches!(
            RecoveryStore::open_production_at_for_test(root, Arc::new(TestProtector)),
            Err(RecoveryError::Unavailable(LOCAL_RECOVERY_ROOT_REQUIRED))
        ));
    }
}

#[cfg(windows)]
#[test]
fn production_root_parses_disk_and_verbatim_disk_volume_roots() {
    assert_eq!(
        production_volume_root(Path::new(r"C:\recovery")).unwrap(),
        vec![b'C' as u16, b':' as u16, b'\\' as u16, 0]
    );
    assert_eq!(
        production_volume_root(Path::new(r"\\?\D:\recovery")).unwrap(),
        vec![
            b'\\' as u16,
            b'\\' as u16,
            b'?' as u16,
            b'\\' as u16,
            b'D' as u16,
            b':' as u16,
            b'\\' as u16,
            0,
        ]
    );
}

#[cfg(windows)]
#[test]
fn production_root_parses_case_insensitive_volume_guid_roots() {
    for root in [
        r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\recovery",
        r"\\?\VOLUME{01234567-89AB-CDEF-0123-456789ABCDEF}\recovery",
    ] {
        let volume_root = production_volume_root(Path::new(root)).unwrap();
        assert_eq!(
            &volume_root[..4],
            &[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16]
        );
        assert_eq!(&volume_root[volume_root.len() - 2..], &[b'\\' as u16, 0]);
    }
}

#[cfg(windows)]
#[test]
fn production_root_rejects_non_volume_guid_and_relative_prefixes() {
    for root in [
        r"C:relative",
        r"\\?\C:relative",
        r"\\?\Volume{not-a-guid}\recovery",
        r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}relative",
        r"\\?\GLOBALROOT\Device\HarddiskVolume1\recovery",
        r"\\?\PhysicalDrive0\recovery",
        r"\\.\PhysicalDrive0",
    ] {
        assert!(matches!(
            production_volume_root(Path::new(root)),
            Err(RecoveryError::Unavailable(LOCAL_RECOVERY_ROOT_REQUIRED))
        ));
    }
}

#[cfg(windows)]
#[test]
fn production_root_finds_existing_ancestor_without_creating_missing_tail() {
    let dir = tempfile::tempdir().unwrap();
    let ancestor = dir.path().join("ancestor");
    let missing = ancestor.join("missing");
    let root = missing.join("recovery");
    fs::create_dir(&ancestor).unwrap();

    assert_eq!(
        nearest_existing_production_ancestor(&root, production_root_path_exists).unwrap(),
        ancestor
    );
    assert!(!missing.exists());
}

#[cfg(windows)]
#[test]
fn production_root_ancestor_propagates_non_missing_errors() {
    let error = nearest_existing_production_ancestor(Path::new(r"C:\missing"), |_| {
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
    })
    .unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
}

#[cfg(windows)]
#[test]
fn production_root_allows_only_local_drive_types() {
    use windows::Win32::System::WindowsProgramming::{
        DRIVE_CDROM, DRIVE_FIXED, DRIVE_NO_ROOT_DIR, DRIVE_RAMDISK, DRIVE_REMOTE, DRIVE_REMOVABLE,
        DRIVE_UNKNOWN,
    };

    for drive_type in [DRIVE_FIXED, DRIVE_REMOVABLE, DRIVE_RAMDISK] {
        assert!(is_local_recovery_drive_type(drive_type));
    }
    for drive_type in [
        DRIVE_UNKNOWN,
        DRIVE_NO_ROOT_DIR,
        DRIVE_REMOTE,
        DRIVE_CDROM,
        7,
    ] {
        assert!(!is_local_recovery_drive_type(drive_type));
    }
}

#[cfg(windows)]
#[test]
fn production_open_accepts_a_local_temp_root() {
    let dir = tempfile::tempdir().unwrap();
    RecoveryStore::open_production_at_for_test(
        dir.path().join("recovery"),
        Arc::new(TestProtector),
    )
    .unwrap();
}

#[cfg(windows)]
#[test]
fn production_root_lease_excludes_a_second_store_until_the_first_drops() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recovery");
    let first =
        RecoveryStore::open_production_at_for_test(root.clone(), Arc::new(TestProtector)).unwrap();
    first
        .checkpoint(
            &checkpoint("production-lease", "checkpoint"),
            &HashSet::new(),
        )
        .unwrap();
    let first_clone = first.clone();

    let error = RecoveryStore::open_production_at_for_test(root.clone(), Arc::new(TestProtector))
        .unwrap_err();
    assert!(matches!(
        error,
        RecoveryError::Unavailable("recovery is already active in another markturbo instance")
    ));
    drop(first);

    let error = RecoveryStore::open_production_at_for_test(root.clone(), Arc::new(TestProtector))
        .unwrap_err();
    assert!(matches!(
        error,
        RecoveryError::Unavailable("recovery is already active in another markturbo instance")
    ));
    drop(first_clone);

    RecoveryStore::open_production_at_for_test(root, Arc::new(TestProtector)).unwrap();
}

#[cfg(windows)]
#[test]
fn production_open_rejects_a_reparse_point_recovery_root() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    let root = dir.path().join("recovery");
    fs::create_dir(&target).unwrap();
    if let Err(error) = std::os::windows::fs::symlink_dir(&target, &root) {
        eprintln!("skipping reparse-root test: cannot create directory symlink: {error}");
        return;
    }

    let error =
        RecoveryStore::open_production_at_for_test(root, Arc::new(TestProtector)).unwrap_err();
    assert!(matches!(error, RecoveryError::Unavailable(_)));
}

#[cfg(windows)]
#[test]
fn root_acquisition_holds_the_raw_root_before_canonicalization() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recovery");
    let moved = dir.path().join("recovery-moved");
    let external = dir.path().join("external");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&external).unwrap();
    let hook_root = root.clone();
    let hook_moved = moved.clone();
    let hook_external = external.clone();
    crate::test_faults::install(
        &crate::test_faults::ROOT_ACQUISITION,
        Box::new(move |()| {
            let replacement = fs::rename(&hook_root, &hook_moved);
            if replacement.is_ok() {
                std::os::windows::fs::symlink_dir(&hook_external, &hook_root).unwrap();
            }
            assert!(
                replacement.is_err(),
                "the raw root must be guarded before canonicalization"
            );
        }),
    );

    let store =
        RecoveryStore::open_production_at_for_test(root.clone(), Arc::new(TestProtector)).unwrap();
    store
        .checkpoint(
            &checkpoint("acquisition-guard", "checkpoint"),
            &HashSet::new(),
        )
        .unwrap();
    assert!(root.exists());
    assert!(fs::read_dir(&external).unwrap().next().is_none());
}

#[cfg(windows)]
#[test]
fn production_open_rejects_a_reparse_point_lease_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recovery");
    let target = dir.path().join("external-lease");
    fs::create_dir(&root).unwrap();
    fs::write(&target, b"external").unwrap();
    let lease = root.join(".markturbo-recovery.lock");
    if let Err(error) = std::os::windows::fs::symlink_file(&target, &lease) {
        eprintln!("skipping reparse-lease test: cannot create file symlink: {error}");
        return;
    }

    let error =
        RecoveryStore::open_production_at_for_test(root, Arc::new(TestProtector)).unwrap_err();
    assert!(matches!(
        error,
        RecoveryError::Unavailable("recovery lease must not be a reparse point")
    ));
}

#[cfg(windows)]
#[test]
fn production_lease_preserves_non_sharing_io_errors() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recovery");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join(".markturbo-recovery.lock")).unwrap();

    let error =
        RecoveryStore::open_production_at_for_test(root, Arc::new(TestProtector)).unwrap_err();
    assert!(matches!(error, RecoveryError::Io(_)));
}

#[cfg(windows)]
#[test]
fn production_root_guard_blocks_replacement_without_writing_to_an_external_target() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recovery");
    let external = dir.path().join("external");
    let moved = dir.path().join("recovery-moved");
    fs::create_dir(&external).unwrap();
    let store =
        RecoveryStore::open_production_at_for_test(root.clone(), Arc::new(TestProtector)).unwrap();

    assert!(fs::rename(&root, &moved).is_err());
    store
        .checkpoint(&checkpoint("guarded-root", "checkpoint"), &HashSet::new())
        .unwrap();
    assert!(fs::read_dir(&external).unwrap().next().is_none());
}
