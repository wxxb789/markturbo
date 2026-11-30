use super::*;

#[cfg(windows)]
#[test]
fn dpapi_ciphertext_does_not_contain_plaintext_and_round_trips() {
    let protector = DpapiProtector;
    let plaintext = b"recovery plaintext \xF0\x9F\x9A\x80";
    let ciphertext = protector.protect(plaintext).unwrap();
    assert!(
        !ciphertext
            .windows(plaintext.len())
            .any(|window| window == plaintext),
        "DPAPI output must not embed the plaintext"
    );
    assert_eq!(protector.unprotect(&ciphertext).unwrap(), plaintext);
}

fn store_round_trip_protector() -> Arc<dyn RecoveryProtector> {
    #[cfg(windows)]
    {
        Arc::new(DpapiProtector)
    }
    #[cfg(not(windows))]
    {
        Arc::new(MemoryProtector)
    }
}

#[test]
fn memory_protector_round_trips_without_exposing_plaintext() {
    let protector = MemoryProtector;
    let plaintext = b"recovery plaintext \xF0\x9F\x9A\x80";
    let ciphertext = protector.protect(plaintext).unwrap();
    assert!(
        !ciphertext
            .windows(plaintext.len())
            .any(|window| window == plaintext),
        "in-memory protection must not embed the plaintext"
    );
    assert_eq!(protector.unprotect(&ciphertext).unwrap(), plaintext);
}

#[test]
fn store_reopens_the_latest_completed_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recovery");
    let store = RecoveryStore::new_at(root.clone(), store_round_trip_protector()).unwrap();
    let first = checkpoint("interrupted", "older\n");
    let latest = checkpoint("interrupted", "latest 中文 \u{1f680}\n");
    store.checkpoint(&first, &HashSet::new()).unwrap();
    store.checkpoint(&latest, &HashSet::new()).unwrap();
    drop(store);

    let reopened = RecoveryStore::new_at(root, store_round_trip_protector()).unwrap();
    let scan = reopened.recover().unwrap();

    assert!(scan.issues.is_empty());
    assert_eq!(scan.records.len(), 1);
    assert_eq!(scan.records[0].record.text, latest.text);
    assert_eq!(scan.records[0].record.metadata, latest.metadata);
}

#[cfg(windows)]
#[test]
#[ignore = "measures a near-capacity DPAPI checkpoint commit against the 8-second budget"]
fn recovery_capacity_batch_commits_within_budget() {
    const ROUNDS: usize = 3;
    const RECORD_COUNT: usize = 50;
    const TEXT_BYTES: usize = 2_500_000;

    let limits = RecoveryLimits::default();
    let initial_text = "a".repeat(TEXT_BYTES);
    let updated_text = "b".repeat(TEXT_BYTES);
    let mut elapsed_rounds = Vec::with_capacity(ROUNDS);

    for round in 0..ROUNDS {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("recovery");
        let store =
            RecoveryStore::open_production_at_for_test(root.clone(), Arc::new(DpapiProtector))
                .unwrap();
        let keys: Vec<_> = (0..RECORD_COUNT)
            .map(|index| RecoveryKey::for_document_id(&format!("capacity-{round}-{index}")))
            .collect();
        let initial: Vec<_> = keys
            .iter()
            .cloned()
            .map(|key| RecoveryCheckpoint {
                key,
                text: initial_text.clone(),
                metadata: metadata(),
                revision: None,
            })
            .collect();
        let initial_tokens: Vec<_> = initial
            .iter()
            .map(|checkpoint| store.current_token(&checkpoint.key))
            .collect();
        let initial_attempts: Vec<_> = initial
            .iter()
            .zip(&initial_tokens)
            .map(|(checkpoint, token)| RecoveryCheckpointAttempt { checkpoint, token })
            .collect();
        let initial_batch = store.checkpoint_batch_if_current(initial_attempts, &HashSet::new());
        assert!(
            initial_batch
                .outcomes
                .iter()
                .all(|outcome| matches!(outcome, CheckpointBatchOutcome::Written)),
            "round {round} failed to prepopulate every recovery record"
        );
        drop(initial);

        let canonical_root = fs::canonicalize(&root).unwrap();
        let record_sizes: Vec<_> = fs::read_dir(&canonical_root)
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter_map(|entry| {
                record_key_from_path(&entry.path()).map(|_| entry.metadata().unwrap().len())
            })
            .collect();
        assert_eq!(record_sizes.len(), limits.max_records);
        assert!(
            record_sizes
                .iter()
                .all(|size| *size <= limits.max_record_bytes),
            "round {round} produced a ciphertext record over the per-record limit"
        );
        let ciphertext_total = record_sizes.iter().sum::<u64>();
        println!("recovery DPAPI capacity ciphertext total: {ciphertext_total}");
        assert!(
            ciphertext_total <= limits.max_total_bytes,
            "round {round} produced ciphertext over the total recovery limit"
        );
        assert!(
            ciphertext_total >= 118 * 1024 * 1024,
            "round {round} did not exercise at least 118 MiB of canonical ciphertext"
        );

        let started = Instant::now();
        let updated: Vec<_> = keys
            .iter()
            .cloned()
            .map(|key| RecoveryCheckpoint {
                key,
                text: updated_text.clone(),
                metadata: metadata(),
                revision: None,
            })
            .collect();
        let updated_tokens: Vec<_> = updated
            .iter()
            .map(|checkpoint| store.current_token(&checkpoint.key))
            .collect();
        let updated_attempts: Vec<_> = updated
            .iter()
            .zip(&updated_tokens)
            .map(|(checkpoint, token)| RecoveryCheckpointAttempt { checkpoint, token })
            .collect();

        let updated_batch = store.checkpoint_batch_if_current(updated_attempts, &HashSet::new());
        let elapsed = started.elapsed();
        assert!(
            updated_batch
                .outcomes
                .iter()
                .all(|outcome| matches!(outcome, CheckpointBatchOutcome::Written)),
            "round {round} did not replace every recovery record"
        );
        println!("recovery DPAPI capacity batch round {round}: {elapsed:?}");
        elapsed_rounds.push(elapsed);
        drop(updated);

        let recovered = store.recover().unwrap();
        assert!(recovered.issues.is_empty());
        assert_eq!(recovered.records.len(), RECORD_COUNT);
        let recovered_by_key: HashMap<_, _> = recovered
            .records
            .into_iter()
            .map(|entry| (entry.record.key, entry.record.text))
            .collect();
        for key in keys {
            assert_eq!(recovered_by_key.get(&key), Some(&updated_text));
        }
        let artifacts: Vec<_> = fs::read_dir(store.root())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(ARTIFACT_PREFIX))
            .collect();
        assert!(
            artifacts.is_empty(),
            "round {round} left recovery transaction artifacts: {artifacts:?}"
        );
    }

    elapsed_rounds.sort_unstable();
    let median = elapsed_rounds[ROUNDS / 2];
    let max = *elapsed_rounds.last().unwrap();
    println!("recovery DPAPI capacity batch median: {median:?}; max: {max:?}");
    assert!(
        max < CHECKPOINT_COMMIT_BUDGET,
        "recovery capacity batches had median {median:?} and max {max:?}, exceeding {CHECKPOINT_COMMIT_BUDGET:?}"
    );
}

#[cfg(not(windows))]
#[test]
fn dpapi_round_trip_is_skipped_off_windows() {
    eprintln!("skipping DPAPI ciphertext test: current-user DPAPI is only available on Windows");
}
