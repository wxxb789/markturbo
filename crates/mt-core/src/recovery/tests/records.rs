use super::*;

#[test]
fn round_trips_cjk_emoji_and_save_metadata() {
    let (_dir, store) = test_store();
    let checkpoint = checkpoint("one", "中文内容\nemoji: \u{1f680}\n");
    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();

    let scan = store.recover().unwrap();
    assert!(scan.issues.is_empty());
    assert_eq!(scan.records.len(), 1);
    assert_eq!(scan.records[0].record.text, checkpoint.text);
    assert_eq!(scan.records[0].record.metadata, checkpoint.metadata);
    assert!(
        !scan.records[0].source_conflicted,
        "untitled buffers have no source conflict"
    );
}

#[test]
fn disk_file_stamp_round_trips_object_identity_and_omits_none() {
    let stamp = FileStamp {
        modified: Some(UNIX_EPOCH + Duration::from_secs(42)),
        len: 9,
        digest: [7; 32],
        object_id: Some(FileObjectId {
            volume_serial_number: 12,
            file_id: [3; 16],
        }),
    };
    let disk = DiskFileStamp::from_stamp(&stamp).unwrap();
    assert_eq!(disk.into_stamp().unwrap(), stamp);

    let none = DiskFileStamp::from_stamp(&FileStamp {
        object_id: None,
        ..stamp
    })
    .unwrap();
    let json = serde_json::to_string(&none).unwrap();
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(
        contains_key_where(&value, &|key: &str| key == "digest"),
        "the walk must see the stamp's own keys"
    );
    assert!(
        !contains_key_where(&value, &|key: &str| key.contains("object_id")),
        "portable recovery records omit unavailable object identities"
    );
    let mut renamed = value.clone();
    renamed["source_object_id"] = serde_json::Value::Null;
    assert!(
        contains_key_where(&renamed, &|key: &str| key.contains("object_id")),
        "a renamed object identity field must fail the omission check"
    );
}

#[test]
fn old_record_without_object_identity_recovers() {
    let (_dir, store) = test_store();
    let checkpoint = checkpoint("old-record", "preserved text\n");
    let disk = DiskRecord::from_checkpoint(&checkpoint, SystemTime::now()).unwrap();
    let plaintext = serde_json::to_vec(&disk).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&plaintext).unwrap();
    assert!(
        contains_key_where(&value, &|key: &str| key == "digest"),
        "the walk must see the record's keys"
    );
    assert!(
        !contains_key_where(&value, &|key: &str| key.contains("object_id")),
        "the old record format has no object identity field"
    );
    let mut renamed = value.clone();
    renamed["metadata"]["original_stamp"]["source_object_id"] = serde_json::Value::Null;
    assert!(
        contains_key_where(&renamed, &|key: &str| key.contains("object_id")),
        "a renamed object identity field must fail the omission check"
    );
    let ciphertext = store.protector.protect(&plaintext).unwrap();
    store
        .atomic_write(&store.record_path(&checkpoint.key), &ciphertext)
        .unwrap();

    let scan = store.recover().unwrap();
    assert_eq!(scan.records.len(), 1);
    assert_eq!(scan.records[0].record.text, checkpoint.text);
    assert_eq!(
        scan.records[0].record.metadata.original_stamp.object_id,
        None
    );
}

#[cfg(windows)]
#[test]
fn old_source_stamp_without_identity_recovers_as_conflicted() {
    let (dir, store) = test_store();
    let source = dir.path().join("source.md");
    fs::write(&source, "source\n").unwrap();
    let loaded = crate::document::io::load(&source).unwrap();
    assert!(
        loaded.stamp.object_id.is_some(),
        "a normal Windows source must provide an object identity"
    );
    let mut checkpoint = checkpoint("old-source", "recovered text\n");
    checkpoint.metadata = RecoveryMetadata::from_loaded_file(&loaded);
    checkpoint.metadata.original_stamp.object_id = None;
    let disk = DiskRecord::from_checkpoint(&checkpoint, SystemTime::now()).unwrap();
    let plaintext = serde_json::to_vec(&disk).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&plaintext).unwrap();
    assert!(
        contains_key_where(&value, &|key: &str| key == "digest"),
        "the walk must see the record's keys"
    );
    assert!(
        !contains_key_where(&value, &|key: &str| key.contains("object_id")),
        "the old stamp format has no object identity field"
    );
    let mut renamed = value.clone();
    renamed["metadata"]["original_stamp"]["source_object_id"] = serde_json::Value::Null;
    assert!(
        contains_key_where(&renamed, &|key: &str| key.contains("object_id")),
        "a renamed object identity field must fail the omission check"
    );
    let ciphertext = store.protector.protect(&plaintext).unwrap();
    store
        .atomic_write(&store.record_path(&checkpoint.key), &ciphertext)
        .unwrap();

    let scan = store.recover().unwrap();
    assert_eq!(scan.records.len(), 1);
    assert!(
        scan.records[0].source_conflicted,
        "a legacy stamp cannot authorize overwrite of a current identified source"
    );
}

#[test]
fn detects_a_changed_source_as_conflicted() {
    let (dir, store) = test_store();
    let source = dir.path().join("source.md");
    fs::write(&source, "before\n").unwrap();
    let loaded = crate::document::io::load(&source).unwrap();
    let mut checkpoint = checkpoint("source", "new text\n");
    checkpoint.metadata = RecoveryMetadata::from_loaded_file(&loaded);
    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();
    fs::write(&source, "external rewrite\n").unwrap();

    let scan = store.recover().unwrap();
    assert!(scan.records[0].source_conflicted);
}

#[cfg(windows)]
#[test]
fn retargeted_symlink_to_locked_target_recovers_as_conflicted() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let (dir, store) = test_store();
    let original = dir.path().join("original.md");
    let alternate = dir.path().join("alternate.md");
    let source = dir.path().join("source.md");
    fs::write(&original, "original\n").unwrap();
    fs::write(&alternate, "alternate\n").unwrap();
    if let Err(error) = std::os::windows::fs::symlink_file(&original, &source) {
        eprintln!("skipping file-symlink test: {error}");
        return;
    }
    let loaded = crate::document::io::load(&source).unwrap();
    let checkpoint = RecoveryCheckpoint {
        key: RecoveryKey::for_path(&source),
        text: "recovered text\n".to_owned(),
        metadata: RecoveryMetadata::from_loaded_file(&loaded),
        revision: None,
    };
    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();

    fs::remove_file(&source).unwrap();
    std::os::windows::fs::symlink_file(&alternate, &source).unwrap();
    let _target_lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&alternate)
        .unwrap();

    let scan = store.recover().unwrap();
    assert_eq!(scan.records.len(), 1);
    assert!(scan.records[0].source_conflicted);
}

#[cfg(windows)]
#[test]
fn unchanged_symlinked_legacy_source_recovers_without_conflict() {
    let (dir, store) = test_store();
    let target = dir.path().join("legacy.txt");
    let source = dir.path().join("source.txt");
    fs::write(&target, b"\xD6\xD0\xCE\xC4\r\n").unwrap();
    if let Err(error) = std::os::windows::fs::symlink_file(&target, &source) {
        eprintln!("skipping file-symlink test: {error}");
        return;
    }
    let loaded = crate::document::io::load(&source).unwrap();
    assert_eq!(loaded.encoding.name(), "GBK");
    let checkpoint = RecoveryCheckpoint {
        key: RecoveryKey::for_path(&source),
        text: loaded.text.clone(),
        metadata: RecoveryMetadata::from_loaded_file(&loaded),
        revision: None,
    };
    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();

    let scan = store.recover().unwrap();
    assert_eq!(scan.records.len(), 1);
    assert!(!scan.records[0].source_conflicted);
}

#[test]
fn malformed_oversized_expired_and_unreadable_records_are_reported() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 50,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    fs::write(
        store.record_path(&RecoveryKey::for_document_id("malformed")),
        b"not json after decryption",
    )
    .unwrap();
    fs::write(
        store.record_path(&RecoveryKey::for_document_id("oversized")),
        vec![0; 10_001],
    )
    .unwrap();

    let expired = checkpoint("expired", "x");
    write_record_at(
        &store,
        &expired,
        SystemTime::now() - Duration::from_secs(7 * 24 * 60 * 60),
    );
    let unreadable_store = RecoveryStore::new_at_with_limits(
        store.root().to_path_buf(),
        Arc::new(UnreadableProtector),
        RecoveryLimits {
            max_records: 50,
            max_record_bytes: 10_000,
            max_total_bytes: 20_000,
            max_age: Duration::from_secs(7 * 24 * 60 * 60),
        },
    )
    .unwrap();

    let scan = unreadable_store.recover().unwrap();
    assert!(scan.records.is_empty());
    assert!(
        scan.issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::Unreadable { .. }))
    );

    let scan = store.recover().unwrap();
    assert!(
        scan.issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::Malformed { .. }))
    );
    assert!(
        scan.issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::Oversized { .. }))
    );
    assert!(
        scan.issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::Expired { .. }))
    );
}

#[test]
fn noncanonical_recovery_filenames_are_ignored_without_cleanup() {
    let (_dir, store) = test_store();
    let junk = store.root().join("junk.mtrecovery");
    let uppercase = store.root().join(format!("{}.mtrecovery", "A".repeat(64)));
    fs::write(&junk, b"not a managed recovery record").unwrap();
    fs::write(&uppercase, b"not a managed recovery record").unwrap();

    let scan = store.recover().unwrap();
    assert!(scan.records.is_empty());
    assert!(scan.issues.is_empty());
    store.prune().unwrap();
    assert!(junk.exists());
    assert!(uppercase.exists());
}

#[test]
fn replayed_ciphertext_at_another_canonical_key_is_pruned_and_cannot_revive() {
    let (_dir, store) = test_store();
    let source = checkpoint("replay-source", "source checkpoint");
    let replay_key = RecoveryKey::for_document_id("replay-destination");
    store.checkpoint(&source, &HashSet::new()).unwrap();
    let replay = store.record_path(&replay_key);
    fs::copy(store.record_path(&source.key), &replay).unwrap();

    let scan = store.recover().unwrap();
    assert_eq!(scan.records.len(), 1);
    assert_eq!(scan.records[0].record.key, source.key);
    assert!(
        scan.issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::Malformed { path } if path == &replay))
    );

    store.invalidate_and_delete(&source.key).unwrap();
    assert!(store.recover().unwrap().records.is_empty());
    store.prune().unwrap();
    assert!(!replay.exists());
}

#[test]
fn startup_maintenance_removes_invalid_records_and_reports_unreadable_ones() {
    let limits = RecoveryLimits {
        max_records: 50,
        max_record_bytes: 100,
        max_total_bytes: 1_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    };
    let (_dir, store) = test_store_with_limits(limits);
    let malformed = store.record_path(&RecoveryKey::for_document_id("malformed"));
    let oversized = store.record_path(&RecoveryKey::for_document_id("oversized"));
    fs::write(&malformed, b"not json after decryption").unwrap();
    fs::write(&oversized, vec![0; 101]).unwrap();

    let maintenance = store.prune().unwrap();
    assert!(
        maintenance
            .issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::Malformed { path } if path == &malformed))
    );
    assert!(
        maintenance.issues.iter().any(
            |issue| matches!(issue, RecoveryIssue::Oversized { path, .. } if path == &oversized)
        )
    );
    assert!(!malformed.exists());
    assert!(!oversized.exists());

    let unreadable = store.record_path(&RecoveryKey::for_document_id("unreadable"));
    fs::write(&unreadable, b"encrypted checkpoint").unwrap();
    let unreadable_store = RecoveryStore::new_at_with_limits(
        store.root().to_path_buf(),
        Arc::new(UnreadableProtector),
        limits,
    )
    .unwrap();

    let maintenance = unreadable_store.prune().unwrap();
    assert!(
        maintenance.issues.iter().any(
            |issue| matches!(issue, RecoveryIssue::Unreadable { path } if path == &unreadable)
        )
    );
    assert!(unreadable.exists());
}

#[test]
fn locked_retired_artifact_does_not_block_valid_recovery() {
    let (_dir, store) = test_store();
    let valid = checkpoint("valid-with-retired", "valid checkpoint");
    store.checkpoint(&valid, &HashSet::new()).unwrap();
    let retired = store
        .root()
        .join(".markturbo-recovery-retired-b000000000000000");
    fs::write(&retired, b"retired checkpoint").unwrap();
    store.fail_next_delete_for_test();

    let maintenance = store.prune().unwrap();
    assert!(
        maintenance.issues.iter().any(
            |issue| matches!(issue, RecoveryIssue::CleanupPending { path } if path == &retired)
        )
    );
    assert!(retired.exists());
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, valid.text);
}

#[test]
fn locked_expired_record_does_not_block_valid_recovery() {
    let (_dir, store) = test_store();
    let valid = checkpoint("valid-with-expired", "valid checkpoint");
    let expired = checkpoint("locked-expired", "expired checkpoint");
    store.checkpoint(&valid, &HashSet::new()).unwrap();
    write_record_at(
        &store,
        &expired,
        SystemTime::now() - RecoveryLimits::default().max_age,
    );
    let expired_path = store.record_path(&expired.key);
    store.fail_next_delete_for_test();

    let maintenance = store.prune().unwrap();
    assert!(maintenance.issues.iter().any(
        |issue| matches!(issue, RecoveryIssue::CleanupPending { path } if path == &expired_path)
    ));
    assert!(expired_path.exists());
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, valid.text);
}

#[test]
fn locked_invalid_record_does_not_block_valid_recovery() {
    let (_dir, store) = test_store();
    let valid = checkpoint("valid-with-invalid", "valid checkpoint");
    store.checkpoint(&valid, &HashSet::new()).unwrap();
    let invalid = store.record_path(&RecoveryKey::for_document_id("locked-invalid"));
    fs::write(&invalid, b"not encrypted json").unwrap();
    store.fail_next_delete_for_test();

    let maintenance = store.prune().unwrap();
    assert!(
        maintenance.issues.iter().any(
            |issue| matches!(issue, RecoveryIssue::CleanupPending { path } if path == &invalid)
        )
    );
    assert!(invalid.exists());
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, valid.text);
}

#[test]
fn undeleted_retired_artifact_keeps_its_quota_reservation() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 2,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let valid = checkpoint("quota-valid", "valid checkpoint");
    store.checkpoint(&valid, &HashSet::new()).unwrap();
    let retired = store
        .root()
        .join(".markturbo-recovery-retired-c000000000000000");
    fs::write(&retired, b"retired checkpoint").unwrap();
    let retired_bytes = fs::metadata(&retired).unwrap().len();

    store.fail_next_delete_for_test();
    {
        let _guard = store.lock_mutations();
        let pruned = store.prune_locked(SystemTime::now()).unwrap();
        assert_eq!(pruned.scan.known_record_count, 2);
        assert_eq!(
            pruned.scan.known_record_sizes.get(&retired),
            Some(&retired_bytes)
        );
        assert!(pruned.maintenance.issues.iter().any(
            |issue| matches!(issue, RecoveryIssue::CleanupPending { path } if path == &retired)
        ));
    }

    store.fail_next_delete_for_test();
    let error = store
        .checkpoint_at(
            &checkpoint("quota-next", "next checkpoint"),
            &HashSet::from([valid.key]),
            SystemTime::now(),
        )
        .unwrap_err();
    assert!(matches!(error, RecoveryError::QuotaExceeded { .. }));
    assert!(retired.exists());
}

#[test]
fn malformed_and_oversized_records_reserve_known_quota_before_decoding() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 50,
        max_record_bytes: 100,
        max_total_bytes: 1_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let malformed = store.record_path(&RecoveryKey::for_document_id("malformed"));
    let oversized = store.record_path(&RecoveryKey::for_document_id("oversized"));
    fs::write(&malformed, b"not encrypted JSON").unwrap();
    fs::write(&oversized, vec![0; 101]).unwrap();

    let _guard = store.lock_mutations();
    let scan = store.scan_retention_locked(SystemTime::now()).unwrap();
    assert_eq!(scan.known_record_count, 2);
    assert_eq!(scan.known_bytes, 119);
    assert_eq!(scan.known_record_sizes.get(&malformed), Some(&18));
    assert_eq!(scan.known_record_sizes.get(&oversized), Some(&101));
    assert!(
        scan.issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::Malformed { path } if path == &malformed))
    );
    assert!(scan.issues.iter().any(
        |issue| matches!(issue, RecoveryIssue::Oversized { path, bytes: 101 } if path == &oversized)
    ));
}

#[test]
fn unreadable_records_count_toward_the_record_limit_before_checkpointing() {
    let limits = RecoveryLimits {
        max_records: 1,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    };
    let (_dir, writable_store) = test_store_with_limits(limits);
    let unreadable = checkpoint("unreadable", "saved text");
    write_record_at(&writable_store, &unreadable, SystemTime::now());
    let store = RecoveryStore::new_at_with_limits(
        writable_store.root().to_path_buf(),
        Arc::new(WriteOnlyProtector),
        limits,
    )
    .unwrap();

    let error = store
        .checkpoint(&checkpoint("next", "new text"), &HashSet::new())
        .unwrap_err();

    assert!(matches!(error, RecoveryError::QuotaExceeded { .. }));
    assert_eq!(fs::read_dir(store.root()).unwrap().count(), 1);
}

#[test]
fn unreadable_records_count_toward_the_total_byte_limit_before_checkpointing() {
    let limits = RecoveryLimits {
        max_records: 50,
        max_record_bytes: 10_000,
        max_total_bytes: 1,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    };
    let (_dir, writable_store) = test_store_with_limits(limits);
    let unreadable = checkpoint("unreadable", "saved text");
    write_record_at(&writable_store, &unreadable, SystemTime::now());
    let existing_bytes = fs::metadata(writable_store.record_path(&unreadable.key))
        .unwrap()
        .len();
    let store = RecoveryStore::new_at_with_limits(
        writable_store.root().to_path_buf(),
        Arc::new(WriteOnlyProtector),
        RecoveryLimits {
            max_total_bytes: existing_bytes,
            ..limits
        },
    )
    .unwrap();

    let error = store
        .checkpoint(&checkpoint("next", "new text"), &HashSet::new())
        .unwrap_err();

    assert!(matches!(error, RecoveryError::QuotaExceeded { .. }));
    assert_eq!(fs::read_dir(store.root()).unwrap().count(), 1);
}

#[test]
fn prune_removes_expired_records_without_touching_source_files() {
    let (dir, store) = test_store();
    let source = dir.path().join("source.md");
    fs::write(&source, "source stays put\n").unwrap();
    let mut item = checkpoint("expired", "saved text");
    item.metadata.source_path = Some(source.clone());
    write_record_at(
        &store,
        &item,
        SystemTime::now() - Duration::from_secs(7 * 24 * 60 * 60),
    );

    let maintenance = store.prune().unwrap();
    assert_eq!(maintenance.removed_expired, 1);
    assert_eq!(fs::read_to_string(source).unwrap(), "source stays put\n");
}

#[test]
fn completed_checkpoint_prunes_expired_records() {
    let (_dir, store) = test_store();
    let expired = checkpoint("expired", "old");
    write_record_at(
        &store,
        &expired,
        SystemTime::now() - Duration::from_secs(7 * 24 * 60 * 60),
    );
    assert_eq!(store.retention_scan_count_for_test(), 0);

    let receipt = store
        .checkpoint(&checkpoint("current", "new"), &HashSet::new())
        .unwrap();
    assert_eq!(receipt.maintenance.removed_expired, 1);
    assert_eq!(
        store.retention_scan_count_for_test(),
        1,
        "checkpoint should reuse the pre-prune retention scan instead of rescanning after commit"
    );
    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, "new");
}

#[test]
fn batch_checkpoints_scan_retention_once_and_restore_each_exact_text() {
    let (_dir, store) = test_store();
    let expired = checkpoint("batch-expired", "expired text");
    let first = checkpoint("batch-first", "first exact text\n");
    let second = checkpoint("batch-second", "second exact text \u{1f680}\n");
    write_record_at(
        &store,
        &expired,
        SystemTime::now() - Duration::from_secs(7 * 24 * 60 * 60),
    );
    let first_token = store.current_token(&first.key);
    let second_token = store.current_token(&second.key);

    let batch = store.checkpoint_batch_if_current(
        [
            RecoveryCheckpointAttempt {
                checkpoint: &first,
                token: &first_token,
            },
            RecoveryCheckpointAttempt {
                checkpoint: &second,
                token: &second_token,
            },
        ],
        &HashSet::new(),
    );

    assert!(matches!(
        batch.outcomes.as_slice(),
        [
            CheckpointBatchOutcome::Written,
            CheckpointBatchOutcome::Written
        ]
    ));
    assert_eq!(store.retention_scan_count_for_test(), 1);
    assert_eq!(batch.maintenance.removed_expired, 1);
    let recovered: HashMap<_, _> = store
        .recover()
        .unwrap()
        .records
        .into_iter()
        .map(|entry| (entry.record.key, entry.record.text))
        .collect();
    assert_eq!(recovered.get(&first.key), Some(&first.text));
    assert_eq!(recovered.get(&second.key), Some(&second.text));
}

#[test]
fn retention_scan_keeps_only_a_descriptor_while_recovery_keeps_the_payload() {
    let (dir, store) = test_store();
    let mut checkpoint = checkpoint("retention-descriptor", "exact retained text\\n");
    checkpoint.metadata.source_path = Some(dir.path().join("missing-source.md"));
    let expected_path = store.record_path(&checkpoint.key);

    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();
    let expected_bytes = fs::metadata(&expected_path).unwrap().len();

    let retention_record = {
        let _guard = store.lock_mutations();
        let scan = store.scan_retention_locked(SystemTime::now()).unwrap();
        assert_eq!(scan.records.len(), 1);
        scan.records.into_iter().next().unwrap()
    };
    assert_eq!(retention_record.path, expected_path);
    assert_eq!(retention_record.bytes, expected_bytes);
    assert!(
        retention_record.recovered.is_none(),
        "retention scans must discard checkpoint text and metadata after validation"
    );
    assert_eq!(retention_record.key, checkpoint.key);

    let recovered = store.recover().unwrap();
    assert!(recovered.issues.is_empty());
    assert_eq!(recovered.records.len(), 1);
    assert_eq!(recovered.records[0].record.text, checkpoint.text);
    assert_eq!(recovered.records[0].record.metadata, checkpoint.metadata);
    assert_eq!(
        retention_record.checkpointed_at,
        recovered.records[0].record.checkpointed_at
    );
    assert!(recovered.records[0].source_conflicted);
}

#[test]
fn loaded_file_metadata_round_trips_without_losing_identity() {
    let loaded = LoadedFile {
        path: PathBuf::from("C:/notes/计划.md"),
        text: "first line
second line 🦀
"
        .to_owned(),
        stamp: FileStamp {
            modified: Some(UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
            len: 41,
            digest: [9; 32],
            object_id: Some(FileObjectId {
                volume_serial_number: 7,
                file_id: [3; 16],
            }),
        },
        skill_origin: None,
        newline: Newline::Crlf,
        had_bom: true,
        encoding: encoding_rs::GBK,
        decode_had_errors: true,
        source_identity: SourceIdentity::SymbolicLink {
            link_target: PathBuf::from("计划.md"),
            resolved_target: PathBuf::from("real.md"),
        },
    };
    let record = RecoveryRecord {
        key: RecoveryKey::for_path(&loaded.path),
        text: loaded.text.clone(),
        metadata: RecoveryMetadata::from_loaded_file(&loaded),
        checkpointed_at: UNIX_EPOCH + Duration::from_secs(1_700_000_001),
        revision: None,
    };

    let restored = record.to_loaded_file(Path::new("ignored.md"));
    assert_eq!(restored.path, loaded.path);
    assert_eq!(restored.text, loaded.text);
    assert_eq!(restored.stamp, loaded.stamp);
    assert!(restored.skill_origin.is_none());
    assert_eq!(restored.newline, loaded.newline);
    assert_eq!(restored.had_bom, loaded.had_bom);
    assert_eq!(restored.encoding.name(), loaded.encoding.name());
    assert_eq!(restored.decode_had_errors, loaded.decode_had_errors);
    assert_eq!(restored.source_identity, loaded.source_identity);

    // An untitled buffer drops the source path; the caller's placeholder
    // names the restored buffer until its tab owns that identity.
    let mut expected_untitled = RecoveryMetadata::from_loaded_file(&loaded);
    expected_untitled.source_path = None;
    let untitled = RecoveryRecord {
        metadata: RecoveryMetadata::for_untitled_buffer(&loaded),
        ..record
    };
    assert_eq!(untitled.metadata, expected_untitled);
    let restored = untitled.to_loaded_file(Path::new("Untitled-1.md"));
    assert_eq!(restored.path, PathBuf::from("Untitled-1.md"));
    assert_eq!(restored.text, loaded.text);
    assert_eq!(restored.source_identity, loaded.source_identity);
}
