use super::*;

fn transaction_for_test(
    target: &Path,
    new_staged: &Path,
    staged: Vec<(&Path, &Path)>,
) -> RecoveryTransaction {
    RecoveryTransaction {
        version: TRANSACTION_VERSION,
        target_name: recovery_filename(target).unwrap(),
        new_staged_name: recovery_filename(new_staged).unwrap(),
        staged: staged
            .into_iter()
            .map(|(original, staged)| RecoveryTransactionEntry {
                original_name: recovery_filename(original).unwrap(),
                staged_name: recovery_filename(staged).unwrap(),
            })
            .collect(),
    }
}

#[test]
fn rollback_journal_cleanup_preserves_expired_target_and_blocks_checkpoint() {
    let (_dir, store) = test_store();
    let previous = checkpoint("rollback-blocked", "previous checkpoint");
    let latest = checkpoint("rollback-blocked", "latest checkpoint");
    write_record_at(
        &store,
        &previous,
        SystemTime::now() - RecoveryLimits::default().max_age - Duration::from_secs(1),
    );
    let original = store.record_path(&previous.key);
    let staged = store
        .root()
        .join(".markturbo-recovery-stage-d000000000000000");
    let new_staged = store
        .root()
        .join(".markturbo-recovery-new-e000000000000000");
    fs::rename(&original, &staged).unwrap();
    let transaction = transaction_for_test(&original, &new_staged, vec![(&original, &staged)]);
    store.write_transaction_journal(&transaction).unwrap();

    store.fail_next_delete_for_test();
    let maintenance = store.prune().unwrap();
    assert_eq!(maintenance.removed_expired, 0);
    assert!(maintenance.issues.iter().any(|issue| matches!(
        issue,
        RecoveryIssue::CleanupPending { path }
            if path == &store.transaction_journal_path()
    )));
    assert!(
        maintenance
            .issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::Expired { path } if path == &original))
    );
    assert!(original.exists());
    let before = fs::read(&original).unwrap();

    store.fail_next_delete_for_test();
    assert!(matches!(
        store.checkpoint(&latest, &HashSet::new()),
        Err(RecoveryError::Unavailable(
            "recovery transaction cleanup is pending"
        ))
    ));
    assert_eq!(fs::read(&original).unwrap(), before);
    assert!(store.transaction_journal_path().exists());

    let scan = store.recover().unwrap();
    assert!(scan.records.is_empty());
    assert!(
        scan.issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::Expired { path } if path == &original))
    );
    assert!(original.exists());
    assert!(!store.transaction_journal_path().exists());
    store.prune().unwrap();
    assert!(!original.exists());
    store.checkpoint(&latest, &HashSet::new()).unwrap();
    assert_eq!(store.recover().unwrap().records[0].record.text, latest.text);
}

#[test]
fn committed_cleanup_pending_blocks_retirement_target_mutation() {
    let (_dir, store) = test_store_with_limits(RecoveryLimits {
        max_records: 2,
        max_record_bytes: 10_000,
        max_total_bytes: 20_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    });
    let first = checkpoint("retirement-block-first", "first checkpoint");
    let second = checkpoint("retirement-block-second", "second checkpoint");
    let third = checkpoint("retirement-block-third", "third checkpoint");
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

    let target = store.record_path(&third.key);
    let before = fs::read(&target).unwrap();
    let ticket = store.begin_retirement(&third.key).unwrap();
    let marker = store.retirement_marker_path_for_key(&third.key);
    store.fail_next_delete_for_test();
    assert!(matches!(
        store.complete_retirement(ticket),
        Ok(RetirementCompletion::CleanupPending {
            error: RecoveryError::Unavailable("recovery transaction cleanup is pending")
        })
    ));
    assert_eq!(fs::read(&target).unwrap(), before);
    assert!(marker.exists());
    assert!(store.transaction_journal_path().exists());
    assert!(
        fs::read_dir(store.root())
            .unwrap()
            .all(|entry| !is_retired_path(&entry.unwrap().path()))
    );

    store.fail_next_delete_for_test();
    let pending = store.recover().unwrap();
    assert_eq!(pending.records.len(), 1);
    assert_eq!(pending.records[0].record.key, second.key);
    assert!(
        pending
            .issues
            .iter()
            .any(|issue| matches!(issue, RecoveryIssue::CleanupPending { .. }))
    );
    assert_eq!(fs::read(&target).unwrap(), before);
    assert!(target.exists());
    assert!(marker.exists());
    assert!(store.transaction_journal_path().exists());

    let scan = store.recover().unwrap();
    assert_eq!(scan.records.len(), 1);
    assert_eq!(scan.records[0].record.key, second.key);
    assert!(!target.exists());
    assert!(!marker.exists());
    assert!(!store.transaction_journal_path().exists());
}

#[test]
fn transaction_journal_rejects_marker_names_in_data_roles() {
    let (_dir, store) = test_store();
    let target = store.record_path(&RecoveryKey::for_document_id("protocol-target"));
    let original = store.record_path(&RecoveryKey::for_document_id("protocol-original"));
    let valid_new = store
        .root()
        .join(".markturbo-recovery-new-1000000000000000");
    let valid_stage = store
        .root()
        .join(".markturbo-recovery-stage-2000000000000000");
    let retirement_marker =
        store.retirement_marker_path_for_key(&RecoveryKey::for_document_id("protocol-marker"));
    let forbidden = [
        store.transaction_journal_path(),
        store.transaction_commit_path(),
        retirement_marker,
    ];

    for forbidden in forbidden {
        let invalid_new =
            transaction_for_test(&target, &forbidden, vec![(&original, &valid_stage)]);
        fs::write(
            store.transaction_journal_path(),
            serde_json::to_vec(&invalid_new).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            store.recover(),
            Err(RecoveryError::Unavailable(
                "recovery transaction journal is unsupported"
            ))
        ));

        let invalid_stage =
            transaction_for_test(&target, &valid_new, vec![(&original, &forbidden)]);
        fs::write(
            store.transaction_journal_path(),
            serde_json::to_vec(&invalid_stage).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            store.recover(),
            Err(RecoveryError::Unavailable(
                "recovery transaction journal is unsupported"
            ))
        ));
    }
}

#[test]
fn transaction_artifact_grammar_requires_role_and_lowercase_hex_id() {
    assert!(is_transaction_artifact_name(
        ".markturbo-recovery-new-0123456789abcdef",
        "new"
    ));
    assert!(is_transaction_artifact_name(
        ".markturbo-recovery-stage-fedcba9876543210",
        "stage"
    ));
    assert!(!is_transaction_artifact_name(
        ".markturbo-recovery-stage-0123456789abcdef",
        "new"
    ));
    assert!(!is_transaction_artifact_name(
        ".markturbo-recovery-new-0123456789abcde",
        "new"
    ));
    assert!(!is_transaction_artifact_name(
        ".markturbo-recovery-new-0123456789abcdeF",
        "new"
    ));
    assert!(!is_transaction_artifact_name(
        ".markturbo-recovery-new-0123456789abcdef0",
        "new"
    ));
}

#[test]
fn protocol_json_rejects_unknown_fields() {
    let (_dir, store) = test_store();
    let target = store.record_path(&RecoveryKey::for_document_id("unknown-field-target"));
    let original = store.record_path(&RecoveryKey::for_document_id("unknown-field-original"));
    let new_staged = store
        .root()
        .join(".markturbo-recovery-new-3000000000000000");
    let staged = store
        .root()
        .join(".markturbo-recovery-stage-4000000000000000");
    let transaction = transaction_for_test(&target, &new_staged, vec![(&original, &staged)]);
    let mut journal = serde_json::to_value(&transaction).unwrap();
    journal
        .as_object_mut()
        .unwrap()
        .insert("unknown".to_owned(), serde_json::Value::Bool(true));
    fs::write(
        store.transaction_journal_path(),
        serde_json::to_vec(&journal).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        store.recover(),
        Err(RecoveryError::Unavailable(
            "recovery transaction journal is invalid"
        ))
    ));

    let mut journal = serde_json::to_value(&transaction).unwrap();
    journal["staged"][0]["unknown"] = serde_json::Value::Bool(true);
    fs::write(
        store.transaction_journal_path(),
        serde_json::to_vec(&journal).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        store.recover(),
        Err(RecoveryError::Unavailable(
            "recovery transaction journal is invalid"
        ))
    ));

    fs::remove_file(store.transaction_journal_path()).unwrap();
    let item = checkpoint("unknown-retirement-field", "checkpoint");
    store.checkpoint(&item, &HashSet::new()).unwrap();
    let marker = store.retirement_marker_path_for_key(&item.key);
    fs::write(
        &marker,
        serde_json::to_vec(&serde_json::json!({
            "version": RETIREMENT_MARKER_VERSION,
            "keys": [item.key.as_str()],
            "unknown": true,
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(matches!(
        store.recover(),
        Err(RecoveryError::Serialization(_))
    ));
    assert!(store.record_path(&item.key).exists());
}

#[test]
fn transaction_journal_creation_does_not_clobber_an_existing_journal() {
    let (_dir, store) = test_store();
    let first_target = store.record_path(&RecoveryKey::for_document_id("first-target"));
    let first_original = store.record_path(&RecoveryKey::for_document_id("first-original"));
    let first_new = store
        .root()
        .join(".markturbo-recovery-new-5000000000000000");
    let first_stage = store
        .root()
        .join(".markturbo-recovery-stage-6000000000000000");
    let first = transaction_for_test(
        &first_target,
        &first_new,
        vec![(&first_original, &first_stage)],
    );
    store.write_transaction_journal(&first).unwrap();
    let original_bytes = fs::read(store.transaction_journal_path()).unwrap();

    let second_target = store.record_path(&RecoveryKey::for_document_id("second-target"));
    let second_original = store.record_path(&RecoveryKey::for_document_id("second-original"));
    let second_new = store
        .root()
        .join(".markturbo-recovery-new-7000000000000000");
    let second_stage = store
        .root()
        .join(".markturbo-recovery-stage-8000000000000000");
    let second = transaction_for_test(
        &second_target,
        &second_new,
        vec![(&second_original, &second_stage)],
    );

    assert!(matches!(
        store.write_transaction_journal(&second),
        Err(RecoveryError::Io(error)) if error.kind() == io::ErrorKind::AlreadyExists
    ));
    assert_eq!(
        fs::read(store.transaction_journal_path()).unwrap(),
        original_bytes
    );
}

#[test]
fn presence_permission_denied_is_not_treated_as_absence() {
    let (_dir, store) = test_store();
    let journal = store.transaction_journal_path();
    store.fail_next_presence_for_test(journal);
    assert!(matches!(
        store.recover(),
        Err(RecoveryError::Io(error)) if error.kind() == io::ErrorKind::PermissionDenied
    ));

    for probe in ["target", "commit", "new", "original", "stage"] {
        let (_dir, store) = test_store();
        let original_checkpoint = checkpoint("presence-original", "checkpoint");
        store
            .checkpoint(&original_checkpoint, &HashSet::new())
            .unwrap();
        let target = store.record_path(&RecoveryKey::for_document_id("presence-target"));
        let original = store.record_path(&original_checkpoint.key);
        let new_staged = store
            .root()
            .join(".markturbo-recovery-new-9000000000000000");
        let staged = store
            .root()
            .join(".markturbo-recovery-stage-a000000000000000");
        let transaction = transaction_for_test(&target, &new_staged, vec![(&original, &staged)]);
        store.write_transaction_journal(&transaction).unwrap();
        let probe_path = match probe {
            "target" => target,
            "commit" => store.transaction_commit_path(),
            "new" => new_staged,
            "original" => original,
            "stage" => staged,
            _ => unreachable!(),
        };
        store.fail_next_presence_for_test(probe_path);
        assert!(matches!(
            store.recover(),
            Err(RecoveryError::Io(error)) if error.kind() == io::ErrorKind::PermissionDenied
        ));
    }

    let (_dir, store) = test_store();
    let item = checkpoint("presence-retirement", "checkpoint");
    store.checkpoint(&item, &HashSet::new()).unwrap();
    let ticket = store.begin_retirement(&item.key).unwrap();
    store.fail_next_presence_for_test(store.retirement_marker_path_for_key(&item.key));
    assert!(matches!(
        store.recover(),
        Err(RecoveryError::Io(error)) if error.kind() == io::ErrorKind::PermissionDenied
    ));

    let retired = store
        .root()
        .join(".markturbo-recovery-retired-0000000000000000");
    store.fail_next_presence_for_test(retired);
    assert!(matches!(
        store.complete_retirement(ticket),
        Ok(RetirementCompletion::CleanupPending {
            error: RecoveryError::Io(error)
        }) if error.kind() == io::ErrorKind::PermissionDenied
    ));
}

#[test]
fn uncommitted_transaction_restores_staged_old_records() {
    let (_dir, store) = test_store();
    let first = checkpoint("transaction-old", "old checkpoint");
    let replacement = checkpoint("transaction-new", "new checkpoint");
    store.checkpoint(&first, &HashSet::new()).unwrap();
    let original = store.record_path(&first.key);
    let staged = store
        .root()
        .join(".markturbo-recovery-stage-0000000000000001");
    let new_staged = store
        .root()
        .join(".markturbo-recovery-new-0000000000000002");
    fs::rename(&original, &staged).unwrap();
    let transaction = transaction_for_test(
        &store.record_path(&replacement.key),
        &new_staged,
        vec![(&original, &staged)],
    );
    store.write_transaction_journal(&transaction).unwrap();

    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, first.text);
    assert!(original.exists());
    assert!(!staged.exists());
    assert!(!store.transaction_journal_path().exists());
}

#[test]
fn committed_transaction_finishes_deferred_cleanup() {
    let (_dir, store) = test_store();
    let first = checkpoint("transaction-evicted", "old checkpoint");
    let latest = checkpoint("transaction-current", "latest checkpoint");
    store.checkpoint(&first, &HashSet::new()).unwrap();
    store.checkpoint(&latest, &HashSet::new()).unwrap();
    let original = store.record_path(&first.key);
    let staged = store
        .root()
        .join(".markturbo-recovery-stage-0000000000000003");
    let new_staged = store
        .root()
        .join(".markturbo-recovery-new-0000000000000004");
    fs::rename(&original, &staged).unwrap();
    let transaction = transaction_for_test(
        &store.record_path(&latest.key),
        &new_staged,
        vec![(&original, &staged)],
    );
    store.write_transaction_journal(&transaction).unwrap();
    store.write_transaction_commit_marker().unwrap();

    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, latest.text);
    assert!(!staged.exists());
    assert!(!store.transaction_journal_path().exists());
    assert!(!store.transaction_commit_path().exists());
}

#[test]
fn published_transaction_without_commit_marker_finishes_cleanup_after_restart() {
    let (_dir, store) = test_store();
    let first = checkpoint("transaction-inferred-old", "old checkpoint");
    let latest = checkpoint("transaction-inferred-latest", "latest checkpoint");
    store.checkpoint(&first, &HashSet::new()).unwrap();
    store.checkpoint(&latest, &HashSet::new()).unwrap();
    let original = store.record_path(&first.key);
    let staged = store
        .root()
        .join(".markturbo-recovery-stage-0000000000000005");
    let new_staged = store
        .root()
        .join(".markturbo-recovery-new-0000000000000006");
    fs::rename(&original, &staged).unwrap();
    let transaction = transaction_for_test(
        &store.record_path(&latest.key),
        &new_staged,
        vec![(&original, &staged)],
    );
    store.write_transaction_journal(&transaction).unwrap();

    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, latest.text);
    assert!(!staged.exists());
    assert!(!store.transaction_journal_path().exists());
    assert!(!store.transaction_commit_path().exists());
}

#[test]
fn same_key_publish_before_commit_marker_keeps_the_new_checkpoint() {
    let (_dir, store) = test_store();
    let previous = checkpoint("transaction-same-key", "previous checkpoint");
    let latest = checkpoint("transaction-same-key", "latest checkpoint");
    store.checkpoint(&previous, &HashSet::new()).unwrap();
    let original = store.record_path(&previous.key);
    let staged = store
        .root()
        .join(".markturbo-recovery-stage-0000000000000007");
    let new_staged = store
        .root()
        .join(".markturbo-recovery-new-0000000000000008");
    fs::rename(&original, &staged).unwrap();
    write_record_at(&store, &latest, SystemTime::now());
    let transaction = transaction_for_test(&original, &new_staged, vec![(&original, &staged)]);
    store.write_transaction_journal(&transaction).unwrap();

    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, latest.text);
    assert!(!staged.exists());
    assert!(!store.transaction_journal_path().exists());
}

#[test]
fn invalidation_reconciles_a_published_same_key_transaction_before_retiring_it() {
    let (_dir, store) = test_store();
    let previous = checkpoint("transaction-invalidation", "previous checkpoint");
    let latest = checkpoint("transaction-invalidation", "latest checkpoint");
    store.checkpoint(&previous, &HashSet::new()).unwrap();
    let original = store.record_path(&previous.key);
    let staged = store
        .root()
        .join(".markturbo-recovery-stage-0000000000000009");
    let new_staged = store
        .root()
        .join(".markturbo-recovery-new-000000000000000a");
    fs::rename(&original, &staged).unwrap();
    write_record_at(&store, &latest, SystemTime::now());
    let transaction = transaction_for_test(&original, &new_staged, vec![(&original, &staged)]);
    store.write_transaction_journal(&transaction).unwrap();

    assert!(store.invalidate_and_delete(&latest.key).unwrap());
    let root = store.root().to_path_buf();
    drop(store);

    let reopened = RecoveryStore::new_at(root, Arc::new(TestProtector)).unwrap();
    assert!(reopened.recover().unwrap().records.is_empty());
    assert!(!staged.exists());
    assert!(!reopened.transaction_journal_path().exists());
}

#[test]
fn committed_transaction_with_missing_published_record_is_fatal() {
    let (_dir, store) = test_store();
    let previous = checkpoint("transaction-commit-missing", "previous checkpoint");
    let latest = checkpoint("transaction-commit-target", "latest checkpoint");
    store.checkpoint(&previous, &HashSet::new()).unwrap();
    let original = store.record_path(&previous.key);
    let staged = store
        .root()
        .join(".markturbo-recovery-stage-000000000000000b");
    let new_staged = store
        .root()
        .join(".markturbo-recovery-new-000000000000000c");
    fs::rename(&original, &staged).unwrap();
    let transaction = transaction_for_test(
        &store.record_path(&latest.key),
        &new_staged,
        vec![(&original, &staged)],
    );
    store.write_transaction_journal(&transaction).unwrap();
    store.write_transaction_commit_marker().unwrap();

    assert!(matches!(
        store.recover(),
        Err(RecoveryError::Unavailable(
            "recovery transaction state is uncertain"
        ))
    ));
    assert!(!original.exists());
    assert!(staged.exists());
    assert!(store.transaction_journal_path().exists());
    assert!(store.transaction_commit_path().exists());
}

#[test]
fn uncommitted_same_key_replacement_restores_the_previous_checkpoint() {
    let (_dir, store) = test_store();
    let previous = checkpoint("transaction-replace", "previous checkpoint");
    store.checkpoint(&previous, &HashSet::new()).unwrap();
    let original = store.record_path(&previous.key);
    let staged = store
        .root()
        .join(".markturbo-recovery-stage-000000000000000d");
    let new_staged = store
        .root()
        .join(".markturbo-recovery-new-000000000000000e");
    fs::rename(&original, &staged).unwrap();
    let transaction = transaction_for_test(&original, &new_staged, vec![(&original, &staged)]);
    store.write_transaction_journal(&transaction).unwrap();

    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, previous.text);
    assert!(original.exists());
    assert!(!staged.exists());
}
