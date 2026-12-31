use super::*;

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
