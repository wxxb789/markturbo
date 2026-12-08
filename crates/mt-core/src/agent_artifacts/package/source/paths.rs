//! Package-relative path validation, canonical/lexical/aliased origin mapping,
//! and navigation path resolution for Agent Skill packages.

use std::path::{Component, Path, PathBuf};

use crate::document::io::SkillOrigin;

use super::super::ReviewRequestBuildError;

pub(in super::super) fn package_path(
    root: &Path,
    relative_path: &str,
) -> Result<PathBuf, ReviewRequestBuildError> {
    validate_skill_relative_path(relative_path)?;
    let mut path = root.to_path_buf();
    for component in relative_path.split('/') {
        path.push(component);
    }
    Ok(path)
}

pub(in super::super) fn navigation_path(
    origin: &SkillOrigin,
    relative_path: &str,
) -> Result<PathBuf, ReviewRequestBuildError> {
    let lexical = package_path(origin.lexical_root(), relative_path)?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;

        // Keep the original user-facing spelling for normal paths, but use
        // the canonical extended-length path when the lexical spelling would
        // exceed Win32's traditional MAX_PATH limit.
        if lexical.as_os_str().encode_wide().count() >= 260 {
            return package_path(origin.canonical_root(), relative_path);
        }
    }
    Ok(lexical)
}

pub(super) fn validate_skill_relative_path(
    relative_path: &str,
) -> Result<(), ReviewRequestBuildError> {
    if relative_path.is_empty() {
        return Err(ReviewRequestBuildError::AgentSkillPathIsNotUtf8);
    }
    for component in relative_path.split('/') {
        if component.is_empty() || matches!(component, "." | "..") {
            return Err(ReviewRequestBuildError::AgentSkillPathIsNotUtf8);
        }
        // Backslash is a legal Unix filename byte, but the package contract
        // normalizes separators to `/`; accepting it would reopen another path.
        #[cfg(unix)]
        if component.contains('\\') {
            return Err(ReviewRequestBuildError::AgentSkillPathIsNotUtf8);
        }
    }
    Ok(())
}

pub(super) fn validated_skill_relative_components(
    relative_path: &str,
) -> Result<Vec<&str>, ReviewRequestBuildError> {
    validate_skill_relative_path(relative_path)?;
    Ok(relative_path.split('/').collect())
}

fn normalized_skill_relative_path(
    root: &Path,
    path: &Path,
) -> Result<String, ReviewRequestBuildError> {
    let relative_path = path
        .strip_prefix(root)
        .map_err(|_| ReviewRequestBuildError::AgentSkillPathIsNotUtf8)?;
    let mut components = Vec::new();
    for component in relative_path.components() {
        let Component::Normal(component) = component else {
            return Err(ReviewRequestBuildError::AgentSkillPathIsNotUtf8);
        };
        components.push(
            component
                .to_str()
                .ok_or(ReviewRequestBuildError::AgentSkillPathIsNotUtf8)?,
        );
    }
    if components.is_empty() {
        return Err(ReviewRequestBuildError::AgentSkillPathIsNotUtf8);
    }
    let normalized = components.join("/");
    validate_skill_relative_path(&normalized)?;
    Ok(normalized)
}

pub(super) fn normalized_skill_origin_path(
    origin: &SkillOrigin,
    path: &Path,
) -> Result<String, ReviewRequestBuildError> {
    let long = crate::workspace::long_path(path);
    let path = crate::workspace::comparison_path(&long);
    let canonical_root =
        crate::workspace::comparison_path(&crate::workspace::long_path(origin.canonical_root()));
    normalized_skill_relative_path(&canonical_root, &path)
        .or_else(|_| {
            normalized_skill_relative_path(
                &crate::workspace::comparison_path(origin.lexical_root()),
                &path,
            )
        })
        .or_else(|_| {
            // The alias scan resolves prefixes, so it takes the long spelling:
            // a Win32 plain spelling rewrites names (trailing dots) that the
            // verbatim spelling keeps literal.
            aliased_skill_origin_relative_path(&canonical_root, &long)
                .ok_or(ReviewRequestBuildError::AgentSkillPathIsNotUtf8)
        })
}

/// Map a path spelled through an ancestor alias of the Skill root to its
/// package-relative name.
///
/// The lexical and canonical root spellings cover only two routes to the same
/// directory. macOS adds a third: `tempfile` reports `/var/...` while
/// `canonicalize` returns `/private/var/...`, so a caller can combine the
/// lexical ancestor prefix with the real directory tail
/// (`/var/.../real/skill/guide.md`), which is neither stored spelling.
///
/// Only the prefix is canonicalized, and the scan stops at the shortest prefix
/// that names the authenticated root, so no component *inside* the root is ever
/// resolved: the remaining components stay lexical and `open_skill_file`
/// opens them from the root descriptor without following links. The bytes can
/// therefore only come from this origin's frozen inventory, and a link inside
/// the root is still refused rather than redirected.
fn aliased_skill_origin_relative_path(canonical_root: &Path, path: &Path) -> Option<String> {
    if !path.is_absolute() {
        return None;
    }
    let mut prefix = PathBuf::new();
    let mut components = path.components();
    for component in components.by_ref() {
        match component {
            Component::Prefix(_) | Component::RootDir => prefix.push(component.as_os_str()),
            Component::Normal(name) => prefix.push(name),
            Component::CurDir | Component::ParentDir => return None,
        }
        // A Windows prefix on its own (`C:`) is drive-relative, so
        // canonicalizing it would resolve against the process CWD.
        if !prefix.is_absolute() {
            continue;
        }
        let Ok(resolved) = std::fs::canonicalize(&prefix) else {
            // A prefix that does not resolve cannot be extended into one that
            // does, so the remaining prefixes cannot match either.
            return None;
        };
        if crate::workspace::comparison_path(&crate::workspace::long_path(&resolved))
            != *canonical_root
        {
            continue;
        }
        return normalized_skill_relative_path(&prefix, path).ok();
    }
    None
}
