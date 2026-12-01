use super::*;

#[test]
fn replacing_a_checkpoint_for_the_same_key_uses_one_record_of_quota() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 1,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let first = checkpoint("replace", "older");
    let latest = checkpoint("replace", "newer");

    store.checkpoint(&first, &HashSet::new()).unwrap();
    store.checkpoint(&latest, &HashSet::new()).unwrap();

    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.key, latest.key);
    assert_eq!(records[0].record.text, latest.text);
}

#[test]
fn same_key_replacement_skips_transaction_when_no_eviction_is_needed() {
    let (_dir, store) = test_store();
    let previous = checkpoint("replace-fast-path", "previous checkpoint");
    let latest = checkpoint("replace-fast-path", "latest checkpoint");
    store.checkpoint(&previous, &HashSet::new()).unwrap();
    store.fail_next_rename_for_test();

    store.checkpoint(&latest, &HashSet::new()).unwrap();

    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.key, latest.key);
    assert_eq!(records[0].record.text, latest.text);
    assert!(!store.transaction_journal_path().exists());
    assert!(!store.transaction_commit_path().exists());
}

#[test]
fn same_key_replacement_persist_failure_keeps_old_checkpoint_recoverable() {
    let (_dir, store) = test_store();
    let previous = checkpoint("replace-persist-failure", "previous checkpoint");
    let latest = checkpoint("replace-persist-failure", "latest checkpoint");
    store.checkpoint(&previous, &HashSet::new()).unwrap();
    store.fail_next_persist_for_test();

    assert!(matches!(
        store.checkpoint(&latest, &HashSet::new()),
        Err(RecoveryError::Io(_))
    ));

    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.key, previous.key);
    assert_eq!(records[0].record.text, previous.text);
    assert!(!store.transaction_journal_path().exists());
    assert!(!store.transaction_commit_path().exists());
}

#[test]
fn same_key_replacement_that_requires_an_eviction_still_uses_a_transaction() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 2,
        max_record_bytes: 2_000,
        max_total_bytes: 1_800,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let previous = checkpoint("replace-eviction-target", "previous checkpoint");
    let inactive = checkpoint("replace-eviction-inactive", "inactive checkpoint");
    let latest = checkpoint("replace-eviction-target", &"x".repeat(1_000));
    let start = SystemTime::now();
    store
        .checkpoint_at(&previous, &HashSet::new(), start)
        .unwrap();
    store
        .checkpoint_at(&inactive, &HashSet::new(), start + Duration::from_secs(1))
        .unwrap();
    store.fail_next_rename_for_test();

    assert!(matches!(
        store.checkpoint_at(&latest, &HashSet::new(), start + Duration::from_secs(2)),
        Err(RecoveryError::Io(_))
    ));

    let recovered: HashMap<_, _> = store
        .recover()
        .unwrap()
        .records
        .into_iter()
        .map(|entry| (entry.record.key, entry.record.text))
        .collect();
    assert_eq!(recovered.len(), 2);
    assert_eq!(recovered.get(&previous.key), Some(&previous.text));
    assert_eq!(recovered.get(&inactive.key), Some(&inactive.text));
    assert!(!store.transaction_journal_path().exists());
    assert!(!store.transaction_commit_path().exists());
}

#[test]
fn evicts_the_oldest_inactive_record_after_committing_the_new_checkpoint() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 2,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let first = checkpoint("first", "a");
    let second = checkpoint("second", "b");
    let third = checkpoint("third", "c");
    let start = SystemTime::now();
    store.checkpoint_at(&first, &HashSet::new(), start).unwrap();
    store
        .checkpoint_at(
            &second,
            &HashSet::from([second.key.clone()]),
            start + Duration::from_secs(1),
        )
        .unwrap();
    store
        .checkpoint_at(
            &third,
            &HashSet::from([second.key.clone(), third.key.clone()]),
            start + Duration::from_secs(2),
        )
        .unwrap();
    let keys: HashSet<_> = store
        .recover()
        .unwrap()
        .records
        .into_iter()
        .map(|entry| entry.record.key)
        .collect();
    assert_eq!(keys, HashSet::from([second.key.clone(), third.key.clone()]));
    let leftovers: Vec<_> = fs::read_dir(store.root())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(leftovers.len(), 2);
    assert!(!store.transaction_journal_path().exists());
    assert!(!store.transaction_commit_path().exists());
    assert!(
        leftovers
            .iter()
            .all(|name| name.ends_with(RECORD_EXTENSION) && !name.starts_with(ARTIFACT_PREFIX)),
        "a successful transaction checkpoint must leave only durable recovery records: {leftovers:?}"
    );
}

#[test]
fn store_active_keys_protect_records_missing_from_dispatch_snapshot() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 1,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let protected = checkpoint("protected", "must survive");
    let incoming = checkpoint("incoming", "new checkpoint");
    let start = SystemTime::now();
    store
        .checkpoint_at(&protected, &HashSet::new(), start)
        .unwrap();

    // This models a dirty edit that lands after a worker captured its
    // dispatch snapshot but before it acquires the store mutation lock.
    store.activate_and_current_token(&protected.key);
    assert!(matches!(
        store.checkpoint_at(&incoming, &HashSet::new(), start + Duration::from_secs(1)),
        Err(RecoveryError::QuotaExceeded { .. })
    ));
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.key, protected.key);

    // Intentional invalidation releases active protection. Recreating the
    // record below is a new generation and may be evicted normally.
    assert!(store.invalidate_and_delete(&protected.key).unwrap());
    store
        .checkpoint_at(&protected, &HashSet::new(), start + Duration::from_secs(2))
        .unwrap();
    store
        .checkpoint_at(&incoming, &HashSet::new(), start + Duration::from_secs(3))
        .unwrap();
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.key, incoming.key);
}

#[test]
fn failed_checkpoint_persist_keeps_planned_inactive_records_recoverable() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 2,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let first = checkpoint("first", "first text");
    let second = checkpoint("second", "second text");
    let third = checkpoint("third", "third text");
    let start = SystemTime::now();
    store.checkpoint_at(&first, &HashSet::new(), start).unwrap();
    store
        .checkpoint_at(&second, &HashSet::new(), start + Duration::from_secs(1))
        .unwrap();

    store.fail_next_persist_for_test();
    let error = store
        .checkpoint_at(&third, &HashSet::new(), start + Duration::from_secs(2))
        .unwrap_err();

    assert!(matches!(error, RecoveryError::Io(_)));
    let records = store.recover().unwrap().records;
    let recovered: HashMap<_, _> = records
        .into_iter()
        .map(|entry| (entry.record.key, entry.record.text))
        .collect();
    assert_eq!(recovered.len(), 2);
    assert_eq!(recovered.get(&first.key), Some(&first.text));
    assert_eq!(recovered.get(&second.key), Some(&second.text));
    assert!(!store.record_path(&third.key).exists());

    let leftovers: Vec<_> = fs::read_dir(store.root())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        leftovers.len(),
        2,
        "unexpected recovery leftovers: {leftovers:?}"
    );
    assert!(
        leftovers
            .iter()
            .all(|name| !name.starts_with(".markturbo-recovery-"))
    );
}

#[test]
fn eviction_cleanup_failure_hides_evicted_record_without_exposing_over_quota_records() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 2,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let first = checkpoint("first", "first");
    let second = checkpoint("second", "second");
    let third = checkpoint("third", "third");
    let start = SystemTime::now();
    store.checkpoint_at(&first, &HashSet::new(), start).unwrap();
    store
        .checkpoint_at(&second, &HashSet::new(), start + Duration::from_secs(1))
        .unwrap();
    let before_eviction = store.recover().unwrap().records;
    let first_at = before_eviction
        .iter()
        .find(|record| record.record.key == first.key)
        .unwrap()
        .record
        .checkpointed_at;
    let second_at = before_eviction
        .iter()
        .find(|record| record.record.key == second.key)
        .unwrap()
        .record
        .checkpointed_at;
    assert!(first_at < second_at);
    store.fail_next_delete_for_test();

    let receipt = store
        .checkpoint_at(&third, &HashSet::new(), start + Duration::from_secs(2))
        .unwrap();
    assert!(
        receipt
            .maintenance
            .issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::CleanupPending { .. }))
    );
    store.fail_next_delete_for_test();
    let scan = store.recover().unwrap();
    assert!(
        scan.issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::CleanupPending { .. }))
    );
    let keys: HashSet<_> = scan
        .records
        .into_iter()
        .map(|entry| entry.record.key)
        .collect();
    assert_eq!(keys, HashSet::from([second.key, third.key]));
}

#[test]
fn unresolved_eviction_cleanup_blocks_later_checkpoints_until_it_can_reconcile() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 2,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let first = checkpoint("blocked-first", "first");
    let second = checkpoint("blocked-second", "second");
    let third = checkpoint("blocked-third", "third");
    let fourth = checkpoint("blocked-fourth", "fourth");
    let start = SystemTime::now();
    store.checkpoint_at(&first, &HashSet::new(), start).unwrap();
    store
        .checkpoint_at(&second, &HashSet::new(), start + Duration::from_secs(1))
        .unwrap();
    store.fail_next_delete_for_test();
    let receipt = store
        .checkpoint_at(&third, &HashSet::new(), start + Duration::from_secs(2))
        .unwrap();
    assert!(
        receipt
            .maintenance
            .issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::CleanupPending { .. }))
    );

    store.fail_next_delete_for_test();
    assert!(
        store
            .checkpoint_at(&fourth, &HashSet::new(), start + Duration::from_secs(3))
            .is_err()
    );
    assert!(!store.record_path(&fourth.key).exists());

    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 2);
    assert!(records.iter().any(|record| record.record.key == third.key));
}

#[test]
fn all_active_records_block_checkpointing_without_eviction() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 2,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let first = checkpoint("first", "a");
    let second = checkpoint("second", "b");
    let third = checkpoint("third", "c");
    let start = SystemTime::now();
    store
        .checkpoint_at(&first, &HashSet::from([first.key.clone()]), start)
        .unwrap();
    store
        .checkpoint_at(
            &second,
            &HashSet::from([first.key.clone(), second.key.clone()]),
            start + Duration::from_secs(1),
        )
        .unwrap();

    let error = store
        .checkpoint_at(
            &third,
            &HashSet::from([first.key.clone(), second.key.clone(), third.key.clone()]),
            start + Duration::from_secs(2),
        )
        .unwrap_err();
    assert!(matches!(error, RecoveryError::QuotaExceeded { .. }));
    let keys: HashSet<_> = store
        .recover()
        .unwrap()
        .records
        .into_iter()
        .map(|entry| entry.record.key)
        .collect();
    assert_eq!(keys, HashSet::from([first.key, second.key]));
}

#[test]
fn total_byte_limit_evicts_after_committing_the_next_record() {
    let first = checkpoint("first", "same size");
    let at = SystemTime::UNIX_EPOCH
        + Duration::from_secs(
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        );
    let bytes = TestProtector
        .protect(&serde_json::to_vec(&DiskRecord::from_checkpoint(&first, at).unwrap()).unwrap())
        .unwrap()
        .len() as u64;
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 50,
        max_record_bytes: bytes + 1,
        max_total_bytes: bytes * 2 - 1,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let second = checkpoint("second", "same size");

    store.checkpoint_at(&first, &HashSet::new(), at).unwrap();
    store
        .checkpoint_at(&second, &HashSet::new(), at + Duration::from_secs(1))
        .unwrap();

    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.key, second.key);
}

#[test]
fn enforces_the_per_record_limit_before_writing() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 50,
        max_record_bytes: 100,
        max_total_bytes: 1_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let error = store
        .checkpoint(&checkpoint("large", &"x".repeat(1_000)), &HashSet::new())
        .unwrap_err();
    assert!(matches!(error, RecoveryError::OversizedCheckpoint { .. }));
    assert!(fs::read_dir(store.root()).unwrap().next().is_none());
}

#[test]
fn atomic_checkpoint_leaves_no_temp_file() {
    let (_dir, store) = test_store();
    let item = checkpoint("atomic", "text");
    store.checkpoint(&item, &HashSet::new()).unwrap();

    let names: Vec<_> = fs::read_dir(store.root())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 1, "unexpected recovery leftovers: {names:?}");
    assert!(names[0].ends_with(RECORD_EXTENSION));
    assert!(!names[0].starts_with(".markturbo-recovery-"));
}
