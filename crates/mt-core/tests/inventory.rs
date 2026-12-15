//! Unified project/user instruction and skill inventory over injected roots.

use std::path::{Path, PathBuf};
use std::{collections::HashSet, fs};

use mt_core::{
    DocType, Origin,
    agent_artifacts::{
        RootSpec, instruction,
        inventory::{self, Artifact, ArtifactKind, InventoryRoots},
        skill::DiscoveryCache,
    },
};

fn write(path: &Path, body: &str) {
    write_bytes(path, body.as_bytes());
}

fn write_bytes(path: &Path, body: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fixture directory");
    }
    fs::write(path, body).expect("write fixture");
}

fn write_skill(dir: &Path, name: &str, body: &str) {
    write(
        &dir.join("SKILL.md"),
        &format!("---\nname: {name}\ndescription: Fixture skill.\n---\n\n{body}\n"),
    );
}

fn normalized(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn find<'a>(entries: &'a [Artifact], suffix: &str) -> &'a Artifact {
    entries
        .iter()
        .find(|entry| normalized(&entry.path).ends_with(suffix))
        .unwrap_or_else(|| {
            panic!(
                "missing `{suffix}` in {:?}",
                entries
                    .iter()
                    .map(|entry| normalized(&entry.path))
                    .collect::<Vec<_>>()
            )
        })
}

fn directory_alias(target: &Path, link: &Path) -> bool {
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent).expect("alias parent");
    }
    #[cfg(windows)]
    {
        let target: PathBuf = target.components().collect();
        let link: PathBuf = link.components().collect();
        std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .status()
            .is_ok_and(|status| status.success())
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (target, link);
        false
    }
}

fn broken_file_symlink(link: &Path) -> bool {
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent).expect("link parent");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(link.with_extension("missing-target"), link).is_ok()
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(link.with_extension("missing-target"), link).is_ok()
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = link;
        false
    }
}

fn file_alias(target: &Path, link: &Path) -> bool {
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent).expect("link parent");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (target, link);
        false
    }
}

#[test]
fn discovers_project_and_user_instructions_and_skills_with_attribution() {
    let temp = tempfile::tempdir().expect("temp dir");
    let project = temp.path().join("project");
    let global = temp.path().join("global");

    write(&project.join(".cursorrules"), "cursor rules\n");
    write(&project.join(".cursor/rules/style.mdc"), "style rules\n");
    write(&project.join("AGENTS.md"), "project agents\n");
    write(&project.join("CLAUDE.md"), "project claude\n");
    write(&project.join("CLAUDE.local.md"), "local claude\n");
    write(&project.join("GEMINI.md"), "gemini\n");
    write(&project.join("QWEN.md"), "qwen\n");
    write(&project.join("AGENT.md"), "agent\n");
    write(&project.join(".claude/CLAUDE.md"), "scoped claude\n");
    write(&project.join(".github/review.instructions.md"), "scoped\n");
    write(&project.join("README.md"), "plain docs\n");

    let project_skill = project.join(".claude/skills/fix-bug");
    write_skill(&project_skill, "fix-bug", "Fix one bug.");
    write(&project_skill.join("references/guide.md"), "# Guide\n");
    write(&project_skill.join("references/nested/deep.md"), "# Deep\n");
    write(&project_skill.join("scripts/run.py"), "print('ok')\n");
    write(&project_skill.join("assets/diagram.txt"), "diagram notes\n");
    write_bytes(&project_skill.join("assets/logo.png"), &[0u8, 1, 2, 3]);
    write_bytes(&project_skill.join("assets/archive.zip"), b"PK\x03\x04");
    write_bytes(&project_skill.join("assets/tool.exe"), b"MZ\x90\x00");
    fs::write(project_skill.join("assets/binary.txt"), b"text\0binary").expect("binary fixture");
    write(
        &project_skill.join("references/node_modules/noise.md"),
        "# noise\n",
    );

    let global_skill = global.join(".claude/skills/global-skill");
    write_skill(&global_skill, "global-skill", "Global skill.");
    write(
        &global_skill.join("references/notes.md"),
        "# Global notes\n",
    );
    write(&global.join(".claude/CLAUDE.md"), "user claude\n");
    write(&global.join(".codex/AGENTS.md"), "user codex\n");

    let mut roots = inventory::project_roots_for(&project);
    roots.instruction_global = vec![
        RootSpec {
            path: global.join(".claude"),
            harness: "claude-code".to_owned(),
            harness_dir: ".claude".to_owned(),
        },
        RootSpec {
            path: global.join(".codex"),
            harness: "codex".to_owned(),
            harness_dir: ".codex".to_owned(),
        },
    ];
    roots.skill_global = vec![RootSpec {
        path: global.join(".claude/skills"),
        harness: "claude-code".to_owned(),
        harness_dir: ".claude/skills".to_owned(),
    }];

    let mut cache = DiscoveryCache::default();
    let first = inventory::discover_with_cache(&roots, false, &mut cache);

    let cursorrules = find(&first.entries, "/project/.cursorrules");
    assert_eq!(cursorrules.kind, ArtifactKind::Instruction);
    assert_eq!(cursorrules.doc_type, DocType::CursorRule);
    assert_eq!(cursorrules.origin, Origin::Workspace);
    assert_eq!(cursorrules.harness, "cursor");
    assert_eq!(cursorrules.label, ".cursorrules");

    let cursor_rule = find(&first.entries, "/project/.cursor/rules/style.mdc");
    assert_eq!(cursor_rule.kind, ArtifactKind::Instruction);
    assert_eq!(cursor_rule.doc_type, DocType::CursorRule);
    assert_eq!(cursor_rule.harness, "cursor");

    let agents = find(&first.entries, "/project/AGENTS.md");
    assert_eq!(agents.doc_type, DocType::Agents);
    assert_eq!(agents.harness, "agents");
    let claude = find(&first.entries, "/project/CLAUDE.md");
    assert_eq!(claude.doc_type, DocType::Claude);
    assert_eq!(claude.harness, "claude-code");
    assert_eq!(
        find(&first.entries, "/project/CLAUDE.local.md").doc_type,
        DocType::Claude
    );
    let scoped = find(&first.entries, "/project/.claude/CLAUDE.md");
    assert_eq!(scoped.harness, "claude-code");
    assert_eq!(scoped.label, ".claude/CLAUDE.md");
    let instructions = find(&first.entries, "/project/.github/review.instructions.md");
    assert_eq!(instructions.doc_type, DocType::Instructions);
    assert_eq!(instructions.harness, "github-copilot");
    assert_eq!(
        find(&first.entries, "/project/GEMINI.md").harness,
        "gemini-cli"
    );
    assert_eq!(
        find(&first.entries, "/project/QWEN.md").harness,
        "qwen-code"
    );
    assert!(
        first
            .entries
            .iter()
            .all(|entry| !normalized(&entry.path).ends_with("README.md"))
    );

    let skill = find(&first.entries, "/project/.claude/skills/fix-bug/SKILL.md");
    assert_eq!(skill.kind, ArtifactKind::SkillEntry);
    assert_eq!(skill.doc_type, DocType::Skill);
    assert_eq!(skill.origin, Origin::Workspace);
    assert_eq!(skill.harness, "claude-code");
    assert_eq!(skill.label, "fix-bug");
    assert_eq!(skill.skill_name.as_deref(), Some("fix-bug"));
    assert_eq!(skill.relative_path.as_deref(), Some("SKILL.md"));

    let guide = find(
        &first.entries,
        "/project/.claude/skills/fix-bug/references/guide.md",
    );
    assert_eq!(guide.kind, ArtifactKind::SkillFile);
    assert_eq!(guide.doc_type, DocType::Markdown);
    assert_eq!(guide.label, "references/guide.md");
    assert_eq!(guide.relative_path.as_deref(), Some("references/guide.md"));
    assert_eq!(guide.skill_name.as_deref(), Some("fix-bug"));
    assert_eq!(guide.origin, Origin::Workspace);
    assert_eq!(guide.harness, "claude-code");
    find(
        &first.entries,
        "/project/.claude/skills/fix-bug/references/nested/deep.md",
    );
    assert_eq!(
        find(
            &first.entries,
            "/project/.claude/skills/fix-bug/scripts/run.py"
        )
        .doc_type,
        DocType::Text
    );
    assert_eq!(
        find(
            &first.entries,
            "/project/.claude/skills/fix-bug/assets/diagram.txt"
        )
        .doc_type,
        DocType::Text
    );
    for excluded in [
        "logo.png",
        "archive.zip",
        "tool.exe",
        "binary.txt",
        "node_modules/noise.md",
    ] {
        assert!(
            first
                .entries
                .iter()
                .all(|entry| !normalized(&entry.path).ends_with(excluded)),
            "`{excluded}` must not enter the inventory"
        );
    }

    let user_claude = find(&first.entries, "/global/.claude/CLAUDE.md");
    assert_eq!(user_claude.origin, Origin::Global);
    assert_eq!(user_claude.harness, "claude-code");
    assert_eq!(user_claude.label, ".claude/CLAUDE.md");
    let user_codex = find(&first.entries, "/global/.codex/AGENTS.md");
    assert_eq!(user_codex.origin, Origin::Global);
    assert_eq!(user_codex.harness, "codex");

    let global_entry = find(
        &first.entries,
        "/global/.claude/skills/global-skill/SKILL.md",
    );
    assert_eq!(global_entry.origin, Origin::Global);
    assert_eq!(global_entry.kind, ArtifactKind::SkillEntry);
    let global_ref = find(
        &first.entries,
        "/global/.claude/skills/global-skill/references/notes.md",
    );
    assert_eq!(global_ref.origin, Origin::Global);
    assert_eq!(global_ref.skill_name.as_deref(), Some("global-skill"));

    let second = inventory::discover_with_cache(&roots, false, &mut cache);
    assert_eq!(first, second, "ordering and labels are deterministic");

    write(&global_skill.join("references/added.md"), "# Added\n");
    let refreshed = inventory::discover_with_cache(&roots, false, &mut cache);
    find(
        &refreshed.entries,
        "/global/.claude/skills/global-skill/references/added.md",
    );
}

#[test]
fn canonical_deduplication_preserves_aliases_for_instructions_and_skills() {
    let temp = tempfile::tempdir().expect("temp dir");
    let project = temp.path().join("project");
    write(&project.join(".claude/CLAUDE.md"), "rules\n");
    let skill = project.join(".claude/skills/shared");
    write_skill(&skill, "shared", "Shared skill.");
    write(&skill.join("references/ref.md"), "# Ref\n");

    // `.agents` is a junction/symlink to `.claude`, so every file under it is
    // reached once by path and once by alias — the layout the skill installer
    // produces.
    if !directory_alias(&project.join(".claude"), &project.join(".agents")) {
        eprintln!("skipping alias check: directory aliases are unavailable");
        return;
    }

    let roots = inventory::project_roots_for(&project);
    let mut cache = DiscoveryCache::default();
    let inventory = inventory::discover_with_cache(&roots, false, &mut cache);

    let instructions: Vec<&Artifact> = inventory
        .instructions()
        .filter(|entry| entry.label.ends_with("CLAUDE.md"))
        .collect();
    assert_eq!(instructions.len(), 1, "aliased instruction appears once");
    assert!(
        instructions[0]
            .aliases
            .iter()
            .any(|alias| normalized(alias).ends_with("/.agents/CLAUDE.md")
                || normalized(alias).ends_with("/.claude/CLAUDE.md")),
        "the other path is recorded: {:?}",
        instructions[0].aliases
    );

    let entries: Vec<&Artifact> = inventory
        .skill_entries()
        .filter(|entry| entry.label == "shared")
        .collect();
    assert_eq!(entries.len(), 1, "aliased skill appears once");
    let aliases: Vec<String> = entries[0].aliases.iter().map(|a| normalized(a)).collect();
    assert!(
        aliases
            .iter()
            .any(|alias| alias.ends_with("/shared/SKILL.md")),
        "the alias entrypoint is preserved: {aliases:?}"
    );
    assert!(
        aliases.iter().all(|alias| alias.ends_with("/SKILL.md")),
        "skill entry aliases name entrypoint files: {aliases:?}"
    );

    let files: Vec<&Artifact> = inventory
        .skill_files()
        .filter(|entry| entry.label == "references/ref.md")
        .collect();
    assert_eq!(files.len(), 1);
    let spellings: Vec<String> = std::iter::once(normalized(&files[0].path))
        .chain(files[0].aliases.iter().map(|alias| normalized(alias)))
        .collect();
    assert!(
        spellings
            .iter()
            .any(|path| path.ends_with("/.agents/skills/shared/references/ref.md")),
        "the alias spelling is preserved: {spellings:?}"
    );
    assert!(
        spellings
            .iter()
            .any(|path| path.ends_with("/.claude/skills/shared/references/ref.md")),
        "the canonical spelling is preserved: {spellings:?}"
    );
    assert!(
        files[0]
            .aliases
            .iter()
            .any(|alias| normalized(alias).ends_with("/shared/references/ref.md")),
        "supporting files keep their alias path: {:?}",
        files[0].aliases
    );
    assert_eq!(
        files[0].canonical_path,
        fs::canonicalize(skill.join("references/ref.md")).expect("canonical reference path")
    );
    let mut canonical_paths = HashSet::new();
    for artifact in &inventory.entries {
        assert!(
            canonical_paths.insert(artifact.canonical_path.clone()),
            "artifact canonical path appears twice: {}",
            normalized(&artifact.canonical_path)
        );
    }
}

#[test]
fn supporting_files_stay_confined_to_the_skill_root() {
    let temp = tempfile::tempdir().expect("temp dir");
    let project = temp.path().join("project");
    let skill = project.join(".claude/skills/confined");
    write_skill(&skill, "confined", "Confined skill.");
    write(&skill.join("references/inside.md"), "# Inside\n");
    let outside = temp.path().join("outside");
    write(&outside.join("secret.md"), "# Secret\n");

    let dir_linked = directory_alias(&outside, &skill.join("references/outside-dir"));
    let file_linked = file_alias(
        &outside.join("secret.md"),
        &skill.join("references/outside-file.md"),
    );
    let _loop_linked = directory_alias(&skill.join("references"), &skill.join("references/loop"));
    if !dir_linked && !file_linked {
        eprintln!("skipping symlink confinement check: links are unavailable");
        return;
    }

    let roots = inventory::project_roots_for(&project);
    let mut cache = DiscoveryCache::default();
    let inventory = inventory::discover_with_cache(&roots, false, &mut cache);
    let skill_root = fs::canonicalize(&skill).expect("canonical skill root");
    let files: Vec<&Artifact> = inventory.skill_files().collect();
    assert!(
        files
            .iter()
            .any(|entry| { normalized(&entry.path).ends_with("/references/inside.md") }),
        "the legitimate supporting file is discovered: {:?}",
        files
            .iter()
            .map(|entry| normalized(&entry.path))
            .collect::<Vec<_>>()
    );
    if dir_linked {
        assert!(
            files
                .iter()
                .all(|entry| !normalized(&entry.path).contains("outside-dir")),
            "an external directory link must not be traversed: {:?}",
            files
                .iter()
                .map(|entry| normalized(&entry.path))
                .collect::<Vec<_>>()
        );
    }
    if file_linked {
        assert!(
            files
                .iter()
                .all(|entry| !normalized(&entry.path).ends_with("outside-file.md")),
            "an external file link must not be listed: {:?}",
            files
                .iter()
                .map(|entry| normalized(&entry.path))
                .collect::<Vec<_>>()
        );
    }
    for file in files {
        let target = fs::canonicalize(&file.path).expect("supporting file target");
        assert!(
            target.starts_with(&skill_root),
            "supporting file escapes the skill root: {} -> {}",
            normalized(&file.path),
            normalized(&target)
        );
        assert!(
            !normalized(&target).ends_with("/secret.md"),
            "outside secret leaked into the inventory: {}",
            normalized(&target)
        );
    }
}

#[test]
fn noise_broken_links_and_unreadable_roots_fail_gracefully() {
    let temp = tempfile::tempdir().expect("temp dir");
    let project = temp.path().join("project");
    let skill = project.join(".claude/skills/real");
    write_skill(&skill, "real", "Real.");
    write(&skill.join("references/real.md"), "# Real\n");
    for noise in ["node_modules", ".git", "target"] {
        write(
            &project
                .join(".claude/skills")
                .join(noise)
                .join("hidden/SKILL.md"),
            "---\nname: hidden\ndescription: Hidden.\n---\n",
        );
        write(
            &skill.join("references").join(noise).join("noise.md"),
            "# noise\n",
        );
    }
    let link = skill.join("references/broken.md");
    if !broken_file_symlink(&link) {
        eprintln!("skipping broken symlink check: file symlinks are unavailable");
    }

    let mut roots = inventory::project_roots_for(&project);
    let not_a_directory = project.join("not-a-directory");
    write(&not_a_directory, "file\n");
    roots.instruction_project.push(RootSpec {
        path: not_a_directory,
        harness: "broken".to_owned(),
        harness_dir: "broken".to_owned(),
    });
    roots.instruction_global.push(RootSpec {
        path: temp.path().join("absent"), // also checks missing root
        harness: "absent".to_owned(),
        harness_dir: "absent".to_owned(),
    });

    let mut cache = DiscoveryCache::default();
    let inventory = inventory::discover_with_cache(&roots, false, &mut cache);
    let entries: Vec<String> = inventory
        .entries
        .iter()
        .map(|entry| normalized(&entry.path))
        .collect();
    assert!(entries.iter().any(|path| path.ends_with("/real/SKILL.md")));
    assert!(
        entries
            .iter()
            .any(|path| path.ends_with("/real/references/real.md"))
    );
    assert!(
        entries
            .iter()
            .all(|path| !path.contains("hidden") && !path.contains("noise.md")),
        "noise directories must not leak entries: {entries:?}"
    );
    assert!(entries.iter().all(|path| !path.ends_with("broken.md")));
}

#[test]
fn workspace_instruction_discovery_remains_hermetic() {
    let temp = tempfile::tempdir().expect("temp dir");
    let project = temp.path().join("project");
    write(&project.join(".cursorrules"), "rules\n");
    write_skill(&project.join(".claude/skills/fix-bug"), "fix-bug", "Local.");

    assert!(
        instruction::discover(&project)
            .iter()
            .all(|item| item.origin == Origin::Workspace)
    );
    let inventory = inventory::discover(&project, false);
    assert!(
        inventory
            .entries
            .iter()
            .all(|entry| entry.origin == Origin::Workspace)
    );
    let mut roots = inventory::project_roots_for(&project);
    roots.skill_global = vec![RootSpec {
        path: temp.path().join("absent-global/skills"),
        harness: "claude-code".to_owned(),
        harness_dir: String::new(),
    }];
    let mut cache = DiscoveryCache::default();
    let custom: InventoryRoots = roots;
    let inventory = inventory::discover_with_cache(&custom, false, &mut cache);
    assert!(
        inventory
            .entries
            .iter()
            .any(|entry| entry.label == "fix-bug")
    );
}
