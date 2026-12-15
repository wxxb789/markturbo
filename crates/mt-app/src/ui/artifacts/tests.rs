//! Headless proofs for the artifact sidebar section, the file switcher rows,
//! and ticket-guarded workspace discovery.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use mt_core::agent_artifacts::{RootSpec, inventory::InventoryRoots};
use nsh_core::Points;
use nsh_core::prelude::*;
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, LayoutNode};

use crate::{
    state::AppState,
    test_env::EnvLock,
    ui::{notices, shell::shell_root, tokens},
};

fn write(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("fixture directory");
    }
    std::fs::write(path, body).expect("fixture file");
}

/// Match the long, forward-slash spelling the app registers for workspace
/// paths, including Windows 8.3 short names such as `RUNNER~1`.
fn trace_path(path: &Path) -> String {
    mt_core::workspace::long_path(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn write_skill(dir: &Path, name: &str, body: &str) {
    write(
        &dir.join("SKILL.md"),
        &format!("---\nname: {name}\ndescription: Fixture skill.\n---\n\n{body}\n"),
    );
}

struct Fixture {
    _root: tempfile::TempDir,
    _global: tempfile::TempDir,
    _serial: EnvLock,
}

impl Fixture {
    fn new() -> Self {
        let serial = crate::test_env::lock();
        let root = tempfile::tempdir().expect("project fixture");
        let global = tempfile::tempdir().expect("global fixture");
        let root_path = root.path().to_path_buf();
        let global_path = global.path().to_path_buf();

        write(
            &root_path.join("AGENTS.md"),
            "# Project agents\n\nProject rules.\n",
        );
        write(&root_path.join(".cursorrules"), "Cursor root rules.\n");
        write(&root_path.join(".cursor/rules/style.mdc"), "Style rules.\n");
        write(&root_path.join("docs/notes.md"), "# Notes\n");

        let skill = root_path.join(".claude/skills/review-helper");
        write_skill(&skill, "review-helper", "Review helper skill.");
        write(
            &skill.join("references/guide.md"),
            "# Guide\n\nProject skill guide.\n",
        );
        write(&skill.join("scripts/check.sh"), "#!/bin/sh\necho check\n");
        write(&skill.join("assets/notes.txt"), "Asset notes.\n");
        write(&skill.join("assets/logo.png"), "not really a png");
        write(&skill.join("assets/archive.zip"), "PK\x03\x04");
        write(
            &skill.join("references/node_modules/hidden.md"),
            "Hidden.\n",
        );
        let binary = skill.join("assets/binary.txt");
        std::fs::write(&binary, b"text\0binary").expect("binary fixture");

        write(
            &global_path.join(".claude/CLAUDE.md"),
            "User claude rules.\n",
        );
        let global_skill = global_path.join(".claude/skills/global-skill");
        write_skill(&global_skill, "global-skill", "Global skill.");
        write(
            &global_skill.join("references/global-ref.md"),
            "# Global\n\nGlobal reference.\n",
        );

        crate::test_env::set_var("MT_ARTIFACT_ROOT", &root_path);
        crate::test_env::set_var("MT_ARTIFACT_GLOBAL", &global_path);
        Self {
            _root: root,
            _global: global,
            _serial: serial,
        }
    }
}

fn fixture_paths() -> (PathBuf, PathBuf) {
    let root =
        PathBuf::from(std::env::var_os("MT_ARTIFACT_ROOT").expect("the artifact fixture root"));
    let global =
        PathBuf::from(std::env::var_os("MT_ARTIFACT_GLOBAL").expect("the artifact fixture global"));
    (root, global)
}

fn apply_fixture_roots(state: &AppState, global: &Path) {
    let roots = InventoryRoots {
        instruction_global: vec![RootSpec {
            path: global.join(".claude"),
            harness: "claude-code".to_owned(),
            harness_dir: ".claude".to_owned(),
        }],
        skill_global: vec![RootSpec {
            path: global.join(".claude/skills"),
            harness: "claude-code".to_owned(),
            harness_dir: String::new(),
        }],
        ..InventoryRoots::default()
    };
    state.set_artifact_global_roots(roots);
}

#[component]
fn ArtifactProbe() -> impl IntoElement {
    let state = AppState::new();
    let (root, global) = fixture_paths();
    apply_fixture_roots(&state, &global);
    state.open_folder(root);
    let active = state.clone();
    let tabs = state.clone();
    let entries_state = state.clone();
    let language_state = state.clone();
    let presence = notices::StatusPresence::new(state.clone());
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(
            text(move || format!("entries:{}", entries_state.entries.with(Vec::len)))
                .test_id("artifact-entries"),
        )
        .child(
            view()
                .test_id("artifact-chinese")
                .w(px(8.0))
                .h(px(8.0))
                .on_press(move |_: &PressEvent| {
                    language_state.settings.update(|settings| {
                        settings.language = mt_core::settings::Language::Chinese
                    });
                }),
        )
        .child(
            text(move || {
                let name = active
                    .active_tab()
                    .and_then(|tab| {
                        tab.path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .map(str::to_owned)
                    })
                    .unwrap_or_else(|| "none".to_owned());
                format!("active-name:{name}")
            })
            .test_id("artifact-active"),
        )
        .child(
            text(move || format!("tab-count:{}", tabs.tabs.with(Vec::len)))
                .test_id("artifact-tabs"),
        )
        .child(shell_root(state.clone(), presence))
}

fn artifact_app() -> Headless {
    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<ArtifactProbe>().tokens(tokens::theme()));
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(config).expect("start the artifact probe");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("wide viewport");
    app.wait_for("id:sidebar-artifacts")
        .expect("the artifact sidebar section");
    app.wait_until(
        "the project and user artifact rows",
        Duration::from_secs(20),
        |screen| {
            screen
                .layout_nodes()
                .iter()
                .filter(|node| node.test_id.as_deref() == Some("artifact-origin"))
                .count()
                >= 2
        },
    )
    .expect("both origins are listed");
    app
}

fn descendant_texts(nodes: &[LayoutNode], root_id: nsh_core::NodeId) -> Vec<String> {
    nodes
        .iter()
        .filter(|node| !node.hidden && is_descendant(nodes, node.id, root_id))
        .filter_map(|node| node.text.as_ref().map(|text| text.text.text.to_string()))
        .collect()
}

fn is_descendant(
    nodes: &[LayoutNode],
    mut id: nsh_core::NodeId,
    ancestor: nsh_core::NodeId,
) -> bool {
    while let Some(node) = nodes.iter().find(|node| node.id == id) {
        if node.id == ancestor {
            return true;
        }
        if node.parent == id {
            return false;
        }
        id = node.parent;
    }
    false
}

fn artifact_section_texts(app: &Headless) -> Vec<String> {
    let nodes = app.screen().layout_nodes();
    let Some(section) = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some("sidebar-artifacts"))
    else {
        return Vec::new();
    };
    descendant_texts(&nodes, section.id)
}

fn palette_texts(app: &Headless) -> Vec<String> {
    let nodes = app.screen().layout_nodes();
    let Some(palette) = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some("palette"))
    else {
        return Vec::new();
    };
    descendant_texts(&nodes, palette.id)
}

fn has_text(texts: &[String], needle: &str) -> bool {
    texts.iter().any(|text| text.contains(needle))
}

fn pump_until(app: &mut Headless, what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        app.catch_up();
        if done() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: {:?}",
            app.screen().texts()
        );
        app.next_change(Duration::from_millis(25))
            .expect("pump the async work");
    }
}

#[test]
fn sidebar_lists_project_and_user_artifacts_and_expands_skills() {
    let _fixture = Fixture::new();
    let mut app = artifact_app();
    app.wait_for("label:Open review-helper (Project · claude-code)")
        .expect("the project skill row");
    let texts = artifact_section_texts(&app);
    for expected in [
        "Project",
        "User",
        "AGENTS.md",
        "Project · agents",
        ".cursorrules",
        "Project · cursor",
        "claude-code",
        "SKILL.md · Project · claude-code",
        "review-helper",
        "global-skill",
        "SKILL.md · User · claude-code",
    ] {
        assert!(
            has_text(&texts, expected),
            "sidebar artifact section lacks `{expected}`: {texts:?}"
        );
    }
    assert!(
        !has_text(&texts, "references/guide.md"),
        "skill supporting files start collapsed: {texts:?}"
    );

    app.press("label:Expand skill review-helper")
        .expect("expand the project skill");
    app.wait_for("label:Open references/guide.md (Project · claude-code)")
        .expect("the supporting reference row");
    let texts = artifact_section_texts(&app);
    for expected in [
        "references/guide.md",
        "scripts/check.sh",
        "assets/notes.txt",
        "review-helper · Project · claude-code",
    ] {
        assert!(
            has_text(&texts, expected),
            "expanded skill lacks `{expected}`: {texts:?}"
        );
    }
    for excluded in ["logo.png", "archive.zip", "binary.txt", "hidden.md"] {
        assert!(
            !has_text(&texts, excluded),
            "`{excluded}` is not an admitted supporting document: {texts:?}"
        );
    }

    app.press("label:Open references/guide.md (Project · claude-code)")
        .expect("open the supporting reference");
    app.wait_for("text:active-name:guide.md")
        .expect("the supporting file opens in a tab");
    app.wait_for("id:source-editor >> text:Project skill guide.")
        .expect("the opened file's content is mounted");
}

#[test]
fn switcher_filters_artifacts_opens_files_and_focuses_existing_tabs() {
    let _fixture = Fixture::new();
    let mut app = artifact_app();
    app.wait_until(
        "the workspace tree entries",
        Duration::from_secs(10),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|text| text.starts_with("entries:") && *text != "entries:0")
        },
    )
    .expect("the workspace tree loaded");
    app.press_key("mod+p").expect("open the file switcher");
    app.wait_for("id:palette-input").expect("the palette");
    app.wait_until(
        "artifact rows in the switcher",
        Duration::from_secs(10),
        |screen| {
            let texts = screen.texts();
            texts.contains(&"SKILL.md · Project · claude-code")
                && texts.contains(&"references/guide.md")
        },
    )
    .expect("artifact rows lead the switcher");
    let texts = palette_texts(&app);
    assert!(
        has_text(&texts, "AGENTS.md") && has_text(&texts, "Project · agents"),
        "project instructions carry origin and harness: {texts:?}"
    );
    assert_eq!(
        texts
            .iter()
            .filter(|text| text.as_str() == "AGENTS.md")
            .count(),
        1,
        "the instruction appears once despite its workspace tree entry: {texts:?}"
    );
    assert!(
        has_text(&texts, ".claude/CLAUDE.md") && has_text(&texts, "User · claude-code"),
        "user instructions carry origin and harness: {texts:?}"
    );

    app.type_text("id:palette-input", "global-ref")
        .expect("filter the switcher");
    app.wait_for("id:palette-rows >> text:references/global-ref.md")
        .expect("the filtered supporting file");
    let filtered = palette_texts(&app);
    assert!(
        !has_text(&filtered, "AGENTS.md") && has_text(&filtered, "global-skill"),
        "filter narrows rows deterministically: {filtered:?}"
    );
    app.press_key("enter")
        .expect("open the filtered file from the keyboard");
    app.wait_for_gone("id:palette", Duration::from_secs(5))
        .expect("the palette closes after opening");
    app.wait_for("text:active-name:global-ref.md")
        .expect("the exact file opens in a tab");
    app.wait_for("text:tab-count:1").expect("one tab opens");

    app.press_key("mod+p").expect("reopen the switcher");
    app.wait_for("id:palette-input").expect("the palette again");
    app.type_text("id:palette-input", "global-ref")
        .expect("filter for the open file");
    app.wait_for("id:palette-rows >> text:references/global-ref.md")
        .expect("the existing file row");
    app.press("id:palette-rows >> text:references/global-ref.md")
        .expect("activate the existing file");
    app.wait_for_gone("id:palette", Duration::from_secs(5))
        .expect("the palette closes");
    app.wait_for("text:tab-count:1")
        .expect("the existing tab is focused instead of duplicated");

    app.press_key("mod+p")
        .expect("open the switcher for a project file");
    app.wait_for("id:palette-input").expect("the palette");
    app.type_text("id:palette-input", "AGENTS.md")
        .expect("filter project instructions");
    app.wait_for("id:palette-rows >> text:AGENTS.md")
        .expect("the AGENTS instruction row");
    app.press("id:palette-rows >> text:AGENTS.md")
        .expect("open the project instruction");
    app.wait_for("text:active-name:AGENTS.md")
        .expect("the instruction opens in the active tab");
}

#[test]
fn switcher_uses_the_active_language_for_artifact_origin_details() {
    let _fixture = Fixture::new();
    let mut app = artifact_app();
    app.press("id:artifact-chinese")
        .expect("switch the UI to Chinese");
    app.settle();
    app.press_key("mod+p").expect("open the file switcher");
    app.wait_for("id:palette-input").expect("the palette");
    app.wait_until(
        "localized artifact rows",
        Duration::from_secs(10),
        |screen| {
            let texts = screen.texts();
            texts.contains(&"SKILL.md · 项目 · claude-code")
                && texts.contains(&"项目 · agents")
                && texts.contains(&"用户 · claude-code")
        },
    )
    .expect("the switcher localizes artifact details");
    let texts = palette_texts(&app);
    assert!(
        !has_text(&texts, "Project · claude-code") && !has_text(&texts, "User · claude-code"),
        "no English-only origin detail remains in Chinese: {texts:?}"
    );

    app.type_text("id:palette-input", "用户")
        .expect("filter by the localized origin detail");
    app.wait_for("id:palette-rows >> text:.claude/CLAUDE.md")
        .expect("the user instruction matches its localized detail");
    let filtered = palette_texts(&app);
    assert!(
        has_text(&filtered, "用户 · claude-code")
            && !has_text(&filtered, "SKILL.md · 项目 · claude-code"),
        "the localized detail filters deterministically: {filtered:?}"
    );
}

#[component]
fn SupersedeProbe() -> impl IntoElement {
    let state = AppState::new();
    let first = PathBuf::from(std::env::var_os("MT_ARTIFACT_FIRST").expect("first root"));
    let second = PathBuf::from(std::env::var_os("MT_ARTIFACT_SECOND").expect("second root"));
    state.open_folder(first);
    let open_state = state.clone();
    let trace_state = state.clone();
    let presence = notices::StatusPresence::new(state.clone());
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(
            view()
                .test_id("open-second")
                .w(px(12.0))
                .h(px(12.0))
                .on_press(move |_: &PressEvent| open_state.open_folder(second.clone())),
        )
        .child(
            text(move || {
                let entries = trace_state.artifacts.get();
                let paths: Vec<String> = entries
                    .iter()
                    .map(|artifact| trace_path(&artifact.path))
                    .collect();
                format!("artifact-paths:{}", paths.join("|"))
            })
            .test_id("artifact-trace"),
        )
        .child(shell_root(state.clone(), presence))
}

#[test]
fn superseded_workspace_artifact_scan_never_overwrites_the_newer_workspace() {
    let _serial = crate::test_env::lock();
    let temp = tempfile::tempdir().expect("supersede fixture");
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    write(&first.join("AGENTS.md"), "# First workspace\n\nFirst.\n");
    write(&first.join(".cursorrules"), "First cursor.\n");
    write(&second.join("AGENTS.md"), "# Second workspace\n\nSecond.\n");
    write(&second.join(".cursorrules"), "Second cursor.\n");
    let release = temp.path().join("release-artifact-gate");
    crate::test_vault::gate_artifact_scan(&first, &release);
    crate::test_env::set_var("MT_ARTIFACT_FIRST", &first);
    crate::test_env::set_var("MT_ARTIFACT_SECOND", &second);

    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<SupersedeProbe>().tokens(tokens::theme()));
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(config).expect("start the supersede probe");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("viewport");

    pump_until(&mut app, "the stale scan reaches its gate", || {
        crate::test_vault::artifact_gate_started(&first) > 0
    });
    app.press("id:open-second")
        .expect("open the newer workspace");
    let second_marker = trace_path(&second.join("AGENTS.md"));
    app.wait_until(
        "the newer workspace publishes its artifacts",
        Duration::from_secs(15),
        |screen| {
            screen.texts().iter().any(|text| {
                text.contains("artifact-paths:") && text.contains(second_marker.as_str())
            })
        },
    )
    .expect("the newer workspace publishes its artifacts");
    std::fs::write(&release, "go").expect("release the stale scan");
    pump_until(&mut app, "the superseded scan returns and drops", || {
        crate::test_vault::artifact_scan_dropped(&first)
    });
    let trace = app
        .screen()
        .texts()
        .into_iter()
        .find(|text| text.contains("artifact-paths:"))
        .expect("the artifact trace");
    let first_marker = trace_path(&first.join("AGENTS.md"));
    assert!(
        !trace.contains(first_marker.as_str()),
        "the stale scan must not write over the newer workspace: {trace}"
    );
    assert!(
        trace.contains(second_marker.as_str()),
        "the newer workspace remains the published inventory: {trace}"
    );
}
