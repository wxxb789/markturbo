use super::*;
use crate::settings::SettingsData;
use crate::test_support::credentials::FakeCredentialStore;

fn openai_chat_target() -> String {
    crate::model::EndpointIdentity::parse(crate::model::Provider::OpenAiChat, None)
        .unwrap()
        .credential_target()
        .as_str()
        .to_owned()
}

#[test]
fn session_then_persistent_then_authorized_environment_define_precedence() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store.clone());
    let target = "markturbo:model:test";

    assert!(
        vault
            .resolve(target, Some("environment".into()), false)
            .unwrap()
            .is_none(),
        "an unauthorized custom endpoint must not receive the ambient key"
    );
    assert_eq!(
        vault
            .resolve(target, Some("environment".into()), true)
            .unwrap()
            .unwrap()
            .source(),
        CredentialSource::Environment
    );

    vault
        .replace_persistent(target, "persistent".into())
        .unwrap();
    assert_eq!(
        vault
            .resolve(target, Some("environment".into()), true)
            .unwrap()
            .unwrap()
            .source(),
        CredentialSource::Persistent
    );

    vault.replace_session(target, "session".into()).unwrap();
    let resolved = vault
        .resolve(target, Some("environment".into()), true)
        .unwrap()
        .unwrap();
    assert_eq!(resolved.source(), CredentialSource::Session);
    assert_eq!(resolved.secret(), "session");
}

#[test]
fn delete_resolved_removes_exactly_the_captured_credential() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store);
    let target = "markturbo:model:captured";
    let resolved = |vault: &CredentialVault| {
        vault
            .resolve(target, None, false)
            .unwrap()
            .expect("a credential is stored")
    };

    vault.replace_persistent(target, "first".into()).unwrap();
    let captured = resolved(&vault);
    vault.replace_persistent(target, "second".into()).unwrap();
    vault.delete_resolved(target, &captured).unwrap();
    assert_eq!(resolved(&vault).secret(), "second");

    let captured = resolved(&vault);
    vault.delete_resolved(target, &captured).unwrap();
    assert!(
        vault.resolve(target, None, false).unwrap().is_none(),
        "the captured credential was not removed"
    );

    vault
        .replace_persistent(target, "persistent".into())
        .unwrap();
    vault.replace_session(target, "session".into()).unwrap();
    let captured = resolved(&vault);
    assert_eq!(captured.source(), CredentialSource::Session);
    vault.replace_session(target, "replacement".into()).unwrap();
    vault.delete_resolved(target, &captured).unwrap();
    assert_eq!(resolved(&vault).secret(), "replacement");

    vault.replace_session(target, "session".into()).unwrap();
    let captured = resolved(&vault);
    vault.delete_resolved(target, &captured).unwrap();
    assert_eq!(resolved(&vault).source(), CredentialSource::Persistent);
    assert_eq!(resolved(&vault).secret(), "persistent");
}

#[test]
fn delete_resolved_keeps_a_rewritten_identical_credential() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store);
    let target = "markturbo:model:rewritten";
    let resolved = |vault: &CredentialVault| {
        vault
            .resolve(target, None, false)
            .unwrap()
            .expect("a credential is stored")
    };

    vault.replace_persistent(target, "captured".into()).unwrap();
    let captured = resolved(&vault);
    vault.replace_persistent(target, "other".into()).unwrap();
    vault.replace_persistent(target, "captured".into()).unwrap();
    vault.delete_resolved(target, &captured).unwrap();
    assert_eq!(resolved(&vault).secret(), "captured");

    vault.replace_session(target, "session".into()).unwrap();
    let captured = resolved(&vault);
    vault.replace_session(target, "session".into()).unwrap();
    vault.delete_resolved(target, &captured).unwrap();
    assert_eq!(resolved(&vault).secret(), "session");
}

#[test]
fn environment_and_session_credentials_never_write_the_secure_store_implicitly() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store.clone());
    let target = "markturbo:model:nonpersistent";

    let environment = vault
        .resolve(target, Some("environment-only".into()), true)
        .unwrap()
        .unwrap();
    assert_eq!(environment.source(), CredentialSource::Environment);
    vault
        .replace_session(target, "session-only".into())
        .unwrap();

    assert!(store.is_empty());
}

#[test]
fn an_authorized_environment_key_remains_a_secure_store_failure_fallback() {
    let store = Arc::new(FakeCredentialStore::default());
    store.set_fail_read(true);
    let vault = CredentialVault::with_store(store);

    let resolved = vault
        .resolve("target", Some("environment-fallback".into()), true)
        .unwrap()
        .unwrap();
    assert_eq!(resolved.source(), CredentialSource::Environment);
    assert_eq!(resolved.secret(), "environment-fallback");
    assert!(
        vault
            .resolve("target", Some("blocked".into()), false)
            .is_err(),
        "a secure-store failure must not silently authorize an ambient key"
    );
}

#[test]
fn persistent_success_requires_a_verified_read_back() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store.clone());

    store.corrupt_read("target");
    let error = vault
        .replace_persistent("target", "sentinel-secret".into())
        .unwrap_err();
    assert_eq!(error.kind(), CredentialErrorKind::Verify);
    assert!(!error.to_string().contains("sentinel-secret"));
    store.clear_corrupt_read();
    assert!(vault.resolve("target", None, false).unwrap().is_none());
}

#[test]
fn failed_compensation_quarantines_an_unverified_value_across_restart() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store.clone());

    store.corrupt_read("target");
    store.set_fail_delete(true);
    let error = vault
        .replace_persistent("target", "unverified-secret".into())
        .unwrap_err();
    assert_eq!(error.kind(), CredentialErrorKind::Verify);

    store.clear_corrupt_read();
    drop(vault);
    let restarted = CredentialVault::with_store(store.clone());
    let error = restarted.resolve("target", None, false).unwrap_err();
    assert_eq!(error.kind(), CredentialErrorKind::Verify);
    assert_eq!(
        restarted
            .resolve("target", Some("environment-fallback".into()), true)
            .unwrap()
            .unwrap()
            .source(),
        CredentialSource::Environment
    );
    assert_eq!(
        restarted.has_persistent("target").unwrap_err().kind(),
        CredentialErrorKind::Verify
    );

    store.set_fail_delete(false);
    restarted.delete("target").unwrap();
    assert!(restarted.resolve("target", None, false).unwrap().is_none());
}

#[test]
fn replacing_a_quarantined_target_never_clears_its_existing_marker_early() {
    let store = Arc::new(FakeCredentialStore::default());
    let target = "target";
    let marker_target = CredentialVault::pending_target(target);
    {
        store.insert(target, "old-unverified-secret");
        store.insert(marker_target.clone(), "pending credential write");
    }
    store.corrupt_read(marker_target);
    let vault = CredentialVault::with_store(store.clone());

    vault
        .replace_persistent(target, "verified-replacement".into())
        .unwrap();

    store.clear_corrupt_read();
    let resolved = vault.resolve(target, None, false).unwrap().unwrap();
    assert_eq!(resolved.secret(), "verified-replacement");
}

#[test]
fn failed_write_to_a_quarantined_target_preserves_the_target_and_marker() {
    let store = Arc::new(FakeCredentialStore::default());
    let target = "target";
    let marker_target = CredentialVault::pending_target(target);
    {
        store.insert(target, "existing-secret");
        store.insert(marker_target.clone(), "pending credential write");
    }
    store.set_fail_write(true);
    let vault = CredentialVault::with_store(store.clone());

    let error = vault
        .replace_persistent(target, "replacement-secret".into())
        .unwrap_err();

    assert_eq!(error.kind(), CredentialErrorKind::Write);
    assert_eq!(store.stored(target).as_deref(), Some("existing-secret"));
    assert!(store.stored(&marker_target).is_some());
    store.set_fail_write(false);
    drop(vault);
    let restarted = CredentialVault::with_store(store);
    assert_eq!(
        restarted.resolve(target, None, false).unwrap_err().kind(),
        CredentialErrorKind::Verify
    );
    assert_eq!(
        restarted.has_persistent(target).unwrap_err().kind(),
        CredentialErrorKind::Verify
    );
}

#[test]
fn failed_verification_of_a_quarantined_target_preserves_the_quarantine() {
    let store = Arc::new(FakeCredentialStore::default());
    let target = "target";
    let marker_target = CredentialVault::pending_target(target);
    {
        store.insert(target, "existing-secret");
        store.insert(marker_target.clone(), "pending credential write");
    }
    store.corrupt_read(target);
    let vault = CredentialVault::with_store(store.clone());

    let error = vault
        .replace_persistent(target, "replacement-secret".into())
        .unwrap_err();

    assert_eq!(error.kind(), CredentialErrorKind::Verify);
    assert_eq!(store.stored(target).as_deref(), Some("replacement-secret"));
    assert!(store.stored(&marker_target).is_some());
    store.clear_corrupt_read();
    drop(vault);
    let restarted = CredentialVault::with_store(store);
    assert_eq!(
        restarted.resolve(target, None, false).unwrap_err().kind(),
        CredentialErrorKind::Verify
    );
    assert_eq!(
        restarted.has_persistent(target).unwrap_err().kind(),
        CredentialErrorKind::Verify
    );
}

#[test]
fn a_pending_marker_double_check_blocks_a_cross_process_write_race() {
    let store = Arc::new(FakeCredentialStore::default());
    let target = "target";
    store.publish_pending_on_read(target, CredentialVault::pending_target(target));
    let vault = CredentialVault::with_store(store);

    let error = vault.resolve(target, None, false).unwrap_err();

    assert_eq!(error.kind(), CredentialErrorKind::Verify);
}

#[test]
fn a_failed_secure_write_never_reports_success_or_the_secret() {
    let store = Arc::new(FakeCredentialStore::default());
    store.set_fail_write(true);
    let vault = CredentialVault::with_store(store);

    let error = vault
        .replace_persistent("target", "write-failure-secret".into())
        .unwrap_err();
    assert_eq!(error.kind(), CredentialErrorKind::Write);
    assert!(!format!("{error:?} {error}").contains("write-failure-secret"));
}

#[test]
fn deleting_one_identity_leaves_every_other_identity_untouched() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store);
    vault.replace_persistent("first", "one".into()).unwrap();
    vault.replace_persistent("second", "two".into()).unwrap();
    vault
        .replace_session("first", "session-one".into())
        .unwrap();

    vault.delete("first").unwrap();

    assert!(vault.resolve("first", None, false).unwrap().is_none());
    assert_eq!(
        vault
            .resolve("second", None, false)
            .unwrap()
            .unwrap()
            .secret(),
        "two"
    );
}

#[test]
fn failed_persistent_delete_preserves_the_session_override() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store.clone());
    vault
        .replace_persistent("target", "persistent".into())
        .unwrap();
    vault.replace_session("target", "session".into()).unwrap();
    store.set_fail_delete(true);

    let error = vault.delete("target").unwrap_err();

    assert_eq!(error.kind(), CredentialErrorKind::Delete);
    let resolved = vault.resolve("target", None, false).unwrap().unwrap();
    assert_eq!(resolved.source(), CredentialSource::Session);
    assert_eq!(resolved.secret(), "session");
}

#[test]
fn replacing_one_identity_leaves_every_other_identity_untouched() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store);
    vault.replace_persistent("first", "old".into()).unwrap();
    vault.replace_persistent("second", "two".into()).unwrap();

    vault.replace_persistent("first", "new".into()).unwrap();

    assert_eq!(
        vault
            .resolve("first", None, false)
            .unwrap()
            .unwrap()
            .secret(),
        "new"
    );
    assert_eq!(
        vault
            .resolve("second", None, false)
            .unwrap()
            .unwrap()
            .secret(),
        "two"
    );
}

#[test]
fn debug_output_never_contains_secret_bytes() {
    let secret = Secret::new("debug-secret-sentinel").unwrap();
    let resolved = ResolvedCredential {
        secret,
        source: CredentialSource::Session,
        identity: None,
    };

    let debug = format!("{resolved:?}");
    assert!(!debug.contains("debug-secret-sentinel"));
    assert!(debug.contains("<redacted>"));
}

#[test]
fn legacy_migration_clears_plaintext_only_after_verified_secure_write() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(
        &path,
        "model-provider = \"openai-chat\"\ntranslate-api-key = \"legacy-migration-sentinel\"\n",
    )
    .unwrap();
    let settings = SettingsData::load_from(&path);
    let target = openai_chat_target();

    assert_eq!(
        secure_legacy_credential(&settings, &vault, &target).unwrap(),
        LegacyCredentialMigration::Migrated
    );
    let settings = remove_migrated_legacy_credential(&settings, &target, &path).unwrap();
    assert!(settings.legacy_model_api_key().is_none());
    let persisted = std::fs::read_to_string(path).unwrap();
    assert!(!persisted.contains("legacy-migration-sentinel"));
    assert_eq!(
        vault
            .resolve(&target, None, false)
            .unwrap()
            .unwrap()
            .secret(),
        "legacy-migration-sentinel"
    );
}

#[test]
fn goal_05a_credential_lifecycle_failed_migration_preserves_the_only_plaintext_copy() {
    let store = Arc::new(FakeCredentialStore::default());
    store.set_fail_write(true);
    let vault = CredentialVault::with_store(store);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(
        &path,
        "model-provider = \"openai-chat\"\ntranslate-api-key = \"failed-migration-sentinel\"\n",
    )
    .unwrap();
    let settings = SettingsData::load_from(&path);
    let target = openai_chat_target();

    let error = secure_legacy_credential(&settings, &vault, &target)
        .expect_err("the fake secure write fails");
    assert!(matches!(
        error,
        LegacyCredentialMigrationError::SecureStore(_)
    ));
    assert_eq!(
        settings.legacy_model_api_key(),
        Some("failed-migration-sentinel")
    );
    assert!(
        std::fs::read_to_string(path)
            .unwrap()
            .contains("failed-migration-sentinel")
    );
    assert!(!error.to_string().contains("failed-migration-sentinel"));
}

#[test]
fn legacy_migration_preserves_settings_changed_before_finalization() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(
        &path,
        "model-provider = \"openai-chat\"\ntranslate-api-key = \"migration-race-sentinel\"\ntheme = \"dark\"\n",
    )
    .unwrap();
    let original = SettingsData::load_from(&path);
    let target = openai_chat_target();

    assert_eq!(
        secure_legacy_credential(&original, &vault, &target).unwrap(),
        LegacyCredentialMigration::Migrated
    );
    let mut latest = original.clone();
    latest.theme = crate::settings::ThemePreference::Light;
    latest.watch_auto_reload = true;
    latest.try_save_general_to(&path).unwrap();
    let finalized = remove_migrated_legacy_credential(&original, &target, &path).unwrap();
    assert_eq!(finalized.theme, crate::settings::ThemePreference::Light);
    assert!(finalized.watch_auto_reload);
    assert!(finalized.legacy_model_api_key().is_none());

    let persisted = SettingsData::load_from(&path);
    assert_eq!(persisted.theme, crate::settings::ThemePreference::Light);
    assert!(persisted.watch_auto_reload);
    assert!(persisted.legacy_model_api_key().is_none());
}

#[test]
fn migration_does_not_delete_a_newer_unsecured_legacy_key() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(
        &path,
        "model-provider = \"openai-chat\"\ntranslate-api-key = \"older-synthetic-key\"\n",
    )
    .unwrap();
    let original = SettingsData::load_from(&path);
    let endpoint =
        crate::model::EndpointIdentity::parse(crate::model::Provider::OpenAiChat, None).unwrap();
    let credential_target = endpoint.credential_target();
    let target = credential_target.as_str();
    assert_eq!(
        secure_legacy_credential(&original, &vault, target).unwrap(),
        LegacyCredentialMigration::Migrated
    );

    std::fs::write(
        &path,
        "model-provider = \"openai-chat\"\ntranslate-api-key = \"newer-synthetic-key\"\ntheme = \"dark\"\n",
    )
    .unwrap();
    let error = remove_migrated_legacy_credential(&original, target, &path)
        .expect_err("newer plaintext must remain until it is secured");
    let latest = SettingsData::load_from(&path);
    assert_eq!(latest.legacy_model_api_key(), Some("newer-synthetic-key"));
    assert_eq!(latest.theme, crate::settings::ThemePreference::Dark);
    assert_eq!(
        vault
            .resolve(target, None, false)
            .unwrap()
            .unwrap()
            .secret(),
        "older-synthetic-key"
    );
    for secret in ["older-synthetic-key", "newer-synthetic-key"] {
        assert!(!error.to_string().contains(secret));
        assert!(!format!("{error:?}").contains(secret));
    }

    assert_eq!(
        secure_legacy_credential(&latest, &vault, target).unwrap(),
        LegacyCredentialMigration::Migrated
    );
    let finalized = remove_migrated_legacy_credential(&latest, target, &path).unwrap();
    assert!(finalized.legacy_model_api_key().is_none());
    assert!(
        SettingsData::load_from(&path)
            .legacy_model_api_key()
            .is_none()
    );
    assert_eq!(
        vault
            .resolve(target, None, false)
            .unwrap()
            .unwrap()
            .secret(),
        "newer-synthetic-key"
    );
}

#[test]
fn migration_refuses_to_clear_when_only_the_endpoint_changed() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(
        &path,
        "model-provider = \"openai-chat\"\ntranslate-api-key = \"endpoint-race-sentinel\"\n",
    )
    .unwrap();
    let verified = SettingsData::load_from(&path);
    let target = openai_chat_target();

    assert_eq!(
        secure_legacy_credential(&verified, &vault, &target).unwrap(),
        LegacyCredentialMigration::Migrated
    );

    std::fs::write(
        &path,
        "model-provider = \"openai-chat\"\nmodel-base-url = \"https://proxy.example/v1/\"\ntranslate-api-key = \"endpoint-race-sentinel\"\ntheme = \"dark\"\n",
    )
    .unwrap();
    let error = remove_migrated_legacy_credential(&verified, &target, &path)
        .expect_err("a credential verified for the old endpoint cannot clear this key");

    assert!(matches!(
        error,
        LegacyCredentialMigrationError::SettingsConflict
    ));
    assert!(!error.to_string().contains("endpoint-race-sentinel"));
    assert!(!format!("{error:?}").contains("endpoint-race-sentinel"));
    let latest = SettingsData::load_from(&path);
    assert_eq!(
        latest.legacy_model_api_key(),
        Some("endpoint-race-sentinel")
    );
    assert_eq!(latest.theme, crate::settings::ThemePreference::Dark);
    assert_eq!(
        vault
            .resolve(&target, None, false)
            .unwrap()
            .unwrap()
            .secret(),
        "endpoint-race-sentinel"
    );
}

#[test]
fn stale_process_cannot_restore_a_migrated_plaintext_credential() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(
        &path,
        "model-provider = \"openai-chat\"\ntranslate-api-key = \"stale-process-sentinel\"\ntheme = \"light\"\n",
    )
    .unwrap();
    let migrating = SettingsData::load_from(&path);
    let mut stale = SettingsData::load_from(&path);
    let target = openai_chat_target();

    assert_eq!(
        secure_legacy_credential(&migrating, &vault, &target).unwrap(),
        LegacyCredentialMigration::Migrated
    );
    remove_migrated_legacy_credential(&migrating, &target, &path).unwrap();

    stale.theme = crate::settings::ThemePreference::Dark;
    stale.try_save_general_to(&path).unwrap();

    let persisted = std::fs::read_to_string(&path).unwrap();
    assert!(!persisted.contains("stale-process-sentinel"));
    let persisted = SettingsData::load_from(&path);
    assert_eq!(persisted.theme, crate::settings::ThemePreference::Dark);
    assert!(persisted.legacy_model_api_key().is_none());
}

#[test]
fn resolved_credentials_never_enter_the_settings_file() {
    const PERSISTENT: &str = "persistent-settings-sentinel";
    const SESSION: &str = "session-settings-sentinel";
    const ENVIRONMENT: &str = "environment-settings-sentinel";

    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store);
    let target = "markturbo:model:settings-privacy";
    vault.replace_persistent(target, PERSISTENT.into()).unwrap();
    assert_eq!(
        vault
            .resolve(target, None, false)
            .unwrap()
            .unwrap()
            .secret(),
        PERSISTENT
    );
    vault.replace_session(target, SESSION.into()).unwrap();
    assert_eq!(
        vault
            .resolve(target, Some(ENVIRONMENT.into()), true)
            .unwrap()
            .unwrap()
            .secret(),
        SESSION
    );
    let environment_target = "markturbo:model:environment-settings-privacy";
    assert_eq!(
        vault
            .resolve(environment_target, Some(ENVIRONMENT.into()), true)
            .unwrap()
            .unwrap()
            .secret(),
        ENVIRONMENT
    );

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let mut settings = SettingsData::default();
    settings.model_provider = "openai-chat".into();
    settings.model_name = "model-settings-privacy".into();
    settings.model_base_url = "https://gateway.example/v1/".into();
    settings.model_environment_key_identity = environment_target.into();
    settings.save_to(&path);
    let persisted = std::fs::read_to_string(path).unwrap();
    for sentinel in [PERSISTENT, SESSION, ENVIRONMENT] {
        assert!(!persisted.contains(sentinel));
    }
}

#[cfg(target_os = "windows")]
#[test]
fn credential_blob_validation_rejects_empty_or_null_storage() {
    assert_eq!(
        platform::secret_from_credential_blob(std::ptr::null(), 0)
            .unwrap_err()
            .kind(),
        CredentialErrorKind::Empty
    );
    assert_eq!(
        platform::secret_from_credential_blob(std::ptr::null(), 1)
            .unwrap_err()
            .kind(),
        CredentialErrorKind::Read
    );
    let bytes = b"synthetic-blob";
    assert_eq!(
        platform::secret_from_credential_blob(bytes.as_ptr(), bytes.len())
            .unwrap()
            .expose(),
        "synthetic-blob"
    );
}

#[cfg(target_os = "windows")]
#[test]
#[ignore = "Goal 05A Windows Credential Manager acceptance; run explicitly"]
fn goal_05a_credential_lifecycle_global_lock_fails_closed_when_busy() {
    let first = crate::process_lock::credential_operation().unwrap();
    let (result_sender, result_receiver) = std::sync::mpsc::sync_channel(0);
    let contender = std::thread::spawn(move || {
        result_sender
            .send(crate::process_lock::credential_operation().map(drop))
            .unwrap();
    });

    let error = result_receiver
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap()
        .unwrap_err();
    assert_eq!(error, crate::process_lock::LockError::Busy);
    contender.join().unwrap();

    drop(first);
    drop(crate::process_lock::credential_operation().unwrap());
}

#[cfg(target_os = "windows")]
#[test]
fn a_held_credential_lock_reports_unavailable_to_callers() {
    let store = Arc::new(FakeCredentialStore::default());
    let vault = CredentialVault::with_store(store);
    assert!(vault.uses_isolated_test_lock());
    let scope = Arc::as_ptr(&vault.secure) as *const () as usize;
    let held = crate::process_lock::credential_operation_for_test(scope).unwrap();

    let contender = vault.clone();
    let error = std::thread::spawn(move || {
        contender
            .replace_persistent("markturbo:model:lock-visibility", "synthetic".into())
            .expect_err("the held lock refuses the write")
    })
    .join()
    .unwrap();

    drop(held);
    assert_eq!(error.kind(), CredentialErrorKind::Unavailable);
}

fn windows_credential_round_trip_enabled(required: bool, disposable: bool, hosted: bool) -> bool {
    let enabled = disposable && hosted;
    assert!(
        !required || enabled,
        "Required Windows Credential Manager round-trip needs MT_DISPOSABLE_CRED_ENV=1 and RUNNER_ENVIRONMENT=github-hosted"
    );
    enabled
}

#[test]
fn windows_credential_round_trip_requires_both_isolation_markers() {
    assert!(windows_credential_round_trip_enabled(true, true, true));
    assert!(windows_credential_round_trip_enabled(false, true, true));
    for (disposable, hosted) in [(false, true), (true, false), (false, false)] {
        assert!(!windows_credential_round_trip_enabled(
            false, disposable, hosted
        ));
        assert!(
            std::panic::catch_unwind(|| {
                windows_credential_round_trip_enabled(true, disposable, hosted)
            })
            .is_err()
        );
    }
}

#[cfg(target_os = "windows")]
#[test]
#[ignore = "Requires the disposable GitHub-hosted Windows credential test step"]
fn goal_05a_credential_lifecycle_windows_round_trip() {
    // The two environment markers prevent accidental local writes; setting both locally is a deliberate opt-in.
    if !windows_credential_round_trip_enabled(
        std::env::var("MT_REQUIRE_CRED_ROUNDTRIP").as_deref() == Ok("1"),
        std::env::var("MT_DISPOSABLE_CRED_ENV").as_deref() == Ok("1"),
        std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted"),
    ) {
        eprintln!("Skipping Windows Credential Manager round-trip outside its disposable CI step");
        return;
    }

    let host = format!(
        "acceptance-{}-{}.invalid",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let upper = crate::model::EndpointIdentity::parse(
        crate::model::Provider::OpenAiChat,
        Some(&format!("https://{host}/Case/")),
    )
    .unwrap()
    .credential_target()
    .to_string();
    let lower = crate::model::EndpointIdentity::parse(
        crate::model::Provider::OpenAiChat,
        Some(&format!("https://{host}/case/")),
    )
    .unwrap()
    .credential_target()
    .to_string();
    assert_ne!(upper.to_ascii_lowercase(), lower.to_ascii_lowercase());
    let store = PlatformCredentialStore;
    struct Cleanup<'a> {
        store: &'a PlatformCredentialStore,
        targets: Vec<String>,
    }
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            for target in &self.targets {
                let _ = self.store.delete(target);
            }
        }
    }
    let cleanup = Cleanup {
        store: &store,
        targets: vec![
            upper.clone(),
            CredentialVault::pending_target(&upper),
            lower.clone(),
        ],
    };
    let dir = tempfile::tempdir().unwrap();
    let settings_path = dir.path().join("settings.toml");
    std::fs::write(
        &settings_path,
        format!(
            "model-provider = \"openai-chat\"\nmodel-base-url = \"https://{host}/Case/\"\ntranslate-api-key = \"synthetic-credential-manager-upper\"\n"
        ),
    )
    .unwrap();
    let settings = SettingsData::load_from(&settings_path);
    let vault = CredentialVault::production();
    let lower_secret = Secret::new("synthetic-credential-manager-lower").unwrap();

    assert_eq!(
        secure_legacy_credential(&settings, &vault, &upper).unwrap(),
        LegacyCredentialMigration::Migrated
    );
    let settings = remove_migrated_legacy_credential(&settings, &upper, &settings_path).unwrap();
    assert!(settings.legacy_model_api_key().is_none());
    assert!(
        !std::fs::read_to_string(&settings_path)
            .unwrap()
            .contains("synthetic-credential-manager-upper")
    );
    store.write(&lower, &lower_secret).unwrap();
    assert_eq!(
        store.read(&upper).unwrap(),
        Some(Secret::new("synthetic-credential-manager-upper").unwrap())
    );
    assert_eq!(store.read(&lower).unwrap(), Some(lower_secret));

    vault
        .replace_persistent(&upper, "synthetic-credential-manager-replacement".into())
        .unwrap();
    assert_eq!(
        store.read(&upper).unwrap(),
        Some(Secret::new("synthetic-credential-manager-replacement").unwrap())
    );

    vault
        .replace_session(&upper, "synthetic-session-override".into())
        .unwrap();
    assert_eq!(
        vault
            .resolve(&upper, None, false)
            .unwrap()
            .unwrap()
            .source(),
        CredentialSource::Session
    );
    vault.delete(&upper).unwrap();
    assert!(vault.resolve(&upper, None, false).unwrap().is_none());
    store.delete(&lower).unwrap();
    assert!(store.read(&lower).unwrap().is_none());
    drop(cleanup);
    println!("\nMT_WINCRED_ROUND_TRIP_COMPLETED");
}
