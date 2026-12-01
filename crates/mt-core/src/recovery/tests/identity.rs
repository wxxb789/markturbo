use super::*;

#[test]
fn new_memory_keys_are_unique_and_valid_recovery_identifiers() {
    let first = RecoveryKey::new_memory();
    let second = RecoveryKey::new_memory();

    assert_ne!(first, second);
    assert!(first.is_valid());
    assert!(second.is_valid());
}

#[test]
fn production_limits_match_goal_02_recovery_contract() {
    assert_eq!(
        RecoveryLimits::default(),
        RecoveryLimits {
            max_records: 50,
            max_record_bytes: 32 * 1024 * 1024,
            max_total_bytes: 128 * 1024 * 1024,
            max_age: Duration::from_secs(7 * 24 * 60 * 60),
        }
    );
}

#[test]
fn recovery_store_is_send_and_sync_for_background_checkpoints() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<RecoveryStore>();
}

#[test]
fn path_key_is_stable_and_does_not_expose_the_path() {
    let path = Path::new("workspace/secret-plan.md");
    let first = RecoveryKey::for_path(path);
    assert_eq!(first, RecoveryKey::for_path(path));
    assert!(!first.as_str().contains("secret-plan"));
}

#[cfg(windows)]
#[test]
fn path_key_uses_the_v2_windows_wide_domain_separator() {
    use std::os::windows::ffi::OsStrExt as _;

    let path = Path::new(r"C:\case-sensitive\Plan.md");
    let mut hasher = Sha256::new();
    hasher.update(b"markturbo-recovery-path-v2\0windows-osstr-wide-le\0");
    for unit in path.as_os_str().encode_wide() {
        hasher.update(unit.to_le_bytes());
    }

    assert_eq!(
        RecoveryKey::for_path(path).as_str(),
        format!("{:x}", hasher.finalize())
    );
}

#[cfg(windows)]
#[test]
fn path_keys_preserve_case_in_case_sensitive_directories() {
    let upper = RecoveryKey::for_path(Path::new(r"C:\case-sensitive\Plan.md"));
    let lower = RecoveryKey::for_path(Path::new(r"C:\case-sensitive\plan.md"));

    assert_ne!(upper, lower);
}

#[cfg(windows)]
#[test]
fn case_distinct_paths_keep_distinct_recovery_records() {
    let (_dir, store) = test_store();
    let upper = RecoveryCheckpoint {
        key: RecoveryKey::for_path(Path::new(r"C:\case-sensitive\Plan.md")),
        text: "upper".to_owned(),
        metadata: metadata(),
        revision: None,
    };
    let lower = RecoveryCheckpoint {
        key: RecoveryKey::for_path(Path::new(r"C:\case-sensitive\plan.md")),
        text: "lower".to_owned(),
        metadata: metadata(),
        revision: None,
    };

    store.checkpoint(&upper, &HashSet::new()).unwrap();
    store.checkpoint(&lower, &HashSet::new()).unwrap();
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 2);
    let texts: HashSet<_> = records
        .into_iter()
        .map(|record| record.record.text)
        .collect();
    assert_eq!(texts, HashSet::from([upper.text, lower.text]));
}
