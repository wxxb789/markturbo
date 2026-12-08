//! Local-only filesystem trust boundary, symlink-loop guard, and candidate
//! probing for effective-context resolution.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest as _, Sha256};

use super::super::ContextInput;
use crate::diagnostic::Diagnostic;

pub(super) enum CandidateData {
    Missing,
    NotFile,
    File,
    Failure(io::Error),
}

pub(super) struct Candidate {
    pub(super) path: PathBuf,
    pub(super) physical_path: Option<PathBuf>,
    pub(super) data: CandidateData,
}

pub(super) fn validate_input(input: &ContextInput, state: &mut Sha256) -> Result<(), Diagnostic> {
    // Reject every explicit remote reference before probing any input path.
    // Marker strings otherwise remain verbatim, including spaces and parents.
    for path in [
        &input.workspace,
        &input.target,
        &input.cwd,
        &input.codex_home,
    ]
    .into_iter()
    .map(PathBuf::as_path)
    .chain(
        input
            .fallback_filenames
            .iter()
            .map(|name| Path::new(name.trim())),
    )
    .chain(input.project_root_markers.iter().map(Path::new))
    {
        if remote_path(path) {
            return Err(path_error(remote_path_error()));
        }
    }
    for (name, path, directory) in [
        ("workspace", &input.workspace, true),
        ("target", &input.target, false),
        ("cwd", &input.cwd, true),
        ("CODEX_HOME", &input.codex_home, true),
    ] {
        if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
            return Err(Diagnostic::error(
                "context.invalid-path",
                format!("{name} must be an absolute lexical path without parent traversal."),
            ));
        }
        let metadata = match local_metadata(path) {
            Ok(metadata) => metadata,
            Err(error)
                if name == "CODEX_HOME"
                    && !input.codex_home_override
                    && error.kind() == io::ErrorKind::NotFound =>
            {
                continue;
            }
            Err(error) => {
                if error.kind() == io::ErrorKind::Unsupported {
                    return Err(path_error(error));
                }
                return Err(Diagnostic::error(
                    "context.invalid-path",
                    format!("{name}: {error}"),
                ));
            }
        };
        if directory && !metadata.is_dir() {
            return Err(Diagnostic::error(
                "context.invalid-path",
                format!("{name} must name an existing directory."),
            ));
        }
    }
    let workspace = local_canonicalize(&input.workspace).map_err(path_error)?;
    let cwd = local_canonicalize(&input.cwd).map_err(path_error)?;
    let target = local_canonicalize(&input.target).map_err(path_error)?;
    if !physical_member(&cwd, &workspace) || !physical_member(&target, &workspace) {
        return Err(Diagnostic::error(
            "context.outside-workspace",
            "The target and execution cwd must resolve inside the open workspace.",
        ));
    }
    for path in [&workspace, &cwd, &target] {
        hash(state, path.as_os_str().as_encoded_bytes());
    }
    match local_canonicalize(&input.codex_home) {
        Ok(home) => hash(state, home.as_os_str().as_encoded_bytes()),
        Err(error) if !input.codex_home_override && error.kind() == io::ErrorKind::NotFound => {
            hash(state, b"missing-default-codex-home")
        }
        Err(error) => return Err(path_error(error)),
    }
    // These are effective filename inputs, not layered configuration sources.
    // Absolute or traversing candidates cannot have a valid discovery scope.
    for name in input.fallback_filenames.iter().map(|name| name.trim()) {
        let path = Path::new(name);
        if path.is_absolute()
            || path
                .components()
                .any(|part| matches!(part, Component::ParentDir | Component::Prefix(_)))
        {
            return Err(Diagnostic::error(
                "context.unsupported-configuration",
                "Instruction filenames must remain relative to their discovery directory.",
            ));
        }
    }
    Ok(())
}

fn path_error(error: io::Error) -> Diagnostic {
    Diagnostic::error(
        if error.kind() == io::ErrorKind::Unsupported {
            "context.unsupported-remote"
        } else {
            "context.invalid-path"
        },
        error.to_string(),
    )
}

fn remote_path(path: &Path) -> bool {
    let spelling = path.to_string_lossy().replace('\\', "/");
    if let Some(rest) = spelling
        .strip_prefix("//?/")
        .or_else(|| spelling.strip_prefix("//./"))
    {
        let mut components = rest.split('/');
        let prefix = components.next().unwrap_or_default();
        return prefix.eq_ignore_ascii_case("UNC")
            || (prefix.eq_ignore_ascii_case("GLOBALROOT")
                && components
                    .next()
                    .is_some_and(|component| component.eq_ignore_ascii_case("Device"))
                && components.next().is_some_and(|device| {
                    ["Mup", "LanmanRedirector", "WebDavRedirector"]
                        .into_iter()
                        .any(|redirector| device.eq_ignore_ascii_case(redirector))
                }));
    }
    if spelling.starts_with("//") {
        return true;
    }
    spelling.split_once("://").is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic)
            && scheme
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    })
}

fn remote_path_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "Remote context paths are not supported.",
    )
}

// ERROR_CANT_RESOLVE_FILENAME on Windows; ELOOP on macOS/Linux.
const fn loop_os_error() -> i32 {
    if cfg!(windows) {
        1921
    } else if cfg!(target_os = "macos") {
        62
    } else {
        40
    }
}

fn collapse_parent_dirs(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        if component == Component::ParentDir {
            normalized.pop();
        } else {
            normalized.push(component.as_os_str());
        }
    }
    normalized
}

pub(super) fn local_path(path: &Path) -> io::Result<()> {
    fn inspect(path: &Path, links: &mut Vec<PathBuf>) -> io::Result<PathBuf> {
        if remote_path(path) {
            return Err(remote_path_error());
        }
        // Win32 collapses parents before lookup, even after a missing prefix.
        #[cfg(windows)]
        let normalized = std::path::absolute(path)?;
        #[cfg(windows)]
        let path = normalized.as_path();
        let mut current = PathBuf::new();
        for component in path.components() {
            current.push(component.as_os_str());
            if matches!(component, Component::Prefix(_)) {
                continue;
            }
            if !fs::symlink_metadata(&current)?.file_type().is_symlink() {
                continue;
            }
            let target = fs::read_link(&current)?;
            if remote_path(&target) {
                return Err(remote_path_error());
            }
            // Normalize only the loop key. Probes retain parent segments so
            // missing/../source still has the filesystem's missing semantics.
            let key = collapse_parent_dirs(&current);
            // Windows permits at most 63 reparse points per path. Bound the
            // inspection itself so an acyclic chain cannot exhaust the stack.
            if links.len() >= 63 || links.contains(&key) {
                return Err(io::Error::from_raw_os_error(loop_os_error()));
            }
            links.push(key);
            current = inspect(
                &current.parent().unwrap_or(Path::new("")).join(target),
                links,
            )?;
            links.pop();
        }
        Ok(current)
    }
    // Resolve every link target and its ancestors before probing a child.
    // Mapped filesystems retain the explicit local-filesystem assumption.
    match inspect(path, &mut Vec::new()) {
        Ok(_) => Ok(()),
        // A missing or non-directory prefix cannot be traversed by the
        // following acquisition. Leave its existing failure semantics there.
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

pub(super) fn local_metadata(path: &Path) -> io::Result<fs::Metadata> {
    local_path(path)?;
    fs::metadata(path)
}

pub(super) fn local_canonicalize(path: &Path) -> io::Result<PathBuf> {
    local_path(path)?;
    fs::canonicalize(path)
}

fn physical_member(path: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    {
        let mut components = path.components();
        root.components().all(|root| {
            components.next().is_some_and(|part| {
                part.as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&root.as_os_str().to_string_lossy())
            })
        })
    }
    #[cfg(not(windows))]
    {
        path.starts_with(root)
    }
}

pub(super) fn probe_candidate(path: &Path, state: &mut Sha256) -> Candidate {
    hash(state, path.as_os_str().as_encoded_bytes());
    let mut candidate = Candidate {
        path: path.to_path_buf(),
        physical_path: None,
        data: CandidateData::Missing,
    };
    if let Err(error) = local_path(path) {
        if error.kind() == io::ErrorKind::Unsupported {
            hash(state, b"unsupported-remote");
        } else {
            hash_error_kind(state, &error);
        }
        candidate.data = CandidateData::Failure(error);
        return candidate;
    }
    if let Ok(link) = fs::read_link(path) {
        hash(state, link.as_os_str().as_encoded_bytes());
    }
    match local_metadata(path) {
        Ok(metadata) => {
            candidate.physical_path = match local_canonicalize(path) {
                Ok(physical) => Some(physical),
                Err(error) if metadata.is_file() => {
                    hash_error_kind(state, &error);
                    candidate.data = CandidateData::Failure(error);
                    return candidate;
                }
                Err(_) => None,
            };
            if let Some(physical) = &candidate.physical_path {
                hash(state, physical.as_os_str().as_encoded_bytes());
            }
            if metadata.is_file() {
                hash(state, b"file");
                candidate.data = CandidateData::File;
            } else {
                hash(state, b"not-file");
                candidate.data = CandidateData::NotFile;
            }
        }
        Err(error) => {
            hash_error_kind(state, &error);
            candidate.data = if error.kind() == io::ErrorKind::NotFound {
                CandidateData::Missing
            } else {
                CandidateData::Failure(error)
            };
        }
    }
    candidate
}

pub(super) fn read_selected(path: &Path, state: &mut Sha256) -> io::Result<Vec<u8>> {
    match local_path(path).and_then(|()| fs::read(path)) {
        Ok(bytes) => {
            hash(state, &bytes);
            Ok(bytes)
        }
        Err(error) => {
            hash_error_kind(state, &error);
            Err(error)
        }
    }
}

pub(super) fn discovery_error(
    source: &str,
    path: &Path,
    error: &io::Error,
    project: bool,
) -> Diagnostic {
    if error.kind() == io::ErrorKind::Unsupported {
        let message = format!("{}: {error}", path.display());
        return if project {
            Diagnostic::error("context.unsupported-remote", message)
        } else {
            Diagnostic::warning("context.unsupported-remote", message)
        };
    }
    let cyclic = error.raw_os_error() == Some(loop_os_error())
        || path.ancestors().any(|ancestor| {
            let mut current = ancestor.to_path_buf();
            let mut seen = Vec::new();
            while let Ok(target) = local_path(&current).and_then(|()| fs::read_link(&current)) {
                if remote_path(&target) {
                    return false;
                }
                if seen.contains(&current) {
                    return true;
                }
                seen.push(current.clone());
                let next = if target.is_absolute() {
                    target
                } else {
                    current.parent().unwrap_or(&current).join(target)
                };
                current = collapse_parent_dirs(&next);
                if current.starts_with(ancestor) {
                    return true;
                }
            }
            false
        });
    let source = if cyclic {
        "context.cyclic-discovery"
    } else {
        source
    };
    let message = format!("{}: {error}", path.display());
    if project {
        Diagnostic::error(source, message)
    } else {
        Diagnostic::warning(source, message)
    }
}

pub(super) fn hash(state: &mut Sha256, bytes: &[u8]) {
    state.update((bytes.len() as u64).to_le_bytes());
    state.update(bytes);
}

pub(super) fn hash_error_kind(state: &mut Sha256, error: &io::Error) {
    hash(state, format!("{:?}", error.kind()).as_bytes());
}

#[cfg(test)]
mod tests {
    use super::local_path;

    #[cfg(unix)]
    #[test]
    fn local_path_rejects_an_acyclic_over_limit_link_chain() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("hop64"), "instructions").unwrap();
        for index in (0..64).rev() {
            std::os::unix::fs::symlink(
                format!("hop{}", index + 1),
                directory.path().join(format!("hop{index}")),
            )
            .unwrap();
        }
        let error = local_path(&directory.path().join("hop0")).unwrap_err();
        assert_eq!(
            error.raw_os_error(),
            Some(if cfg!(target_os = "macos") { 62 } else { 40 })
        );
    }

    #[cfg(windows)]
    #[test]
    fn local_path_checks_windows_parents_after_a_missing_prefix() {
        let directory = tempfile::tempdir().unwrap();
        let link = directory.path().join("loop");
        let output = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&link)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let error = local_path(&directory.path().join("missing/../loop/AGENTS.md")).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(1921));
    }
}
