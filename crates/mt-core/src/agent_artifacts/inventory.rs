//! Unified project and user-level instruction and skill inventory.
//!
//! Discovery reuses the harness table, canonical-path deduplication and global
//! root stamp cache from [`super::skill`] and [`super::instruction`]. Global
//! roots are injectable so tests and headless callers never read the host's
//! home directory by accident.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

use crate::{
    DocType,
    agent_artifacts::{
        RootSpec, harness,
        instruction::{self, Instruction},
        skill::{self, DiscoveryCache, Origin, Skill},
    },
    workspace::walk,
};

/// How deep supporting directories (`references/`, `scripts/`, `assets/`)
/// may nest before the walk stops.
const SUPPORT_MAX_DEPTH: usize = 8;

/// What one inventory entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArtifactKind {
    Instruction,
    SkillEntry,
    SkillFile,
}

/// One discovered instruction, skill entrypoint, or skill supporting file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub path: PathBuf,
    /// Canonical identity used for deduplication; falls back to `path`.
    pub canonical_path: PathBuf,
    /// Discovery root the entry was found under.
    pub root: PathBuf,
    /// Harness attribution for display (for example `claude-code` or `cursor`).
    pub harness: String,
    /// Path prefix used for instruction labels.
    pub harness_dir: String,
    pub origin: Origin,
    pub kind: ArtifactKind,
    pub doc_type: DocType,
    /// Other paths reaching the same file, typically through a directory alias.
    pub aliases: Vec<PathBuf>,
    /// Display label: instruction label, skill name, or skill-relative path.
    pub label: String,
    /// Path inside the skill directory (`SKILL.md`, `references/guide.md`).
    pub relative_path: Option<String>,
    /// The skill this entry belongs to, when it is a skill entry or file.
    pub skill_name: Option<String>,
    /// The skill directory, when this artifact belongs to a skill.
    pub skill_dir: Option<PathBuf>,
}

/// The deduplicated inventory, in deterministic discovery order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inventory {
    pub entries: Vec<Artifact>,
}

impl Inventory {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn instructions(&self) -> impl Iterator<Item = &Artifact> {
        self.entries
            .iter()
            .filter(|artifact| artifact.kind == ArtifactKind::Instruction)
    }

    pub fn skill_entries(&self) -> impl Iterator<Item = &Artifact> {
        self.entries
            .iter()
            .filter(|artifact| artifact.kind == ArtifactKind::SkillEntry)
    }

    pub fn skill_files(&self) -> impl Iterator<Item = &Artifact> {
        self.entries
            .iter()
            .filter(|artifact| artifact.kind == ArtifactKind::SkillFile)
    }
}

/// Injectables for one discovery run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InventoryRoots {
    pub instruction_project: Vec<RootSpec>,
    pub instruction_global: Vec<RootSpec>,
    pub skill_project: Vec<RootSpec>,
    pub skill_global: Vec<RootSpec>,
}

/// Project roots for one workspace, with harness attribution.
pub fn project_roots_for(workspace: &Path) -> InventoryRoots {
    let instruction_project = instruction::project_root_specs(workspace);
    let skill_project = harness::project_roots()
        .into_iter()
        .map(|rel| {
            let path = workspace.join(rel.split('/').collect::<PathBuf>());
            RootSpec {
                path,
                harness: harness::label_for_root(Path::new(rel), false),
                harness_dir: rel.to_owned(),
            }
        })
        .collect();
    InventoryRoots {
        instruction_project,
        instruction_global: Vec::new(),
        skill_project,
        skill_global: Vec::new(),
    }
}

/// Host global roots with harness attribution.
///
/// Called only from production discovery; injected tests pass their own roots
/// through [`InventoryRoots`].
pub fn host_global_roots() -> InventoryRoots {
    let instruction_global = instruction::global_root_specs();
    let skill_global = harness::global_roots_labelled()
        .into_iter()
        .map(|(path, harness)| RootSpec {
            path,
            harness,
            harness_dir: String::new(),
        })
        .collect();
    InventoryRoots {
        instruction_project: Vec::new(),
        instruction_global,
        skill_project: Vec::new(),
        skill_global,
    }
}

/// Discover workspace artifacts, and optionally host global ones.
pub fn discover(workspace: &Path, include_global: bool) -> Inventory {
    let mut roots = project_roots_for(workspace);
    if include_global {
        let global = host_global_roots();
        roots.instruction_global = global.instruction_global;
        roots.skill_global = global.skill_global;
    }
    let mut cache = DiscoveryCache::default();
    discover_with_cache(&roots, false, &mut cache)
}

/// Discover every injected root, reusing `cache` for global skill roots.
pub fn discover_with_cache(
    roots: &InventoryRoots,
    include_internal: bool,
    cache: &mut DiscoveryCache,
) -> Inventory {
    let instructions =
        instruction::discover_roots(&roots.instruction_project, &roots.instruction_global);

    let workspace_skill_roots: Vec<PathBuf> = roots
        .skill_project
        .iter()
        .map(|root| root.path.clone())
        .collect();
    let global_skill_roots: Vec<PathBuf> = roots
        .skill_global
        .iter()
        .map(|root| root.path.clone())
        .collect();
    let skills = skill::discover_from_roots(
        &workspace_skill_roots,
        &global_skill_roots,
        include_internal,
        cache,
    );

    let mut root_specs: HashMap<&Path, &RootSpec> = HashMap::new();
    for spec in roots.skill_project.iter().chain(&roots.skill_global) {
        root_specs.entry(spec.path.as_path()).or_insert(spec);
    }

    let mut found = Found::default();
    for instruction in instructions {
        found.insert(instruction_artifact(instruction));
    }
    for skill in skills {
        insert_skill(
            &mut found,
            &skill,
            root_specs.get(skill.root.as_path()).copied(),
        );
    }
    found.finish()
}

fn instruction_artifact(instruction: Instruction) -> Artifact {
    let label = instruction.label();
    Artifact {
        canonical_path: canonical_path(&instruction.path),
        path: instruction.path,
        root: instruction.root,
        harness: instruction.harness,
        harness_dir: instruction.harness_dir,
        origin: instruction.origin,
        kind: ArtifactKind::Instruction,
        doc_type: instruction.doc_type,
        aliases: instruction.aliases,
        label,
        relative_path: None,
        skill_name: None,
        skill_dir: None,
    }
}

fn insert_skill(found: &mut Found, skill: &Skill, spec: Option<&RootSpec>) {
    let harness = spec
        .map(|spec| spec.harness.clone())
        .unwrap_or_else(|| harness::label_for_root(&skill.root, skill.origin == Origin::Global));
    let harness_dir = spec
        .map(|spec| spec.harness_dir.clone())
        .unwrap_or_default();
    let entry_canonical = canonical_path(&skill.entry);
    let entry_name = skill.entry.file_name().unwrap_or_default();
    found.insert(Artifact {
        canonical_path: entry_canonical,
        path: skill.entry.clone(),
        root: skill.root.clone(),
        harness: harness.clone(),
        harness_dir: harness_dir.clone(),
        origin: skill.origin,
        kind: ArtifactKind::SkillEntry,
        doc_type: DocType::Skill,
        aliases: skill
            .aliases
            .iter()
            .map(|alias| alias.join(entry_name))
            .collect(),
        label: skill.name.clone(),
        relative_path: Some("SKILL.md".to_owned()),
        skill_name: Some(skill.name.clone()),
        skill_dir: Some(skill.dir.clone()),
    });

    let Ok(skill_root) = std::fs::canonicalize(&skill.dir) else {
        return;
    };
    let mut files = Vec::new();
    let mut visited = HashSet::new();
    for dir in &skill.support_dirs {
        collect_support_files(dir, &skill_root, 0, &mut visited, &mut files);
    }
    files.sort();
    let mut files_by_canonical: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for path in files {
        let Ok(canonical_path) = std::fs::canonicalize(&path) else {
            continue;
        };
        if !canonical_path.starts_with(&skill_root) {
            continue;
        }
        files_by_canonical
            .entry(canonical_path)
            .or_default()
            .push(path);
    }
    for (canonical_path, mut paths) in files_by_canonical {
        let path = paths.remove(0);
        let relative = path
            .strip_prefix(&skill.dir)
            .ok()
            .map(display_relative)
            .unwrap_or_else(|| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .to_owned()
            });
        let mut aliases: Vec<PathBuf> = paths
            .into_iter()
            .chain(skill.aliases.iter().map(|alias| alias.join(&relative)))
            .filter(|alias| *alias != path)
            .collect();
        aliases.sort();
        aliases.dedup();
        let doc_type = DocType::of(&path);
        found.insert(Artifact {
            canonical_path,
            path,
            root: skill.root.clone(),
            harness: harness.clone(),
            harness_dir: harness_dir.clone(),
            origin: skill.origin,
            kind: ArtifactKind::SkillFile,
            doc_type,
            aliases,
            label: relative.clone(),
            relative_path: Some(relative),
            skill_name: Some(skill.name.clone()),
            skill_dir: Some(skill.dir.clone()),
        });
    }
}

fn canonical_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn display_relative(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn collect_support_files(
    dir: &Path,
    skill_root: &Path,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
) {
    if depth > SUPPORT_MAX_DEPTH {
        return;
    }
    let Ok(canonical) = std::fs::canonicalize(dir) else {
        return;
    };
    if !canonical.starts_with(skill_root) || !visited.insert(canonical) {
        return;
    }
    let Ok(mut entries) = walk::entries(dir) else {
        return;
    };
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    for entry in entries {
        let Ok(canonical_entry) = std::fs::canonicalize(&entry.path) else {
            continue;
        };
        if !canonical_entry.starts_with(skill_root) {
            continue;
        }
        let Ok(metadata) = std::fs::metadata(&canonical_entry) else {
            continue;
        };
        if metadata.is_dir() {
            collect_support_files(&entry.path, skill_root, depth + 1, visited, out);
        } else if metadata.is_file() && admitted(&entry.path) {
            out.push(entry.path);
        }
    }
}

/// Path classification first, then the shared content sniff so a binary wearing
/// a text extension is not listed as an openable supporting file.
fn admitted(path: &Path) -> bool {
    DocType::of(path).is_document() && !walk::looks_binary(path)
}

#[derive(Default)]
struct Found {
    entries: Vec<Artifact>,
    indices: HashMap<PathBuf, usize>,
}

impl Found {
    fn insert(&mut self, artifact: Artifact) {
        let key = artifact.canonical_path.clone();
        if let Some(&index) = self.indices.get(&key) {
            let existing = &mut self.entries[index];
            if existing.path != artifact.path {
                existing.aliases.push(artifact.path);
            }
            for alias in artifact.aliases {
                if alias != existing.path {
                    existing.aliases.push(alias);
                }
            }
            return;
        }
        let index = self.entries.len();
        self.indices.insert(key, index);
        self.entries.push(artifact);
    }

    fn finish(mut self) -> Inventory {
        for entry in &mut self.entries {
            entry.aliases.sort();
            entry.aliases.dedup();
        }
        let mut entries = self.entries;
        entries.sort_by(|a, b| {
            a.origin
                .cmp(&b.origin)
                .then_with(|| a.kind.cmp(&b.kind))
                .then_with(|| a.skill_name.cmp(&b.skill_name))
                .then_with(|| a.label.cmp(&b.label))
                .then_with(|| a.harness.cmp(&b.harness))
                .then_with(|| a.path.cmp(&b.path))
        });
        Inventory { entries }
    }
}
