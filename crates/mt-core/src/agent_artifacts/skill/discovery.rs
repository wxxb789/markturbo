//! Workspace and global Agent Skill discovery, canonical aliasing, and root caching.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::agent_artifacts::harness;
use crate::diagnostic::Diagnostic;

use super::parse::parse;
use super::{Origin, Skill, SkillMeta};

/// Conventional supporting directories inside a skill.
const SUPPORT_DIRS: &[&str] = &["scripts", "references", "assets"];

/// How deep to descend under a discovery root when looking for `SKILL.md`.
///
/// Matches the Vercel walker's documented three levels, which allows category
/// folders (`root/category/skill/SKILL.md`) without scanning a whole repo.
const MAX_DEPTH: usize = 3;

/// Directory names, relative to the workspace root, that conventionally hold
/// skills.
///
/// Derived from the harness table in [`crate::agent_artifacts::harness`], so
/// supporting a new harness is one line there and nothing else in the app
/// changes.
pub fn discovery_roots() -> Vec<&'static str> {
    harness::project_roots()
}

/// What to search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Discovery {
    /// Search the harness global directories (`~/.claude/skills`, …) as well as
    /// the workspace.
    pub global: bool,
    /// Include skills marked `metadata.internal: true`.
    ///
    /// The reference tooling hides these unless `INSTALL_INTERNAL_SKILLS=1`;
    /// [`Discovery::from_env`] honors the same variable.
    pub include_internal: bool,
}

impl Discovery {
    /// Workspace only — the conservative default, and what tests want.
    pub const WORKSPACE: Self = Self {
        global: false,
        include_internal: false,
    };

    /// Everything a harness on this machine could see.
    pub fn everything() -> Self {
        Self {
            global: true,
            ..Self::from_env()
        }
    }

    /// Defaults, with `INSTALL_INTERNAL_SKILLS` applied.
    pub fn from_env() -> Self {
        let include_internal = std::env::var("INSTALL_INTERNAL_SKILLS")
            .is_ok_and(|v| matches!(v.trim(), "1" | "true"));
        Self {
            global: false,
            include_internal,
        }
    }
}

/// Parsed global discovery results that survive ordinary refreshes.
///
/// Workspace roots are deliberately not cached: their watcher events describe
/// the project the user is actively editing, and their scan is already cheap.
/// Global roots are the expensive part, so each one is reused only while every
/// directory visited by the previous walk still has the same direct entries
/// and filesystem stamp, and every discovered entry document still has the
/// same filesystem stamp.
#[derive(Debug, Clone, Default)]
pub struct DiscoveryCache {
    pub(super) global_roots: BTreeMap<PathBuf, CachedRoot>,
    #[cfg(test)]
    pub(super) global_scans: usize,
}

impl DiscoveryCache {
    /// Force the next discovery to rescan every global root.
    pub fn clear(&mut self) {
        self.global_roots.clear();
    }
}

#[derive(Debug, Clone)]
pub(super) struct CachedRoot {
    pub(super) fingerprint: RootFingerprint,
    pub(super) skills: Vec<KeyedSkill>,
}

#[derive(Debug, Clone)]
pub(super) struct KeyedSkill {
    pub(super) canonical_dir: PathBuf,
    pub(super) skill: Skill,
}

#[derive(Debug, Clone)]
pub(super) enum RootFingerprint {
    Missing,
    Present {
        canonical_root: PathBuf,
        directories: Vec<PathStamp>,
        entries: Vec<PathStamp>,
    },
}

impl RootFingerprint {
    fn matches(&self, root: &Path) -> bool {
        match self {
            Self::Missing => match std::fs::metadata(root) {
                Ok(metadata) => !metadata.is_dir(),
                Err(err) => err.kind() == std::io::ErrorKind::NotFound,
            },
            Self::Present {
                canonical_root,
                directories,
                entries,
            } => {
                std::fs::canonicalize(root).ok().as_ref() == Some(canonical_root)
                    && directories.iter().all(PathStamp::matches_directory)
                    && entries.iter().all(PathStamp::matches_file)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PathStamp {
    path: PathBuf,
    pub(super) modified: SystemTime,
    len: Option<u64>,
    pub(super) children: Option<Vec<OsString>>,
}

impl PathStamp {
    pub(super) fn directory(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        if !metadata.is_dir() {
            return None;
        }
        let mut children: Vec<_> = std::fs::read_dir(path)
            .ok()?
            .map(|entry| entry.ok().map(|entry| entry.file_name()))
            .collect::<Option<_>>()?;
        children.sort();
        Some(Self {
            path: path.to_path_buf(),
            modified: metadata.modified().ok()?,
            len: None,
            children: Some(children),
        })
    }

    fn file(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        Some(Self {
            path: path.to_path_buf(),
            modified: metadata.modified().ok()?,
            len: Some(metadata.len()),
            children: None,
        })
    }

    pub(super) fn matches_directory(&self) -> bool {
        Self::directory(&self.path).as_ref() == Some(self)
    }

    fn matches_file(&self) -> bool {
        Self::file(&self.path).as_ref() == Some(self)
    }
}

pub(super) struct FingerprintBuilder {
    canonical_root: Option<PathBuf>,
    directories: Vec<PathStamp>,
    entries: Vec<PathStamp>,
    cacheable: bool,
}

impl FingerprintBuilder {
    pub(super) fn new(root: &Path) -> Self {
        Self {
            canonical_root: std::fs::canonicalize(root).ok(),
            directories: Vec::new(),
            entries: Vec::new(),
            cacheable: true,
        }
    }

    fn record_directory(&mut self, path: &Path) -> bool {
        match PathStamp::directory(path) {
            Some(stamp) => {
                self.directories.push(stamp);
                true
            }
            None => {
                self.cacheable = false;
                false
            }
        }
    }

    fn invalidate(&mut self) {
        self.cacheable = false;
    }

    fn record_entry(&mut self, before: Option<PathStamp>, path: &Path, read_ok: bool) {
        let after = PathStamp::file(path);
        match (read_ok, before, after) {
            (true, Some(before), Some(after)) if before == after => self.entries.push(after),
            _ => self.cacheable = false,
        }
    }

    pub(super) fn finish(self) -> Option<RootFingerprint> {
        if !self.cacheable {
            return None;
        }
        Some(RootFingerprint::Present {
            canonical_root: self.canonical_root?,
            directories: self.directories,
            entries: self.entries,
        })
    }
}

/// Discover skills under `workspace`.
///
/// Searches the workspace's own conventional directories only. Use
/// [`discover_with`] to also search the harness global directories — this
/// signature deliberately stays hermetic so a test or a headless tool cannot
/// accidentally pick up whatever the developer has installed.
pub fn discover(workspace: &Path) -> Vec<Skill> {
    discover_with(workspace, Discovery::WORKSPACE)
}

/// Discover skills, controlling how far to look.
///
/// A directory containing `SKILL.md` is a leaf: nested skills below it are not
/// visited, matching the documented "shallower shadows nested" rule. Results
/// are sorted by origin then name so the explorer is stable across runs.
pub fn discover_with(workspace: &Path, options: Discovery) -> Vec<Skill> {
    let workspace_roots = project_discovery_roots(workspace);
    let global_roots = options
        .global
        .then(harness::global_roots)
        .unwrap_or_default();

    discover_uncached(&workspace_roots, &global_roots, options.include_internal)
}

/// Discover skills while reusing unchanged global roots.
pub fn discover_with_cache(
    workspace: &Path,
    options: Discovery,
    cache: &mut DiscoveryCache,
) -> Vec<Skill> {
    let workspace_roots = project_discovery_roots(workspace);
    let global_roots = options
        .global
        .then(harness::global_roots)
        .unwrap_or_default();

    discover_from_roots(
        &workspace_roots,
        &global_roots,
        options.include_internal,
        cache,
    )
}

fn project_discovery_roots(workspace: &Path) -> Vec<PathBuf> {
    harness::project_roots()
        .into_iter()
        .map(|root| workspace.join(rel_path(root)))
        .collect()
}

pub(super) fn discover_uncached(
    workspace_roots: &[PathBuf],
    global_roots: &[PathBuf],
    include_internal: bool,
) -> Vec<Skill> {
    let mut found = Found::default();

    for root in workspace_roots {
        walk(root, root, Origin::Workspace, 0, &mut found, None);
    }

    for root in global_roots {
        walk(root, root, Origin::Global, 0, &mut found, None);
    }

    finish_discovery(found, include_internal)
}

pub(crate) fn discover_from_roots(
    workspace_roots: &[PathBuf],
    global_roots: &[PathBuf],
    include_internal: bool,
    cache: &mut DiscoveryCache,
) -> Vec<Skill> {
    // Turning global discovery off is a view choice, not an invalidation. Keep
    // the snapshots so turning it back on does not cold-scan every harness.
    if !global_roots.is_empty() {
        cache
            .global_roots
            .retain(|root, _| global_roots.contains(root));
    }

    let mut found = Found::default();
    for root in workspace_roots {
        walk(root, root, Origin::Workspace, 0, &mut found, None);
    }

    for root in global_roots {
        for keyed in cached_root(root, cache) {
            found.insert_keyed(keyed.canonical_dir, keyed.skill);
        }
    }

    finish_discovery(found, include_internal)
}

pub(super) fn cached_root(root: &Path, cache: &mut DiscoveryCache) -> Vec<KeyedSkill> {
    if let Some(cached) = cache.global_roots.get(root)
        && cached.fingerprint.matches(root)
    {
        return cached.skills.clone();
    }

    #[cfg(test)]
    {
        cache.global_scans += 1;
    }

    let (skills, fingerprint) = scan_root(root);
    publish_root_scan(root, cache, skills, fingerprint)
}

pub(super) fn publish_root_scan(
    root: &Path,
    cache: &mut DiscoveryCache,
    skills: Vec<KeyedSkill>,
    fingerprint: Option<RootFingerprint>,
) -> Vec<KeyedSkill> {
    match fingerprint {
        Some(fingerprint) => {
            cache.global_roots.insert(
                root.to_path_buf(),
                CachedRoot {
                    fingerprint,
                    skills: skills.clone(),
                },
            );
        }
        None => {
            return cache
                .global_roots
                .get(root)
                .map(|cached| cached.skills.clone())
                .unwrap_or_default();
        }
    }
    skills
}

fn scan_root(root: &Path) -> (Vec<KeyedSkill>, Option<RootFingerprint>) {
    match std::fs::metadata(root) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return (Vec::new(), Some(RootFingerprint::Missing)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return (Vec::new(), Some(RootFingerprint::Missing));
        }
        Err(_) => return (Vec::new(), None),
    }

    let mut found = Found::default();
    let mut fingerprint = FingerprintBuilder::new(root);
    walk(
        root,
        root,
        Origin::Global,
        0,
        &mut found,
        Some(&mut fingerprint),
    );
    (found.into_keyed(), fingerprint.finish())
}

fn finish_discovery(found: Found, include_internal: bool) -> Vec<Skill> {
    let mut skills = found.skills;

    if !include_internal {
        skills.retain(|s| !s.is_internal());
    }
    skills.sort_by(|a, b| {
        a.origin
            .cmp(&b.origin)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.dir.cmp(&b.dir))
    });
    skills
}

fn rel_path(path: &str) -> PathBuf {
    path.split('/').collect()
}

/// Accumulator that collapses paths reaching the same directory.
#[derive(Default)]
pub(super) struct Found {
    pub(super) skills: Vec<Skill>,
    /// Canonical directory of each accepted skill, parallel to `skills`.
    keys: Vec<PathBuf>,
    key_indices: HashMap<PathBuf, usize>,
}

impl Found {
    /// Record `skill`, or fold it into an existing entry as an alias.
    ///
    /// Keyed on the canonical path so a junction and its target collapse. The
    /// first arrival wins, which is why root order encodes preference.
    ///
    /// This is also what makes a symlink cycle harmless: a revisited directory
    /// produces an alias, never a second entry. Termination itself comes from
    /// [`MAX_DEPTH`] — a deliberate visited-set would suppress exactly the
    /// cross-root revisits that aliases are made of.
    fn insert(&mut self, skill: Skill) {
        let key = canonical(&skill.dir);
        self.insert_keyed(key, skill);
    }

    pub(super) fn insert_keyed(&mut self, key: PathBuf, skill: Skill) {
        if let Some(&ix) = self.key_indices.get(&key) {
            let existing = &mut self.skills[ix];
            for alias in std::iter::once(skill.dir).chain(skill.aliases) {
                if existing.dir != alias && !existing.aliases.contains(&alias) {
                    existing.aliases.push(alias);
                }
            }
            return;
        }
        self.key_indices.insert(key.clone(), self.skills.len());
        self.keys.push(key);
        self.skills.push(skill);
    }

    fn into_keyed(self) -> Vec<KeyedSkill> {
        self.keys
            .into_iter()
            .zip(self.skills)
            .map(|(canonical_dir, skill)| KeyedSkill {
                canonical_dir,
                skill,
            })
            .collect()
    }
}

/// A path's canonical form, for identity comparison only.
///
/// Falls back to the path as given: `canonicalize` fails on a broken link, and
/// a skill whose directory cannot be resolved should still be listed once
/// rather than vanish. The result is never displayed — on Windows it is a
/// `\\?\` UNC path.
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn walk(
    root: &Path,
    dir: &Path,
    origin: Origin,
    depth: usize,
    out: &mut Found,
    mut fingerprint: Option<&mut FingerprintBuilder>,
) {
    if depth > MAX_DEPTH {
        return;
    }
    if let Some(fingerprint) = fingerprint.as_deref_mut() {
        if !fingerprint.record_directory(dir) {
            return;
        }
    } else if !dir.is_dir() {
        return;
    }
    if let Some(skill) = load_with_origin_recorded(root, dir, origin, fingerprint.as_deref_mut()) {
        // Leaf: do not descend into a skill's own subdirectories.
        out.insert(skill);
        return;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => {
            if let Some(fingerprint) = fingerprint.as_deref_mut() {
                fingerprint.invalidate();
            }
            return;
        }
    };
    let mut children = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                if let Some(fingerprint) = fingerprint.as_deref_mut() {
                    fingerprint.invalidate();
                }
                continue;
            }
        };
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => {
                if let Some(fingerprint) = fingerprint.as_deref_mut() {
                    fingerprint.invalidate();
                }
                continue;
            }
        };
        let path = entry.path();
        let is_dir = if file_type.is_dir() {
            true
        } else if file_type.is_symlink() {
            match std::fs::metadata(&path) {
                Ok(metadata) => metadata.is_dir(),
                Err(_) => {
                    if let Some(fingerprint) = fingerprint.as_deref_mut() {
                        fingerprint.invalidate();
                    }
                    false
                }
            }
        } else {
            false
        };
        if is_dir
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_none_or(|n| !crate::workspace::walk::is_noise_dir(n))
        {
            children.push(path);
        }
    }
    children.sort();
    for child in children {
        walk(
            root,
            &child,
            origin,
            depth + 1,
            out,
            fingerprint.as_deref_mut(),
        );
    }
}

/// Load the skill rooted at `dir`, if it has an entry document.
pub fn load(root: &Path, dir: &Path) -> Option<Skill> {
    load_with_origin_recorded(root, dir, Origin::Workspace, None)
}

pub(super) fn load_with_origin_recorded(
    root: &Path,
    dir: &Path,
    origin: Origin,
    mut fingerprint: Option<&mut FingerprintBuilder>,
) -> Option<Skill> {
    let entry = match entry_path(dir) {
        Ok(Some(entry)) => entry,
        Ok(None) => return None,
        Err(_) => {
            if let Some(fingerprint) = fingerprint.as_deref_mut() {
                fingerprint.invalidate();
            }
            return None;
        }
    };
    let dir_name = dir.file_name()?.to_str()?.to_string();
    let before = fingerprint.as_ref().and_then(|_| PathStamp::file(&entry));

    let (meta, mut diagnostics, read_ok) = match std::fs::read_to_string(&entry) {
        Ok(source) => {
            let (meta, diagnostics) = parse(&source, &dir_name);
            (meta, diagnostics, true)
        }
        Err(err) => (
            SkillMeta::default(),
            vec![Diagnostic::error(
                "skill",
                format!("cannot read {}: {err}", entry.display()),
            )],
            false,
        ),
    };
    if let Some(fingerprint) = fingerprint.as_deref_mut() {
        fingerprint.record_entry(before, &entry, read_ok);
    }

    let name = meta
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&dir_name)
        .to_string();

    let mut support_dirs = Vec::new();
    for name in SUPPORT_DIRS {
        let path = dir.join(name);
        match std::fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => support_dirs.push(path),
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                if let Some(fingerprint) = fingerprint.as_deref_mut() {
                    fingerprint.invalidate();
                }
            }
        }
    }

    diagnostics.sort_by_key(|d| d.severity);

    Some(Skill {
        dir: dir.to_path_buf(),
        entry,
        root: root.to_path_buf(),
        origin,
        aliases: Vec::new(),
        name,
        meta,
        diagnostics,
        support_dirs,
    })
}

/// Find a skill's entry document. `SKILL.md` is canonical; `skill.md` is
/// accepted because the reference parser does and case-insensitive filesystems
/// make the distinction meaningless anyway.
fn entry_path(dir: &Path) -> std::io::Result<Option<PathBuf>> {
    for name in ["SKILL.md", "skill.md"] {
        let candidate = dir.join(name);
        match std::fs::metadata(&candidate) {
            Ok(metadata) if metadata.is_file() => return Ok(Some(candidate)),
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(None)
}
