use std::path::PathBuf;
use std::time::Duration;

use nsh_engine::{EngineConfig, Points};
use nsh_testing::Headless;

use super::*;
use crate::ui::context::copy::diagnostic_message;

#[component]
fn NamedActionHarness() -> impl IntoElement {
    let presses = signal(0u32);
    view()
        .flex_col()
        .child(prims::action(
            "harness-open",
            "Open",
            prims::ActionTone::Quiet,
            prims::ActionOptions {
                name: Some(SharedString::from("Open plan.md").into_reactive()),
                ..Default::default()
            },
            move || presses.update(|n| *n += 1),
        ))
        .child(text(move || format!("{} presses", presses.get())))
}

#[test]
fn a_named_actions_test_id_is_on_the_button_itself() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        NamedActionHarness,
    >()))
    .expect("start the harness");
    app.wait_for("text:0 presses").expect("the harness");
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("harness-open"))
        .expect("the action")
        .id;
    for selector in ["id:harness-open", "role:button[Open plan.md]"] {
        assert_eq!(
            app.screen().press_target(selector).expect("selector"),
            Some(node),
            "`{selector}` is the control carrying the id"
        );
    }
    app.press("id:harness-open").expect("press the action");
    app.wait_for("text:1 presses").expect("the press heard");
}

struct Fixture {
    root: PathBuf,
    _root: tempfile::TempDir,
    _codex_home: tempfile::TempDir,
    _serial: crate::test_env::EnvLock,
}

impl Fixture {
    fn new() -> Self {
        let serial = crate::test_env::lock();
        let root = tempfile::tempdir().expect("fixture");
        let root_path = mt_core::workspace::long_path(root.path());
        std::fs::create_dir_all(root_path.join("docs")).expect("docs");
        std::fs::create_dir_all(root_path.join(".git")).expect("root marker");
        std::fs::create_dir_all(root_path.join(".cursor/rules")).expect("cursor rules");
        std::fs::create_dir_all(root_path.join(".claude/skills/fix-bug")).expect("skill dir");
        std::fs::write(root_path.join("AGENTS.md"), "Project rules.\n")
            .expect("project instructions");
        std::fs::write(root_path.join("docs/AGENTS.md"), "Docs rules.\n")
            .expect("nested instructions");
        std::fs::write(root_path.join("docs/plan.md"), "# Plan\n").expect("document");
        std::fs::write(root_path.join("CLAUDE.md"), "Claude rules.\n")
            .expect("claude instructions");
        std::fs::write(root_path.join(".cursor/rules/style.mdc"), "Be terse.\n")
            .expect("cursor rule");
        std::fs::write(
            root_path.join(".claude/skills/fix-bug/SKILL.md"),
            "---\nname: fix-bug\ndescription: Fix one bug.\n---\n\nDo it.\n",
        )
        .expect("skill");
        let codex_home = tempfile::tempdir().expect("codex home");
        std::fs::write(codex_home.path().join("AGENTS.md"), "Global rules.\n")
            .expect("global instructions");
        crate::test_env::set_var("MT_CONTEXT_FIXTURE", &root_path);
        crate::test_env::set_var("CODEX_HOME", codex_home.path());
        Self {
            root: root_path,
            _root: root,
            _codex_home: codex_home,
            _serial: serial,
        }
    }
}

#[component]
fn ContextProbe() -> impl IntoElement {
    let state = AppState::new();
    let root = PathBuf::from(std::env::var_os("MT_CONTEXT_FIXTURE").expect("fixture root"));
    state.root.set(Some(root.clone()));
    state.open_file(root.join("docs").join("plan.md"));
    state.toggle_context();
    view().flex_col().child(crate::ui::shell::shell(
        state,
        Language::English,
        crate::ui::tokens::Layout::Wide,
    ))
}

#[component]
fn FieldProbe() -> impl IntoElement {
    let state = AppState::new();
    let root = PathBuf::from(std::env::var_os("MT_CONTEXT_FIXTURE").expect("fixture root"));
    state.root.set(Some(root.clone()));
    state.open_file(root.join("docs").join("plan.md"));
    state.toggle_context();
    let field_state = state.clone();
    let open_state = state.context_open;
    let selected = state.context_selected;
    let tabs = state.tabs;
    view()
        .flex_col()
        .child(when(
            move || open_state.get(),
            move || crate::ui::context::field(field_state.clone(), Language::English),
        ))
        .child(text(move || format!("selected:{}", selected.get().len())))
        .child(text(move || format!("tabs:{}", tabs.get().len())))
}

#[test]
fn renders_the_applied_chain_and_the_inventory() {
    let _fixture = Fixture::new();
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<ContextProbe>(),
    ))
    .expect("start the app");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("wide viewport");
    app.wait_for("id:context-field").expect("the context field");
    app.wait_for("id:context-include-2")
        .expect("the three applied sources");

    let shown = app.screen().texts().join("\n");
    let at = |needle: &str| {
        shown
            .find(needle)
            .unwrap_or_else(|| panic!("`{needle}` missing:\n{shown}"))
    };
    assert!(
        shown.contains("Applies to this file, in this order"),
        "{shown}"
    );
    assert!(shown.contains("Later overrides earlier"), "{shown}");
    assert!(shown.contains("Applies to every project"), "{shown}");
    assert!(
        shown.contains("Applies from the repository root"),
        "{shown}"
    );
    assert!(shown.contains("Applies under docs/"), "{shown}");
    assert_eq!(
        app.screen()
            .span_style("text:12 B")
            .expect("the nested source's byte count")
            .font_family
            .expect("byte count font")
            .name()
            .as_ref(),
        tokens::FONT_SOURCE
    );
    assert_eq!(
        app.screen()
            .span_style("text:Applies under docs/ · 12 B")
            .expect("the nested source's detail line")
            .font_family
            .expect("detail line font")
            .name()
            .as_ref(),
        tokens::FONT_UI
    );
    assert!(shown.contains("Include in review"), "{shown}");
    assert!(shown.contains("Not applied by Codex"), "{shown}");
    assert!(shown.contains("CLAUDE.md"), "{shown}");
    assert!(shown.contains(".cursor/rules/style.mdc"), "{shown}");
    assert!(shown.contains("fix-bug"), "{shown}");
    assert!(at("Applies to every project") < at("Applies from the repository root"));
    assert!(at("Applies from the repository root") < at("Applies under docs/"));
    assert!(at("Applies under docs/") < at("Not applied by Codex"));
    assert!(at("Not applied by Codex") < at("fix-bug"));
    assert_eq!(app.screen().count("id:context-include-2").unwrap(), 1);
    assert!(
        !shown.contains("Assumption: This profile freezes inspected source semantics"),
        "assumptions start collapsed:\n{shown}"
    );
    app.press("id:context-profile-details")
        .expect("open the profile rules and assumptions");
    app.wait_for("text:/^Assumption: This profile freezes inspected source semantics/")
        .expect("the assumptions are inspectable");
    assert!(!shown.contains("Project rules."), "{shown}");

    let nodes = app.screen().layout_nodes();
    let bounds = |id: &str| {
        nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .map(|node| node.bounds)
            .unwrap_or_else(|| panic!("`{id}` on screen"))
    };
    let field_box = bounds("context-field");
    assert!(field_box.size.height.0 > 600.0, "{field_box:?}");
    assert!(field_box.size.width.0 > 300.0, "{field_box:?}");
    let first_row = bounds("context-include-0");
    let actions = bounds("context-close");
    let _review = bounds("context-review");
    assert!(
        field_box.origin.y.0 + field_box.size.height.0 <= 900.0,
        "{field_box:?}"
    );
    assert!(first_row.origin.y.0 > field_box.origin.y.0, "{first_row:?}");
    assert!(
        first_row.origin.y.0 + first_row.size.height.0 < actions.origin.y.0,
        "the rows above the actions: {first_row:?} {actions:?}"
    );
    assert!(
        actions.origin.y.0 > 700.0,
        "the actions at the field's foot: {actions:?}"
    );
}

#[test]
fn toggles_refreshes_opens_and_closes() {
    let fixture = Fixture::new();
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<FieldProbe>()))
        .expect("start the app");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("wide viewport");
    app.wait_for("id:context-include-2")
        .expect("the three applied sources");

    app.press("text:Include in review >> nth=2")
        .expect("include the nested source");
    app.wait_for("text:selected:1")
        .expect("the selection recorded");

    std::fs::write(
        fixture.root.join("AGENTS.md"),
        "Project rules.\nMore rules.\n",
    )
    .expect("the root instructions change");
    app.press("label:Refresh").expect("refresh the chain");
    app.wait_for("text:Applies from the repository root · 27 B")
        .expect("the refreshed chain resolved the new bytes");
    assert!(
        app.shows("selected:1"),
        "the inclusion survives a Refresh: {:?}",
        app.screen().texts()
    );

    app.press("text:docs/AGENTS.md")
        .expect("open the nested source's text");
    app.wait_for("text:Docs rules.")
        .expect("the source's own text");
    assert!(
        app.shows("selected:1"),
        "reading the text keeps the selection"
    );

    app.press("text:Include in review >> nth=2")
        .expect("exclude the nested source");
    app.wait_for("text:selected:0")
        .expect("the selection cleared");
    assert!(app.shows("Docs rules."), "the text stays open");

    std::fs::write(fixture.root.join("docs/AGENTS.override.md"), "Override.\n")
        .expect("override instructions");
    app.press("label:Refresh").expect("refresh the chain");
    app.wait_for("text:docs/AGENTS.override.md")
        .expect("the refreshed chain");
    assert!(
        !app.shows("Override."),
        "a re-resolved chain opens no text unasked"
    );
    assert!(
        !app.shows("Docs rules."),
        "the file that left the chain takes its text with it"
    );

    app.press("text:docs/AGENTS.override.md")
        .expect("open the override's text");
    app.wait_for("text:Override.").expect("the override's text");
    app.press("text:docs/AGENTS.override.md")
        .expect("close the override's text");
    app.wait_for_gone("text:Override.", Duration::from_secs(5))
        .expect("the override's text closed");
    app.press("text:docs/AGENTS.override.md")
        .expect("open the override's text again");
    app.wait_for("text:Override.")
        .expect("the override's text again");
    app.press("label:Open docs/AGENTS.override.md")
        .expect("open the override as a document");
    app.wait_for("text:tabs:2").expect("the source opened");

    app.press("label:Close").expect("close the context");
    app.wait_for_gone("id:context-field", Duration::from_secs(5))
        .expect("the field closed");
}

#[test]
fn resolver_diagnostics_are_localized_templates() {
    let duplicate =
        mt_core::diagnostic::Diagnostic::info("context.duplicate-source", "a.md duplicates b.md");
    assert_eq!(
        diagnostic_message(&duplicate, Language::English),
        "a.md duplicates b.md"
    );
    assert_eq!(
        diagnostic_message(&duplicate, Language::Chinese),
        "a.md 与 b.md 内容重复"
    );
    let read = mt_core::diagnostic::Diagnostic::error(
        "context.project-read",
        "C:/x/AGENTS.md: access denied",
    );
    assert_eq!(
        diagnostic_message(&read, Language::Chinese),
        "无法读取 C:/x/AGENTS.md：access denied"
    );
    let scope = mt_core::diagnostic::Diagnostic::warning(
        "context.unsupported-scope",
        "C:/x/AGENTS.md: scope-like text does not alter Codex discovery applicability",
    );
    assert_eq!(
        diagnostic_message(&scope, Language::Chinese),
        "C:/x/AGENTS.md：类似作用域的文本不会改变 Codex 的发现适用范围。"
    );
    let unknown =
        mt_core::diagnostic::Diagnostic::error("context.future-code", "Some new English detail.");
    assert_eq!(
        diagnostic_message(&unknown, Language::Chinese),
        "无法解析此指令来源。请检查项目指令文件后重试。"
    );
    assert_eq!(
        diagnostic_message(&unknown, Language::English),
        "Some new English detail."
    );

    let remote = mt_core::diagnostic::Diagnostic::error(
        "context.unsupported-remote",
        "Remote context paths are not supported.",
    );
    let remote_path = mt_core::diagnostic::Diagnostic::error(
        "context.unsupported-remote",
        "C:/x/AGENTS.md: Remote context paths are not supported.",
    );
    for message in [
        diagnostic_message(&remote, Language::Chinese),
        diagnostic_message(&remote_path, Language::Chinese),
    ] {
        assert!(
            !message.contains("Remote"),
            "the resolver's English is not spliced: {message}"
        );
    }
    let changed_shape = mt_core::diagnostic::Diagnostic::error(
        "context.project-read",
        "the resolver changed shape",
    );
    assert!(
        !diagnostic_message(&changed_shape, Language::Chinese)
            .contains("the resolver changed shape"),
        "an unparsed fallback does not splice the raw message"
    );
}

#[component]
fn NoDocumentFieldProbe() -> impl IntoElement {
    let state = AppState::new();
    let root = PathBuf::from(std::env::var_os("MT_CONTEXT_FIXTURE").expect("fixture root"));
    state.open_folder(root);
    state.toggle_context();
    let field_state = state.clone();
    let open_state = state.context_open;
    view().flex_col().child(when(
        move || open_state.get(),
        move || crate::ui::context::field(field_state.clone(), Language::English),
    ))
}

#[test]
fn review_is_disabled_with_no_document_open() {
    let _fixture = Fixture::new();
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        NoDocumentFieldProbe,
    >()))
    .expect("start");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("wide viewport");
    app.wait_for("id:context-review")
        .expect("the review action");
    assert!(
        app.press("id:context-review").is_err(),
        "a disabled Review cannot be pressed"
    );
}

#[component]
fn WaitingFieldProbe() -> impl IntoElement {
    let state = AppState::new();
    let root = PathBuf::from(std::env::var_os("MT_CONTEXT_FIXTURE").expect("fixture root"));
    state.root.set(Some(root.clone()));
    state.open_file(root.join("docs").join("plan.md"));
    state.toggle_context();
    let armed = state.clone();
    effect(move || {
        if armed.context_resolved.get().is_none() {
            return;
        }
        if armed.context_selected.get().is_empty() {
            armed.context_selected.set(vec![2]);
            return;
        }
        let active = armed.active.get_untracked().expect("a document");
        armed.arm_request_for_test(crate::state::RequestKind::Review, active + 1);
        armed.review_with_context();
    });
    let field_state = state.clone();
    let open_state = state.context_open;
    view().flex_col().child(when(
        move || open_state.get(),
        move || crate::ui::context::field(field_state.clone(), Language::English),
    ))
}

#[test]
fn a_review_elsewhere_disables_review_with_context_and_keeps_the_panel() {
    let _fixture = Fixture::new();
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        WaitingFieldProbe,
    >()))
    .expect("start");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("wide viewport");
    app.wait_for("id:context-review >> text:Review with selected context")
        .expect("the context-backed action");
    assert!(
        app.screen()
            .accessibility_state("id:context-review")
            .expect("the action's state")
            .disabled,
        "Review with context waits"
    );
    app.wait_for("id:context-review-wait >> text:Waiting for Review on another document.")
        .expect("the reason is visible");
    assert!(
        app.press("id:context-review").is_err(),
        "a waiting Review with context cannot be pressed"
    );
    assert_eq!(
        app.screen().matches("id:consent-card"),
        Ok(false),
        "no consent card opened under the wait: {:?}",
        app.screen().texts()
    );
}

#[component]
fn NarrowWaitingFieldProbe() -> impl IntoElement {
    let state = AppState::new();
    let root = PathBuf::from(std::env::var_os("MT_CONTEXT_FIXTURE").expect("fixture root"));
    state.root.set(Some(root.clone()));
    state.open_file(root.join("docs").join("plan.md"));
    state.toggle_context();
    let armed = state.clone();
    effect(move || {
        if armed.context_resolved.get().is_none() || armed.active.get().is_none() {
            return;
        }
        if armed.context_selected.get().is_empty() {
            armed.context_selected.set(vec![2]);
            return;
        }
        let active = armed.active.get_untracked().expect("a document");
        armed.arm_request_for_test(crate::state::RequestKind::Review, active + 1);
        armed.review_with_context();
    });
    let field_state = state.clone();
    let open_state = state.context_open;
    view().flex_col().child(view().w(px(388.0)).child(when(
        move || open_state.get(),
        move || crate::ui::context::field(field_state.clone(), Language::English),
    )))
}

#[test]
fn the_waiting_footer_keeps_close_inside_the_narrow_field() {
    let _fixture = Fixture::new();
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        NarrowWaitingFieldProbe,
    >()))
    .expect("start");
    app.set_viewport(nsh_core::Size::new(Points(1000.0), Points(800.0)))
        .expect("the narrow field's width");
    app.wait_for("id:context-review-wait")
        .expect("the wait hint widens the footer");
    app.wait_for("id:context-close").expect("Close");
    app.settle();

    let nodes = app.screen().layout_nodes();
    let bounds = |id: &str| {
        nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .map(|node| node.bounds)
            .unwrap_or_else(|| panic!("`{id}` on screen"))
    };
    let field = bounds("context-field");
    let close = bounds("context-close");
    assert!(
        close.origin.x.0 + close.size.width.0 <= field.origin.x.0 + field.size.width.0 + 0.5,
        "Close leaves the field at the narrow width: field={field:?} close={close:?}"
    );
    app.press("id:context-close")
        .expect("Close is pressable inside the field");
    app.wait_for_gone("id:context-close", Duration::from_secs(5))
        .expect("Close closed the field");
}
