//! Fail-closed filesystem guards, duplicate-key JSON parsing, and digest helpers.

use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[cfg(windows)]
use std::os::windows::fs::MetadataExt as _;

use serde::Deserializer as _;
use serde::de::{self, DeserializeOwned, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

struct RejectDuplicateKeys;

impl<'de> DeserializeSeed<'de> for RejectDuplicateKeys {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for RejectDuplicateKeys {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E>(self, _value: bool) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(())
    }

    fn visit_i64<E>(self, _value: i64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(())
    }

    fn visit_u64<E>(self, _value: u64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(())
    }

    fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(())
    }

    fn visit_str<E>(self, _value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(())
    }

    fn visit_string<E>(self, _value: String) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(())
    }

    fn visit_none<E>(self) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(())
    }

    fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_any(self)
    }

    fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        while sequence.next_element_seed(RejectDuplicateKeys)?.is_some() {}
        Ok(())
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut keys = BTreeSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !keys.insert(key) {
                return Err(de::Error::custom("duplicate JSON object key"));
            }
            map.next_value_seed(RejectDuplicateKeys)?;
        }
        Ok(())
    }
}

pub(super) fn parse_json<T: DeserializeOwned>(bytes: &[u8], error: &str) -> Result<T, String> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    deserializer
        .deserialize_any(RejectDuplicateKeys)
        .map_err(|_| error.to_owned())?;
    deserializer.end().map_err(|_| error.to_owned())?;
    serde_json::from_slice(bytes).map_err(|_| error.to_owned())
}

pub(super) fn read_private_file(
    path: &Path,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>, String> {
    let safe_path = reject_unsafe_path(path, label)?;
    let file = OpenOptions::new()
        .read(true)
        .open(&safe_path)
        .map_err(|_| format!("could not read {label}"))?;
    let opened_metadata = file
        .metadata()
        .map_err(|_| format!("could not inspect {label}"))?;
    if !opened_metadata.is_file() || opened_metadata.len() > max_bytes as u64 {
        return Err(format!("{label} exceeds its bound"));
    }
    let mut bytes = Vec::with_capacity(max_bytes.min(64 * 1024));
    (&file)
        .take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| format!("could not read {label}"))?;
    if bytes.len() > max_bytes {
        return Err(format!("{label} exceeds its bound"));
    }
    let final_metadata = file
        .metadata()
        .map_err(|_| format!("could not inspect {label}"))?;
    if !final_metadata.is_file()
        || final_metadata.len() > max_bytes as u64
        || bytes.len() as u64 > max_bytes as u64
    {
        return Err(format!("{label} exceeds its bound"));
    }
    Ok(bytes)
}

pub(super) fn write_create_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("receipt path is required".to_owned());
    }
    let safe_path = reject_unsafe_path(path, "receipt")?;
    let parent = safe_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| "receipt path has no parent".to_owned())?;
    fs::create_dir_all(parent).map_err(|_| "could not create receipt directory".to_owned())?;
    let safe_path = reject_unsafe_path(&safe_path, "receipt")?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(safe_path)
        .map_err(|_| "receipt path already exists or is unavailable".to_owned())?;
    file.write_all(bytes)
        .and_then(|()| file.write_all(b"\n"))
        .map_err(|_| "could not write receipt".to_owned())
}

fn reject_unsafe_path(path: &Path, label: &str) -> Result<PathBuf, String> {
    let current_dir = env::current_dir().map_err(|_| format!("{label} path is unavailable"))?;
    let repository_root = repository_root()?;
    reject_unsafe_path_from(path, label, &current_dir, &repository_root)
}

pub(super) fn repository_root() -> Result<PathBuf, String> {
    repository_root_from_manifest(Path::new(env!("CARGO_MANIFEST_DIR")))
}

// CARGO_MANIFEST_DIR is a compile-time source anchor. A moved binary therefore
// fails closed when its source checkout and immutable corpus are unavailable.
pub(super) fn repository_root_from_manifest(manifest_dir: &Path) -> Result<PathBuf, String> {
    let crates_dir = manifest_dir
        .parent()
        .ok_or_else(|| "workspace manifest anchor is unavailable".to_owned())?;
    let root = crates_dir
        .parent()
        .ok_or_else(|| "workspace root manifest anchor is unavailable".to_owned())?;
    let root = canonicalize_existing_directory(root, "workspace manifest anchor")?;
    let manifest = root.join("Cargo.toml");
    let manifest_metadata = fs::symlink_metadata(&manifest)
        .map_err(|_| "workspace root manifest is unavailable".to_owned())?;
    if metadata_is_reparse_or_symlink(&manifest_metadata) || !manifest_metadata.is_file() {
        return Err("workspace root manifest is unavailable".to_owned());
    }
    canonicalize_existing_directory(
        &root.join("evaluation").join("goal-01"),
        "immutable evaluation corpus",
    )?;
    Ok(root)
}

pub(super) fn reject_unsafe_path_from(
    path: &Path,
    label: &str,
    current_dir: &Path,
    repository_root: &Path,
) -> Result<PathBuf, String> {
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        current_dir.join(path)
    };
    reject_reparse_ancestors(&absolute, label)?;
    let normalized = normalize_path(&absolute);
    let resolved = canonicalize_nearest_existing_parent(&normalized, label)?;
    let immutable = canonicalize_existing_directory(
        &repository_root.join("evaluation").join("goal-01"),
        "immutable evaluation corpus",
    )?;
    if path_starts_with(&resolved, &immutable) {
        return Err(format!(
            "{label} must remain outside the immutable evaluation corpus"
        ));
    }
    Ok(resolved)
}

fn metadata_is_reparse_or_symlink(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn reject_reparse_ancestors(path: &Path, label: &str) -> Result<(), String> {
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata_is_reparse_or_symlink(&metadata) => {
                return Err(format!("{label} must not use a symlink or reparse path"));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(format!("{label} path is unavailable")),
        }
    }
    Ok(())
}

fn canonicalize_existing_directory(path: &Path, label: &str) -> Result<PathBuf, String> {
    let metadata = fs::symlink_metadata(path).map_err(|_| format!("{label} is unavailable"))?;
    if metadata_is_reparse_or_symlink(&metadata) || !metadata.is_dir() {
        return Err(format!("{label} is unavailable"));
    }
    fs::canonicalize(path).map_err(|_| format!("{label} is unavailable"))
}

fn canonicalize_nearest_existing_parent(path: &Path, label: &str) -> Result<PathBuf, String> {
    let mut candidate = path.to_owned();
    let mut missing = Vec::new();
    loop {
        match fs::symlink_metadata(&candidate) {
            Ok(metadata) => {
                if metadata_is_reparse_or_symlink(&metadata) {
                    return Err(format!("{label} must not use a symlink or reparse path"));
                }
                let mut resolved = fs::canonicalize(&candidate)
                    .map_err(|_| format!("{label} path is unavailable"))?;
                for component in missing.iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let name = candidate
                    .file_name()
                    .ok_or_else(|| format!("{label} path is unavailable"))?;
                missing.push(name.to_owned());
                if !candidate.pop() {
                    return Err(format!("{label} path is unavailable"));
                }
            }
            Err(_) => return Err(format!("{label} path is unavailable")),
        }
    }
}

fn path_starts_with(path: &Path, prefix: &Path) -> bool {
    #[cfg(windows)]
    {
        let mut path_components = path.components();
        prefix.components().all(|prefix_component| {
            path_components.next().is_some_and(|path_component| {
                path_component
                    .as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&prefix_component.as_os_str().to_string_lossy())
            })
        })
    }
    #[cfg(not(windows))]
    {
        path.starts_with(prefix)
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

pub(super) fn digest_json(value: &Value) -> Result<String, String> {
    let canonical = canonical_value(value);
    let bytes = serde_json::to_vec(&canonical)
        .map_err(|_| "could not serialize digest input".to_owned())?;
    Ok(mt_core::hex::sha256(&bytes))
}

fn canonical_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), canonical_value(value)))
                .collect::<BTreeMap<_, _>>()
                .into_iter()
                .collect(),
        ),
        Value::Array(values) => Value::Array(values.iter().map(canonical_value).collect()),
        other => other.clone(),
    }
}

pub(super) fn validate_stable_id(value: &str, field: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-'))
    {
        return Err(format!("{field} is invalid"));
    }
    Ok(())
}

pub(super) fn validate_digest(value: &str, field: &str, allow_zero: bool) -> Result<(), String> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || (!allow_zero && value.bytes().all(|byte| byte == b'0'))
    {
        return Err(format!("{field} is invalid"));
    }
    Ok(())
}

pub(super) fn decode_sha256(value: &str, field: &str) -> Result<[u8; 32], String> {
    validate_digest(value, field, false)?;
    mt_core::hex::decode::<32>(value)
        .ok_or_else(|| "digest contains a non-hexadecimal byte".to_owned())
}
