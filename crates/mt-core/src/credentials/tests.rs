use super::*;
use crate::settings::SettingsData;
use crate::test_support::credentials::FakeCredentialStore;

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
