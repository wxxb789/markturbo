use super::storage::{SettingsWriteIntent, env_path};
use super::*;

#[test]
fn defaults_follow_the_system_theme() {
    assert_eq!(SettingsData::default().theme, ThemePreference::System);
}

#[test]
fn usage_metrics_default_off_and_round_trip_explicit_consent() {
    assert!(!SettingsData::default().usage_metrics_enabled);
    let legacy: SettingsData = toml::from_str("theme = 'dark'").unwrap();
    assert!(!legacy.usage_metrics_enabled);

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    let enabled = SettingsData {
        usage_metrics_enabled: true,
        ..SettingsData::default()
    };
    enabled
        .try_save_to_with_intent(&path, SettingsWriteIntent::UsageMetricsConsent)
        .unwrap();
    let mut stale = SettingsData::load_from(&path);
    assert!(stale.usage_metrics_enabled);

    let mut disabled = stale.clone();
    disabled.usage_metrics_enabled = false;
    disabled
        .try_save_to_with_intent(&path, SettingsWriteIntent::UsageMetricsConsent)
        .unwrap();
    stale.theme = ThemePreference::Dark;
    let saved = stale.try_save_general_to(&path).unwrap();
    assert_eq!(saved.theme, ThemePreference::Dark);
    assert!(!saved.usage_metrics_enabled);
    assert!(!SettingsData::load_from(&path).usage_metrics_enabled);
}

#[cfg(target_os = "windows")]
#[test]
fn settings_and_usage_with_same_relative_consent_path_share_a_test_lock() {
    use std::io::ErrorKind;

    let directory = tempfile::tempdir_in(".").unwrap();
    let consent_path = Path::new(directory.path().file_name().unwrap());
    // Check both writers against the expected lock from a different thread.
    let settings_guard = crate::process_lock::settings_write_for_test(consent_path).unwrap();
    let usage = crate::usage::UsageStore::open_in(directory.path(), consent_path, false);

    let (settings_write, usage_write) = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                (
                    SettingsData::default()
                        .try_save_to_with_intent(consent_path, SettingsWriteIntent::General),
                    usage.clear(),
                )
            })
            .join()
            .unwrap()
    });
    assert_eq!(
        settings_write.map_err(|error| error.kind()),
        Err(ErrorKind::WouldBlock)
    );
    assert_eq!(
        usage_write,
        Err(crate::usage::UsageError::Io(ErrorKind::WouldBlock))
    );

    drop(settings_guard);
    assert!(usage.clear().is_ok());
}

#[test]
fn keys_round_trip() {
    for preference in ThemePreference::ALL {
        assert_eq!(ThemePreference::from_key(preference.key()), preference);
    }
    for group in GroupBy::ALL {
        assert_eq!(GroupBy::from_key(group.key()), group);
    }
    assert_eq!(
        ThemePreference::from_key("nonsense"),
        ThemePreference::System
    );
    assert_eq!(GroupBy::from_key(""), GroupBy::Origin);
}

#[test]
fn settings_round_trip_through_toml() {
    let settings = SettingsData {
        theme: ThemePreference::Dark,
        translate_to: "ja".into(),
        skills_group_by: GroupBy::Harness,
        show_welcome_on_startup: false,
        recent_targets: vec![RecentTarget::new(
            PathBuf::from("C:/work/notes.md"),
            RecentTargetKind::File,
            "notes.md",
        )],
        ..SettingsData::default()
    };

    let text = toml::to_string_pretty(&settings).unwrap();
    let back: SettingsData = toml::from_str(&text).unwrap();
    assert_eq!(back, settings);
}

/// Whether any key in the parsed document satisfies `predicate`, however
/// deep. Serialization checks walk the parsed document instead of scanning
/// its text, so a value that spells a field name cannot decide the answer.
fn keys_any(table: &toml::Table, predicate: &impl Fn(&str) -> bool) -> bool {
    table
        .iter()
        .any(|(key, value)| predicate(key) || value_has_key(value, predicate))
}

fn value_has_key(value: &toml::Value, predicate: &impl Fn(&str) -> bool) -> bool {
    match value {
        toml::Value::Table(nested) => keys_any(nested, predicate),
        toml::Value::Array(items) => items.iter().any(|item| value_has_key(item, predicate)),
        _ => false,
    }
}

#[test]
fn current_settings_never_serialize_an_api_credential_field() {
    let text = toml::to_string_pretty(&SettingsData::default()).unwrap();
    let table: toml::Table = toml::from_str(&text).unwrap();

    let legacy: toml::Table = toml::from_str(r#"translate-api-key = "sentinel""#).unwrap();
    assert!(
        keys_any(&legacy, &|key: &str| key.contains("api-key")),
        "the credential predicate must catch the legacy field's key"
    );
    let value_only: toml::Table =
        toml::from_str(r#"model-base-url = "https://gateway.invalid/v1?api-key=sentinel""#)
            .unwrap();
    assert!(
        !keys_any(&value_only, &|key: &str| key.contains("api-key")),
        "a value that spells a credential name is not a credential field"
    );
    let nested_arrays: toml::Table =
        toml::from_str(r#"providers = [[{ api-key = "sentinel" }]]"#).unwrap();
    assert!(
        keys_any(&nested_arrays, &|key: &str| key.contains("api-key")),
        "the credential walk must reach keys inside nested arrays"
    );
    assert!(
        !keys_any(&table, &|key: &str| key.contains("api-key")),
        "credential field leaked:\n{text}"
    );
}

#[test]
fn stale_general_save_cannot_restore_revoked_environment_authorization() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let mut authorized = SettingsData {
        model_environment_key_identity: "markturbo:model:approved".into(),
        ..SettingsData::default()
    };
    authorized.write_to(&path).unwrap();
    let mut stale = SettingsData::load_from(&path);

    authorized.model_environment_key_identity.clear();
    let persisted = authorized
        .try_save_to_with_intent(
            &path,
            SettingsWriteIntent::EnvironmentCredentialAuthorization,
        )
        .unwrap();
    assert!(persisted.model_environment_key_identity.is_empty());

    stale.theme = ThemePreference::Dark;
    let persisted = stale
        .try_save_to_with_intent(&path, SettingsWriteIntent::General)
        .unwrap();
    assert_eq!(persisted.theme, ThemePreference::Dark);
    assert!(persisted.model_environment_key_identity.is_empty());
    assert!(
        SettingsData::load_from(&path)
            .model_environment_key_identity
            .is_empty()
    );
}

#[test]
fn stale_security_state_is_not_written_when_the_settings_file_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing-settings.toml");
    let stale: SettingsData = toml::from_str(
        "model-environment-key-identity = \"stale-authorization\"\n\
         translate-api-key = \"stale-plaintext\"\n",
    )
    .unwrap();

    let persisted = stale
        .try_save_to_with_intent(&path, SettingsWriteIntent::General)
        .unwrap();

    assert!(persisted.model_environment_key_identity.is_empty());
    assert!(persisted.legacy_model_api_key().is_none());
    let text = std::fs::read_to_string(path).unwrap();
    assert!(!text.contains("stale-authorization"));
    assert!(!text.contains("stale-plaintext"));
}

#[test]
fn malformed_current_settings_block_a_stale_security_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let malformed = "translate-api-key = \"current-plaintext\"\n[";
    std::fs::write(&path, malformed).unwrap();
    let stale: SettingsData = toml::from_str(
        "model-environment-key-identity = \"stale-authorization\"\n\
         translate-api-key = \"stale-plaintext\"\n",
    )
    .unwrap();

    let error = stale
        .try_save_to_with_intent(&path, SettingsWriteIntent::General)
        .unwrap_err();

    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(std::fs::read_to_string(path).unwrap(), malformed);
}

#[test]
fn saving_through_a_settings_symlink_updates_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("shared-settings.toml");
    let link = dir.path().join("settings.toml");
    let before = SettingsData {
        theme: ThemePreference::Dark,
        ..SettingsData::default()
    };
    before.write_to(&target).unwrap();
    if create_file_symlink(Path::new("shared-settings.toml"), &link).is_err() {
        return;
    }

    let replacement = SettingsData {
        theme: ThemePreference::Light,
        ..SettingsData::default()
    };
    replacement
        .try_save_to_with_intent(&link, SettingsWriteIntent::General)
        .unwrap();

    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the settings link must stay a link"
    );
    assert_eq!(
        SettingsData::load_from(&target).theme,
        ThemePreference::Light,
        "the save must reach the link's target"
    );
    assert_eq!(SettingsData::load_from(&link).theme, ThemePreference::Light);
}

fn create_file_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link)
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
}

/// TOML cannot represent a scalar after an array table.
#[test]
fn the_settings_document_serializes_recent_targets_last_and_reads_back() {
    let settings = SettingsData {
        recent_targets: vec![RecentTarget::new(
            PathBuf::from("C:/work"),
            RecentTargetKind::Workspace,
            "work",
        )],
        ..SettingsData::default()
    };
    let text = toml::to_string_pretty(&settings).unwrap();
    let recent_start = text
        .find("[[recent-targets]]")
        .expect("recent targets must be TOML array tables");
    assert!(
        !text[..recent_start].contains('['),
        "a table appeared before the recent list; TOML needs every scalar above:\n{text}"
    );
    assert_eq!(toml::from_str::<SettingsData>(&text).unwrap(), settings);
}

#[test]
fn enums_and_field_names_survive_as_the_user_would_type_them() {
    let settings = SettingsData {
        theme: ThemePreference::Dark,
        language: Language::Chinese,
        skills_group_by: GroupBy::Harness,
        ..SettingsData::default()
    };
    let text = toml::to_string_pretty(&settings).unwrap();
    let table: toml::Table = toml::from_str(&text).unwrap();

    assert_eq!(
        table.get("theme").and_then(toml::Value::as_str),
        Some("dark"),
        "{text}"
    );
    assert_eq!(
        table.get("language").and_then(toml::Value::as_str),
        Some("zh-cn"),
        "{text}"
    );
    assert_eq!(
        table.get("skills-group-by").and_then(toml::Value::as_str),
        Some("harness"),
        "{text}"
    );
    assert_eq!(
        table.get("theme-light").and_then(toml::Value::as_str),
        Some(DEFAULT_LIGHT_THEME_ID),
        "{text}"
    );
    let table_shaped: toml::Table = toml::from_str("[theme-light]\nid = \"light\"").unwrap();
    assert!(
        table_shaped.contains_key("theme-light"),
        "the mutation must keep the field under its key"
    );
    assert_ne!(
        table_shaped
            .get("theme-light")
            .and_then(toml::Value::as_str),
        Some(DEFAULT_LIGHT_THEME_ID),
        "a table-shaped theme-light must fail the string-valued check"
    );
    assert!(
        keys_any(&table, &|key: &str| key.contains("theme")),
        "the field-name walk must see the document's keys"
    );
    assert!(
        !keys_any(&table, &|key: &str| key.contains('_')),
        "field names are kebab-case, not snake:\n{text}"
    );
}

#[test]
fn a_partial_file_keeps_the_defaults_for_missing_fields() {
    let back: SettingsData = toml::from_str(r#"theme = "dark""#).unwrap();
    assert_eq!(back.theme, ThemePreference::Dark);
    assert_eq!(back.translate_to, SettingsData::default().translate_to);
    assert_eq!(back.skills_group_by, GroupBy::Origin);
    assert_eq!(back.theme_light, DEFAULT_LIGHT_THEME_ID);
    assert_eq!(back.theme_dark, DEFAULT_DARK_THEME_ID);
    assert!(back.show_welcome_on_startup);
    assert!(back.recent_targets.is_empty());
}

#[test]
fn auto_reload_is_off_until_the_user_asks_for_it() {
    assert!(!SettingsData::default().watch_auto_reload);
    let back: SettingsData = toml::from_str(r#"theme = "dark""#).unwrap();
    assert!(!back.watch_auto_reload);

    let settings = SettingsData {
        watch_auto_reload: true,
        ..SettingsData::default()
    };
    let text = toml::to_string_pretty(&settings).unwrap();
    let back: SettingsData = toml::from_str(&text).unwrap();
    assert!(back.watch_auto_reload);
}

#[test]
fn a_malformed_file_falls_back_rather_than_failing_to_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(&path, "this = is not [ valid toml").unwrap();

    assert_eq!(SettingsData::load_from(&path), SettingsData::default());
    assert!(path.exists(), "must not delete what it could not read");
}

#[test]
fn a_missing_file_is_not_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("never-written.toml");
    assert_eq!(SettingsData::load_from(&path), SettingsData::default());
}

#[test]
fn save_then_load_preserves_every_field() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested").join("settings.toml");

    let settings = SettingsData {
        theme: ThemePreference::Light,
        theme_light: "sepia".into(),
        theme_dark: "nord".into(),
        language: Language::Chinese,
        split_sync_scroll: true,
        watch_auto_reload: true,
        model_provider: "anthropic".into(),
        model_base_url: "https://gw.invalid/openai".into(),
        model_name: "claude-sonnet-5".into(),
        model_environment_key_identity: "markturbo:model:test".into(),
        legacy_model_api_key: None,
        skills_include_internal: true,
        skills_include_global: false,
        skills_group_by: GroupBy::Status,
        translate_to: "de".into(),
        show_welcome_on_startup: false,
        document_pane: DocumentPane::Split,
        sidebar_expanded: false,
        usage_metrics_enabled: true,
        translation_cache_enabled: false,
        recent_targets: vec![RecentTarget::new(
            PathBuf::from("C:/work/notes.md"),
            RecentTargetKind::File,
            "notes.md",
        )],
    };
    settings.save_to(&path);

    assert_eq!(SettingsData::load_from(&path), settings);
}

#[test]
fn legacy_model_fields_load_without_becoming_the_current_serialized_schema() {
    let legacy = r#"
translate-provider = "openai-responses"
translate-model = "gpt-test"
translate-base-url = "https://gateway.invalid/v1"
translate-api-key = "legacy-secret-sentinel"
"#;

    let mut settings: SettingsData = toml::from_str(legacy).unwrap();
    assert_eq!(settings.model_provider, "openai-responses");
    assert_eq!(settings.model_name, "gpt-test");
    assert_eq!(settings.model_base_url, "https://gateway.invalid/v1");
    assert_eq!(
        settings.legacy_model_api_key(),
        Some("legacy-secret-sentinel")
    );

    let before_migration = toml::to_string_pretty(&settings).unwrap();
    let before_table: toml::Table = toml::from_str(&before_migration).unwrap();
    assert!(before_migration.contains("legacy-secret-sentinel"));
    assert!(
        keys_any(&before_table, &|key: &str| key.contains("model-provider")),
        "{before_migration}"
    );
    assert!(
        !keys_any(&before_table, &|key: &str| key
            .contains("translate-provider")),
        "{before_migration}"
    );
    let legacy_table: toml::Table = toml::from_str(legacy).unwrap();
    assert!(
        keys_any(&legacy_table, &|key: &str| key
            .contains("translate-provider")),
        "the key walk must catch the legacy provider key"
    );
    assert!(
        keys_any(&legacy_table, &|key: &str| key
            .contains("translate-api-key")),
        "the key walk must catch the legacy credential key"
    );
    let value_only: toml::Table =
        toml::from_str(r#"model-base-url = "https://gateway.invalid/model-provider""#).unwrap();
    assert!(
        !keys_any(&value_only, &|key: &str| key.contains("model-provider")),
        "a value that spells the current provider key is not the key"
    );

    settings.clear_legacy_model_api_key();
    let after_migration = toml::to_string_pretty(&settings).unwrap();
    let after_table: toml::Table = toml::from_str(&after_migration).unwrap();
    assert!(!after_migration.contains("legacy-secret-sentinel"));
    assert!(
        !keys_any(&after_table, &|key: &str| key.contains("translate-api-key")),
        "{after_migration}"
    );
}

#[test]
fn legacy_credentials_are_redacted_from_debug_output() {
    let settings: SettingsData =
        toml::from_str("translate-api-key = \"debug-secret-sentinel\"").unwrap();

    let debug = format!("{settings:?}");
    assert!(!debug.contains("debug-secret-sentinel"));
    assert!(debug.contains("<redacted>"));
}

#[test]
fn unsafe_legacy_endpoint_is_preserved_until_the_user_explicitly_replaces_it() {
    for base_url in [
        "https://user:settings-secret@example.com/v1/",
        "https://example.com/v1/?api_key=settings-secret",
        "https://example.com/v1/#settings-secret",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let settings = SettingsData {
            model_base_url: base_url.into(),
            ..SettingsData::default()
        };
        let original = toml::to_string_pretty(&settings).unwrap();
        std::fs::write(&path, &original).unwrap();

        let loaded = SettingsData::load_from(&path);

        assert_eq!(loaded.model_base_url, base_url);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }
}

#[test]
fn recent_targets_are_mru_deduplicated_and_capped() {
    let mut settings = SettingsData::default();
    for number in 0..=10 {
        settings.record_recent_target(RecentTarget::new(
            PathBuf::from(format!("workspace-{number}")),
            RecentTargetKind::Workspace,
            format!("Workspace {number}"),
        ));
    }

    assert_eq!(settings.recent_targets.len(), MAX_RECENT_TARGETS);
    assert_eq!(
        settings.recent_targets[0].path,
        PathBuf::from("workspace-10")
    );
    assert_eq!(
        settings.recent_targets.last().unwrap().path,
        PathBuf::from("workspace-1")
    );

    settings.record_recent_target(RecentTarget::new(
        PathBuf::from("workspace-5"),
        RecentTargetKind::File,
        "renamed.md",
    ));
    assert_eq!(settings.recent_targets.len(), MAX_RECENT_TARGETS);
    assert_eq!(
        settings.recent_targets[0].path,
        PathBuf::from("workspace-5")
    );
    assert_eq!(settings.recent_targets[0].kind, RecentTargetKind::File);
    assert_eq!(settings.recent_targets[0].display_name, "renamed.md");
    assert_eq!(
        settings
            .recent_targets
            .iter()
            .filter(|target| target.path.as_path() == Path::new("workspace-5"))
            .count(),
        1
    );
}

#[test]
fn load_normalizes_hand_edited_recent_targets_in_mru_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(
        &path,
        r#"
[[recent-targets]]
path = "workspace-0"
display-name = "Workspace 0"

[[recent-targets]]
path = ""
display-name = "Empty"

[[recent-targets]]
path = "workspace-1"
display-name = "Workspace 1"

[[recent-targets]]
path = "workspace-2"
display-name = "Workspace 2"

[[recent-targets]]
path = "workspace-1"
display-name = "Duplicate"

[[recent-targets]]
path = "workspace-3"
display-name = "Workspace 3"

[[recent-targets]]
path = "workspace-4"
display-name = "Workspace 4"

[[recent-targets]]
path = "workspace-5"
display-name = "Workspace 5"

[[recent-targets]]
path = "workspace-6"
display-name = "Workspace 6"

[[recent-targets]]
path = "workspace-7"
display-name = "Workspace 7"

[[recent-targets]]
path = "workspace-8"
display-name = "Workspace 8"

[[recent-targets]]
path = "workspace-9"
display-name = "Workspace 9"

[[recent-targets]]
path = "workspace-10"
display-name = "Workspace 10"

[[recent-targets]]
path = "workspace-11"
display-name = "Workspace 11"
"#,
    )
    .unwrap();

    let settings = SettingsData::load_from(&path);
    assert_eq!(settings.recent_targets.len(), MAX_RECENT_TARGETS);
    let paths = settings
        .recent_targets
        .iter()
        .map(|target| target.path.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        (0..MAX_RECENT_TARGETS)
            .map(|number| PathBuf::from(format!("workspace-{number}")))
            .collect::<Vec<_>>(),
    );
    assert_eq!(settings.recent_targets[1].display_name, "Workspace 1");
}

#[test]
fn recent_targets_can_be_removed_and_partial_entries_still_load() {
    let mut settings = SettingsData::default();
    let path = PathBuf::from("workspace");
    settings.record_recent_target(RecentTarget::new(
        path.clone(),
        RecentTargetKind::Workspace,
        "workspace",
    ));

    assert!(settings.remove_recent_target(&path));
    assert!(settings.recent_targets.is_empty());
    assert!(!settings.remove_recent_target(&path));

    let back: SettingsData = toml::from_str(
        r#"
[[recent-targets]]
path = "old-file.md"
"#,
    )
    .unwrap();
    assert_eq!(back.recent_targets.len(), 1);
    assert_eq!(back.recent_targets[0].path, PathBuf::from("old-file.md"));
    assert_eq!(back.recent_targets[0].kind, RecentTargetKind::File);
    assert!(back.recent_targets[0].display_name.is_empty());
}

#[test]
fn the_settings_path_is_under_a_markturbo_directory() {
    let path = settings_path().expect("a platform default is always available");
    assert_eq!(
        path.file_name().and_then(|name| name.to_str()),
        Some("settings.toml")
    );
    assert!(
        path.parent()
            .is_some_and(|parent| parent.ends_with("markturbo")),
        "got {}",
        path.display()
    );
}

#[test]
fn a_blank_env_path_is_treated_as_unset() {
    // SAFETY: single-threaded, and the variable is unique to this test.
    unsafe { std::env::set_var("MT_TEST_BLANK_PATH", "   ") };
    assert_eq!(env_path("MT_TEST_BLANK_PATH"), None);
    unsafe { std::env::set_var("MT_TEST_BLANK_PATH", " /tmp/x ") };
    assert_eq!(
        env_path("MT_TEST_BLANK_PATH"),
        Some(PathBuf::from("/tmp/x"))
    );
    unsafe { std::env::remove_var("MT_TEST_BLANK_PATH") };
}
