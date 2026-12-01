use super::*;

#[test]
fn revision_answers_round_trip_with_three_states_and_unicode() {
    let (_dir, store) = test_store();
    let checkpoint = revision_checkpoint("revision-round-trip", "source 中文 🚀\n");
    let expected = checkpoint.revision.clone().unwrap();

    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();

    let scan = store.recover().unwrap();
    assert!(scan.issues.is_empty());
    assert_eq!(scan.records.len(), 1);
    let recovered = &scan.records[0].record;
    let revision = recovered
        .revision
        .as_ref()
        .expect("revision answers must survive recovery");
    assert_eq!(revision.binding(), expected.binding());
    assert_eq!(revision.answers(), expected.answers());
    assert_eq!(recovered.text, checkpoint.text);
}

#[test]
fn revision_source_clean_answer_only_recovery_keeps_current_source_text() {
    let (_dir, store) = test_store();
    let current_source = "the reviewed source is still current 中文 🚀\n";
    let mut checkpoint = revision_checkpoint("answer-only-source", current_source);
    checkpoint.revision = checkpoint
        .revision
        .take()
        .map(|revision| revision.with_source_dirty(false));

    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();

    let recovered = &store.recover().unwrap().records[0].record;
    assert_eq!(recovered.text, current_source);
    assert_eq!(
        recovered.revision.as_ref().unwrap().answers(),
        &revision_answers()
    );
    assert!(!recovered.revision.as_ref().unwrap().source_dirty());
}

#[test]
fn revision_debug_and_ciphertext_do_not_expose_answer_text() {
    let dir = tempfile::tempdir().unwrap();
    let store =
        RecoveryStore::new_at(dir.path().join("recovery"), Arc::new(NonLeakingProtector)).unwrap();
    let answer = "保留原意，加入中文说明 🚀";
    let checkpoint = revision_checkpoint("revision-redaction", "source\n");

    let debug = format!("{checkpoint:?}");
    assert!(!debug.contains(answer));
    assert!(!format!("{:?}", checkpoint.revision.as_ref().unwrap()).contains(answer));

    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();
    let ciphertext = fs::read(store.record_path(&checkpoint.key)).unwrap();
    assert!(
        !ciphertext
            .windows(answer.len())
            .any(|window| window == answer.as_bytes())
    );

    let disk = DiskRecord::from_checkpoint(&checkpoint, SystemTime::now()).unwrap();
    let disk_debug = format!("{disk:?}");
    assert!(!disk_debug.contains(answer));
}

#[test]
fn agent_skill_revision_binding_preserves_the_full_package_digest() {
    // The Review layer computes this digest from the complete normalized
    // Agent Skill package framing, including supporting files. Recovery
    // must carry that opaque binding unchanged rather than narrowing it to
    // the active SKILL.md entrypoint.
    let mut hasher = Sha256::new();
    hasher.update(b"SKILL.md\0entry\0supporting/rules.md\0rules\0");
    let mut package_digest = [0_u8; 32];
    package_digest.copy_from_slice(&hasher.finalize());
    let binding = RevisionRequestBinding::new(package_digest, 19, 23, [9; 32], [8; 32], [7; 32]);
    let answers = revision_answers();
    let checkpoint = RecoveryCheckpoint {
        key: RecoveryKey::for_document_id("agent-skill-package-binding"),
        text: "entry\n".to_owned(),
        metadata: metadata(),
        revision: Some(RevisionRecovery::new(binding, answers)),
    };
    let (_dir, store) = test_store();

    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();

    let recovered = &store.recover().unwrap().records[0].record;
    assert_eq!(
        recovered
            .revision
            .as_ref()
            .unwrap()
            .binding()
            .source_sha256(),
        &package_digest
    );
}

#[test]
fn malformed_revision_answer_shape_is_skipped_without_exposing_answer_text() {
    let (_dir, store) = test_store();
    let checkpoint = revision_checkpoint("malformed-revision-answer", "source\n");
    let answer = "secret answer that must not enter diagnostics";
    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();
    rewrite_record_json(&store, &checkpoint.key, |value| {
        value["revision"]["answers"][0]["answer"] = serde_json::json!(answer);
    });

    let scan = store.recover().unwrap();
    assert!(scan.records.is_empty());
    let debug = format!("{scan:?}");
    assert!(!debug.contains(answer));
    assert!(scan.issues.iter().any(
        |issue| matches!(issue, RecoveryIssue::Malformed { path } if path == &store.record_path(&checkpoint.key))
    ));
}

#[test]
fn revision_decode_errors_do_not_echo_answer_text() {
    let answer = "answer text must remain private";
    let error = DiskRevisionAnswer {
        state: DiskRevisionAnswerState::Unanswered,
        answer: Some(answer.to_owned()),
    }
    .into_answer()
    .unwrap_err();

    assert!(!error.to_string().contains(answer));
    assert!(!format!("{error:?}").contains(answer));
}

#[test]
fn revision_checkpoint_uses_v2_record_with_a_revision_envelope() {
    let (_dir, store) = test_store();
    let checkpoint = revision_checkpoint("revision-record-v2", "source\n");
    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();

    let ciphertext = fs::read(store.record_path(&checkpoint.key)).unwrap();
    let plaintext = store.protector.unprotect(&ciphertext).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&plaintext).unwrap();
    assert_eq!(
        value.get("version").and_then(serde_json::Value::as_u64),
        Some(2)
    );
    assert!(value.get("revision").is_some());
}

#[test]
fn v1_record_without_revision_remains_compatible() {
    let (_dir, store) = test_store();
    let checkpoint = checkpoint("revision-v1-compatibility", "legacy source\n");
    write_record_at(&store, &checkpoint, SystemTime::now());

    let scan = store.recover().unwrap();
    assert!(scan.issues.is_empty());
    assert_eq!(scan.records.len(), 1);
    assert_eq!(scan.records[0].record.text, checkpoint.text);
    assert!(scan.records[0].record.revision.is_none());
}

#[test]
fn unknown_record_version_fails_closed_without_recovery() {
    let (_dir, store) = test_store();
    let checkpoint = checkpoint("unknown-record-version", "source\n");
    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();
    rewrite_record_json(&store, &checkpoint.key, |value| {
        value["version"] = serde_json::json!(251);
    });

    let scan = store.recover().unwrap();
    assert!(scan.records.is_empty());
    assert!(scan.issues.iter().any(
        |issue| matches!(issue, RecoveryIssue::Malformed { path } if path == &store.record_path(&checkpoint.key))
    ));
}

#[test]
fn unknown_revision_envelope_version_fails_closed_without_recovery() {
    let (_dir, store) = test_store();
    let checkpoint = revision_checkpoint("unknown-revision-envelope", "source\n");
    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();
    rewrite_record_json(&store, &checkpoint.key, |value| {
        value["revision"]["version"] = serde_json::json!(251);
    });

    let scan = store.recover().unwrap();
    assert!(scan.records.is_empty());
    assert!(scan.issues.iter().any(
        |issue| matches!(issue, RecoveryIssue::Malformed { path } if path == &store.record_path(&checkpoint.key))
    ));
}

#[test]
fn v2_record_without_a_revision_envelope_fails_closed() {
    let (_dir, store) = test_store();
    let checkpoint = checkpoint("missing-revision-envelope", "source\n");
    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();
    rewrite_record_json(&store, &checkpoint.key, |value| {
        value["version"] = serde_json::json!(RECORD_VERSION_WITH_REVISION);
    });

    let scan = store.recover().unwrap();
    assert!(scan.records.is_empty());
    assert!(scan.issues.iter().any(
        |issue| matches!(issue, RecoveryIssue::Malformed { path } if path == &store.record_path(&checkpoint.key))
    ));
}

#[test]
fn revision_envelope_unknown_fields_fail_closed() {
    let (_dir, store) = test_store();
    let checkpoint = revision_checkpoint("unknown-revision-field", "source\n");
    store.checkpoint(&checkpoint, &HashSet::new()).unwrap();
    rewrite_record_json(&store, &checkpoint.key, |value| {
        value["revision"]["unknown"] = serde_json::json!(true);
    });

    let scan = store.recover().unwrap();
    assert!(scan.records.is_empty());
    assert!(scan.issues.iter().any(
        |issue| matches!(issue, RecoveryIssue::Malformed { path } if path == &store.record_path(&checkpoint.key))
    ));
}

#[test]
fn recovery_metadata_unknown_fields_fail_closed_for_v1_and_v2_records() {
    for (name, checkpoint) in [
        (
            "unknown-metadata-v1",
            checkpoint("unknown-metadata-v1", "source\n"),
        ),
        (
            "unknown-metadata-v2",
            revision_checkpoint("unknown-metadata-v2", "source\n"),
        ),
    ] {
        let (_dir, store) = test_store();
        store.checkpoint(&checkpoint, &HashSet::new()).unwrap();
        rewrite_record_json(&store, &checkpoint.key, |value| {
            value["metadata"]["unknown"] = serde_json::json!(true);
        });

        let scan = store.recover().unwrap();
        assert!(scan.records.is_empty(), "{name} must not be recovered");
        assert!(scan.issues.iter().any(
            |issue| matches!(issue, RecoveryIssue::Malformed { path } if path == &store.record_path(&checkpoint.key))
        ));
    }
}

#[test]
fn source_only_replacement_clears_revision_atomically_and_failed_write_keeps_answers() {
    let (_dir, store) = test_store();
    let previous = revision_checkpoint("revision-source-replacement", "old source\n");
    store.checkpoint(&previous, &HashSet::new()).unwrap();

    let replacement = checkpoint("revision-source-replacement", "new source\n");
    store.fail_next_persist_for_test();
    assert!(matches!(
        store.checkpoint(&replacement, &HashSet::new()),
        Err(RecoveryError::Io(_))
    ));
    let after_failure = &store.recover().unwrap().records[0].record;
    assert_eq!(after_failure.text, previous.text);
    assert_eq!(
        after_failure.revision.as_ref().unwrap().answers(),
        &revision_answers()
    );

    store.checkpoint(&replacement, &HashSet::new()).unwrap();
    let after_replace = &store.recover().unwrap().records[0].record;
    assert_eq!(after_replace.text, replacement.text);
    assert!(after_replace.revision.is_none());
}

#[test]
fn retired_revision_does_not_resurrect_after_reopen_or_replacement() {
    let (_dir, store) = test_store();
    let previous = revision_checkpoint("revision-retirement", "retired source\n");
    store.checkpoint(&previous, &HashSet::new()).unwrap();
    let ticket = store.begin_retirement(&previous.key).unwrap();
    let root = store.root().to_path_buf();
    drop(ticket);
    drop(store);

    let reopened = RecoveryStore::new_at(root, Arc::new(TestProtector)).unwrap();
    assert!(reopened.recover().unwrap().records.is_empty());

    let replacement = checkpoint("revision-retirement", "replacement source\n");
    let token = reopened.current_token(&replacement.key);
    assert!(matches!(
        reopened
            .checkpoint_if_current(&replacement, &HashSet::new(), token)
            .unwrap(),
        CheckpointOutcome::Written(_)
    ));
    let records = reopened.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.text, replacement.text);
    assert!(records[0].record.revision.is_none());
}

#[test]
fn invalid_empty_or_oversized_revision_answers_are_rejected() {
    assert!(matches!(
        RevisionAnswers::new(vec![RevisionAnswer::answered(" \t\n")]),
        Err(RevisionAnswerError::EmptyAnswer)
    ));
    assert!(matches!(
        RevisionAnswers::new(vec![RevisionAnswer::answered(
            "x".repeat(REVISION_MAX_ANSWER_BYTES + 1)
        )]),
        Err(RevisionAnswerError::AnswerTooLarge)
    ));
}

#[test]
fn invalid_revision_answer_drafts_remain_recoverable_but_not_sendable() {
    for (index, answer) in [
        RevisionAnswer::answered(" \t\n"),
        RevisionAnswer::answered("x".repeat(REVISION_MAX_ANSWER_BYTES + 1)),
    ]
    .into_iter()
    .enumerate()
    {
        let (_dir, store) = test_store();
        let answers = RevisionAnswers::for_recovery(vec![answer.clone()]).unwrap();
        let key_id = format!("revision-draft-{index}");
        let checkpoint = RecoveryCheckpoint {
            key: RecoveryKey::for_document_id(&key_id),
            text: "source\n".to_owned(),
            metadata: metadata(),
            revision: Some(RevisionRecovery::new(revision_binding(), answers)),
        };

        store.checkpoint(&checkpoint, &HashSet::new()).unwrap();

        let recovered = store.recover().unwrap().records.remove(0);
        assert_eq!(
            recovered.record.revision.unwrap().answers().as_slice(),
            std::slice::from_ref(&answer)
        );
        assert!(RevisionAnswers::new(vec![answer]).is_err());
    }
}

#[test]
fn revision_record_still_obeys_existing_record_size_limit() {
    let limits = RecoveryLimits {
        max_records: 50,
        max_record_bytes: 1_024,
        max_total_bytes: 1_000_000,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    };
    let (_dir, store) = test_store_with_limits(limits);
    let answers = RevisionAnswers::new(vec![RevisionAnswer::answered("x".repeat(1_200))]).unwrap();
    let checkpoint = RecoveryCheckpoint {
        key: RecoveryKey::for_document_id("revision-record-size"),
        text: "source\n".to_owned(),
        metadata: metadata(),
        revision: Some(RevisionRecovery::new(revision_binding(), answers)),
    };

    assert!(matches!(
        store.checkpoint(&checkpoint, &HashSet::new()),
        Err(RecoveryError::OversizedCheckpoint { .. })
    ));
    assert!(store.recover().unwrap().records.is_empty());
}

#[test]
fn revision_records_keep_existing_retention_eviction_behavior() {
    let limits = RecoveryLimits {
        max_records: 1,
        max_record_bytes: 32 * 1024,
        max_total_bytes: 64 * 1024,
        max_age: Duration::from_secs(7 * 24 * 60 * 60),
    };
    let (_dir, store) = test_store_with_limits(limits);
    let first = revision_checkpoint("revision-retention-first", "first\n");
    let second = checkpoint("revision-retention-second", "second\n");
    store.checkpoint(&first, &HashSet::new()).unwrap();
    store.checkpoint(&second, &HashSet::new()).unwrap();

    let records = store.recover().unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record.key, second.key);
    assert!(records[0].record.revision.is_none());
}
