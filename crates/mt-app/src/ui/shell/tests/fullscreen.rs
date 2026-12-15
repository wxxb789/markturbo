//! Headless proofs for distraction-free full-screen reading: chrome hiding,
//! centered reading measure, pane/sidebar restore, editor retention, Escape
//! precedence, banners, accessible controls, and reduced motion.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use nsh_core::{MountItem, animation::AnimationProp};
use nsh_testing::Headless;

use super::*;

type BindingLog = Arc<Mutex<Vec<(nsh_core::NodeId, Vec<AnimationProp>)>>>;

fn fullscreen_path() -> PathBuf {
    probe_file("shell-fullscreen", "reading.md", || {
        let mut text = String::from("# Reading fixture\n\n");
        for index in 0..300 {
            text.push_str(&format!("line {index}\n"));
        }
        text.push_str("\nReading paragraph.\n");
        text
    })
}

#[component]
fn FullscreenProbe() -> impl IntoElement {
    let state = AppState::new();
    state.open_file(fullscreen_path());
    let presence = notices::StatusPresence::new(state.clone());
    let trace_state = state.clone();
    let overlay_state = state.clone();
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(
            view()
                .flex_row()
                .child(control("fs-source", &state, |state| {
                    pane(state, Pane::Source)
                }))
                .child(control("fs-split", &state, |state| {
                    pane(state, Pane::Split)
                }))
                .child(control("fs-preview", &state, |state| {
                    pane(state, Pane::Preview)
                }))
                .child(control("fs-sidebar-open", &state, |state| {
                    state.set_sidebar_open(true)
                }))
                .child(control("fs-sidebar-close", &state, |state| {
                    state.set_sidebar_open(false)
                }))
                .child(control("fs-recovery", &state, move |state| {
                    state.recovery_records.set(vec![recovered_record()])
                })),
        )
        .child(
            text(move || {
                let view = trace_state
                    .active_tab()
                    .map(|tab| match tab.pane.get().view() {
                        crate::state::View::Edit => "Edit",
                        crate::state::View::Split => "Split",
                        crate::state::View::Preview => "Preview",
                    });
                format!(
                    "mode:{} view:{} sidebar:{}",
                    trace_state.fullscreen_reading.get(),
                    view.unwrap_or("None"),
                    trace_state.sidebar_open.get()
                )
            })
            .test_id("fs-trace"),
        )
        .child(
            text(move || format!("overlay:{}", overlay_state.sidebar_overlay.get()))
                .test_id("fs-overlay"),
        )
        .child(shell_root(state.clone(), presence))
}

fn fullscreen_app() -> Headless {
    fullscreen_app_at(1440.0, 900.0)
}

fn fullscreen_app_at(width: f32, height: f32) -> Headless {
    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<FullscreenProbe>().tokens(tokens::theme()));
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(config).expect("start the fullscreen probe");
    app.set_viewport(nsh_core::Size::new(Points(width), Points(height)))
        .expect("the fullscreen viewport");
    app.wait_for("label:Markdown source")
        .expect("the source editor");
    app.catch_up();
    app
}

fn press_and_settle(app: &mut Headless, id: &str) {
    app.press(&format!("id:{id}"))
        .unwrap_or_else(|why| panic!("press `{id}`: {why}"));
    app.settle();
}

fn wait_trace(app: &mut Headless, expected: &str) {
    app.wait_for(&format!("text:{expected}"))
        .unwrap_or_else(|why| panic!("trace `{expected}`: {why}: {:?}", app.screen().texts()));
}

fn hidden_from_layout(app: &Headless, id: &str) -> bool {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .is_none_or(|node| {
            node.hidden || node.bounds.size.width.0 <= 0.5 || node.bounds.size.height.0 <= 0.5
        })
}

fn assert_fullscreen_surface(app: &Headless) {
    for chrome in ["title-row", "sidebar", "sidebar-strip", "stage-divider"] {
        assert!(
            hidden_from_layout(app, chrome),
            "`{chrome}` must leave the layout in full-screen reading: {:?}",
            app.screen().layout_nodes()
        );
    }
    let shell = node(app, "shell").bounds;
    let stage = node(app, "stage").bounds;
    assert!(
        (stage.origin.x.0 - shell.origin.x.0).abs() <= 0.5
            && (stage.origin.y.0 - shell.origin.y.0).abs() <= 0.5
            && (stage.size.width.0 - shell.size.width.0).abs() <= 0.5
            && (stage.size.height.0 - shell.size.height.0).abs() <= 0.5,
        "full-screen reading fills the app viewport: shell {shell:?}, stage {stage:?}"
    );
    let field = node(app, "field").bounds;
    assert!(
        field.size.width.0 <= tokens::READING_MEASURE_W + 1.0,
        "the reading measure is capped at {}: {field:?}",
        tokens::READING_MEASURE_W
    );
    let center = field.origin.x.0 + field.size.width.0 / 2.0;
    let want_center = shell.origin.x.0 + shell.size.width.0 / 2.0;
    assert!(
        (center - want_center).abs() <= 1.5,
        "the reading measure is centered in the viewport: {field:?}"
    );
}

fn sidebar_width(app: &Headless) -> f32 {
    node(app, "sidebar").bounds.size.width.0
}

fn stage_opacity(app: &Headless) -> f32 {
    app.screen()
        .view_style("id:stage")
        .expect("stage selector")
        .expect("the stage is mounted")
        .opacity
}

fn wait_for_field_bindings(
    app: &mut Headless,
    bindings: &BindingLog,
    want_transform: bool,
) -> Vec<AnimationProp> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.catch_up();
        let field = node(app, "field").id;
        let recorded: Vec<AnimationProp> = bindings
            .lock()
            .expect("lock")
            .iter()
            .rev()
            .find(|(id, _)| *id == field)
            .map(|(_, properties)| properties.clone())
            .unwrap_or_default();
        let has_opacity = recorded
            .iter()
            .any(|property| matches!(property, AnimationProp::Opacity));
        let has_transform = recorded
            .iter()
            .any(|property| matches!(property, AnimationProp::Transform(_)));
        if has_opacity && has_transform == want_transform {
            return recorded;
        }
        assert!(
            Instant::now() < deadline,
            "field bindings did not reach transform={want_transform}: {recorded:?}"
        );
        app.next_change(Duration::from_millis(25))
            .expect("pump the environment change");
    }
}

fn top_numbered_row(app: &Headless) -> (String, f32) {
    let editor = node(app, "source-editor").bounds;
    let mut rows: Vec<_> = app
        .screen()
        .layout_nodes()
        .into_iter()
        .filter(|node| {
            node.text.as_ref().is_some_and(|text| {
                text.text.text.strip_prefix("line ").is_some_and(|index| {
                    !index.is_empty() && index.chars().all(|c| c.is_ascii_digit())
                })
            })
        })
        .filter(|node| {
            node.bounds.origin.y.0 >= editor.origin.y.0 - 0.5
                && node.bounds.origin.y.0 < editor.origin.y.0 + editor.size.height.0
        })
        .collect();
    rows.sort_by(|a, b| a.bounds.origin.y.0.total_cmp(&b.bounds.origin.y.0));
    let row = rows
        .first()
        .unwrap_or_else(|| panic!("a numbered row is visible: {:?}", app.screen().texts()));
    (
        row.text.as_ref().expect("a text row").text.text.to_string(),
        row.bounds.origin.y.0,
    )
}

#[test]
fn shortcut_toggles_fullscreen_and_restores_prior_pane_and_sidebar() {
    for (control_id, expected_view, sidebar_open) in [
        ("fs-source", "Edit", true),
        ("fs-split", "Split", false),
        ("fs-preview", "Preview", true),
    ] {
        let mut app = fullscreen_app();
        if control_id != "fs-source" {
            press_and_settle(&mut app, control_id);
        }
        press_and_settle(
            &mut app,
            if sidebar_open {
                "fs-sidebar-open"
            } else {
                "fs-sidebar-close"
            },
        );
        let before = format!("mode:false view:{expected_view} sidebar:{sidebar_open}");
        wait_trace(&mut app, &before);

        app.press_key("shift+mod+r")
            .expect("enter full-screen reading");
        app.settle();
        let inside = format!("mode:true view:Preview sidebar:{sidebar_open}");
        wait_trace(&mut app, &inside);
        app.wait_for("id:preview-column")
            .expect("the rendered preview");
        assert_fullscreen_surface(&app);

        app.press_key("shift+mod+r")
            .expect("leave full-screen reading");
        app.settle();
        wait_trace(&mut app, &before);
        assert!(
            !hidden_from_layout(&app, "title-row"),
            "the title row returns with the room"
        );
        assert!(
            !hidden_from_layout(&app, "sidebar"),
            "the sidebar returns with the room"
        );
        let width = sidebar_width(&app);
        if sidebar_open {
            assert!(width > tokens::RAIL_W + 1.0, "the sidebar reopens: {width}");
        } else {
            assert!(
                (width - tokens::RAIL_W).abs() <= 1.0,
                "the sidebar returns collapsed: {width}"
            );
        }
    }
}

#[test]
fn title_menu_control_and_exit_control_toggle_fullscreen() {
    let mut app = fullscreen_app();
    app.press("id:title-settings").expect("open the title menu");
    app.settle();
    app.wait_for("id:title-menu").expect("the title menu");
    app.press("id:title-menu-fullscreen")
        .expect("the accessible full-screen menu control");
    app.settle();
    wait_trace(&mut app, "mode:true view:Preview sidebar:true");
    app.wait_for("id:preview-column")
        .expect("the rendered preview");
    assert_fullscreen_surface(&app);

    app.press("label:Exit full-screen reading")
        .expect("the exit control is reachable by its accessible label");
    app.settle();
    wait_trace(&mut app, "mode:false view:Edit sidebar:true");
    assert!(
        !hidden_from_layout(&app, "title-row"),
        "the exit control restores the title row"
    );
}

#[test]
fn fullscreen_round_trip_keeps_editor_caret_selection_scroll_and_undo() {
    let mut app = fullscreen_app();
    let editor = node(&app, "source-editor").id;

    app.press_key("ctrl+home").expect("the document start");
    app.press_key("down").expect("to the blank line");
    app.press_key("down").expect("to line 2");
    app.type_text("id:source-editor", "P")
        .expect("type at line 2's start");
    app.press_key("home").expect("the line start");
    app.press_key("right").expect("after the typed character");
    app.press_key("shift+right")
        .expect("select the fixture line's first character");
    app.wait_for("id:source-editor >> text:/^Pline 0$/")
        .expect("the fixture line with the typed prefix");

    app.press_key("shift+mod+r")
        .expect("enter full-screen reading");
    app.settle();
    wait_trace(&mut app, "mode:true view:Preview sidebar:true");
    app.wait_for("id:preview-column")
        .expect("the rendered preview");
    assert_eq!(
        node(&app, "source-editor").id,
        editor,
        "entering full-screen reading keeps the mounted source editor"
    );

    app.press_key("shift+mod+r")
        .expect("leave full-screen reading");
    app.settle();
    wait_trace(&mut app, "mode:false view:Edit sidebar:true");
    assert_eq!(
        node(&app, "source-editor").id,
        editor,
        "exiting full-screen reading keeps the mounted source editor"
    );

    // Selection and caret survived: typing replaces the selected `l`.
    app.type_text("id:source-editor", "X")
        .expect("type over the selection");
    app.wait_for("id:source-editor >> text:/^PXine 0$/")
        .expect("the caret and selection survived full-screen reading");
    app.press_key("mod+z").expect("undo the edit");
    app.wait_for("id:source-editor >> text:/^Pline 0$/")
        .expect("the first undo survived");
    app.press_key("mod+z")
        .expect("undo the pre-fullscreen edit");
    app.wait_for("id:source-editor >> text:/^line 0$/")
        .expect("the pre-fullscreen undo history survived");

    // Scroll position survives a round trip.
    app.scroll("id:source-editor", px(700.0))
        .expect("scroll the editor");
    let scrolled = top_numbered_row(&app);
    assert_ne!(
        scrolled.0, "line 0",
        "the test must scroll away from the document start"
    );
    app.press_key("shift+mod+r")
        .expect("enter full-screen reading again");
    app.settle();
    wait_trace(&mut app, "mode:true view:Preview sidebar:true");
    app.press_key("shift+mod+r")
        .expect("leave full-screen reading again");
    app.settle();
    wait_trace(&mut app, "mode:false view:Edit sidebar:true");
    let returned = top_numbered_row(&app);
    assert!(
        returned.0 == scrolled.0 && (returned.1 - scrolled.1).abs() <= 0.5,
        "the scroll offset survived full-screen reading: {scrolled:?} -> {returned:?}"
    );
}

#[test]
fn escape_closes_palette_and_guard_before_exiting_fullscreen() {
    let mut app = fullscreen_app();
    app.press_key("shift+mod+r")
        .expect("enter full-screen reading");
    app.settle();
    wait_trace(&mut app, "mode:true view:Preview sidebar:true");

    app.press_key("mod+p")
        .expect("open the palette in fullscreen");
    app.wait_for("id:palette-input").expect("the palette");
    let palette_line = node(&app, "palette-line").bounds;
    let center = palette_line.origin.x.0 + palette_line.size.width.0 / 2.0;
    assert!(
        (palette_line.size.width.0 - tokens::READING_MEASURE_W).abs() <= 1.0,
        "the full-screen palette uses the reading measure: {palette_line:?}"
    );
    let shell = node(&app, "shell").bounds;
    let want_center = shell.origin.x.0 + shell.size.width.0 / 2.0;
    assert!(
        (center - want_center).abs() <= 1.5,
        "the full-screen palette is centered: {palette_line:?}"
    );
    app.press_key("escape").expect("close the palette first");
    app.wait_for_gone("id:palette", Duration::from_secs(5))
        .expect("the palette closes");
    wait_trace(&mut app, "mode:true view:Preview sidebar:true");
    assert!(
        app.screen().matches("id:preview-column").expect("selector"),
        "the first Escape stays in full-screen reading"
    );

    // The dirty-tab guard is actionable in full-screen reading and takes
    // Escape ahead of full-screen reading.
    app.press_key("shift+mod+r").expect("leave once");
    app.settle();
    wait_trace(&mut app, "mode:false view:Edit sidebar:true");
    app.type_text("id:source-editor", "x")
        .expect("make the document dirty");
    app.press_key("shift+mod+r")
        .expect("enter full-screen reading");
    app.settle();
    wait_trace(&mut app, "mode:true view:Preview sidebar:true");
    app.press_key("mod+w")
        .expect("request closing the dirty document");
    app.wait_for("id:guard-card").expect("the guard card");
    app.press_key("escape").expect("cancel the guard first");
    app.wait_for_gone("id:guard-card", Duration::from_secs(5))
        .expect("the guard closes");
    wait_trace(&mut app, "mode:true view:Preview sidebar:true");
    app.press_key("escape").expect("exit full-screen reading");
    app.settle();
    wait_trace(&mut app, "mode:false view:Edit sidebar:true");
}

#[test]
fn conflict_and_recovery_banners_stay_reachable_in_fullscreen() {
    let mut app = conflict_probe();
    app.press_key("shift+mod+r")
        .expect("enter full-screen reading");
    app.settle();
    app.wait_for("id:preview-column")
        .expect("the rendered preview");
    app.wait_for("id:conflict-banner")
        .expect("the conflict banner stays visible");
    assert!(
        hidden_from_layout(&app, "title-row"),
        "the title row is hidden while the conflict banner is up"
    );
    app.press("id:conflict-keep-mine")
        .expect("the conflict action is reachable");
    app.wait_for("id:guard-card")
        .expect("the overwrite confirmation is reachable");
    app.press("id:guard-overwrite")
        .expect("confirm overwriting the disk version");
    app.settle();
    app.wait_for_gone("id:conflict-banner", Duration::from_secs(5))
        .expect("the conflict action resolves the banner");

    let mut app = fullscreen_app();
    press_and_settle(&mut app, "fs-recovery");
    app.press_key("shift+mod+r")
        .expect("enter full-screen reading");
    app.settle();
    wait_trace(&mut app, "mode:true view:Preview sidebar:true");
    app.wait_for("id:recovery-banner")
        .expect("the recovery banner stays visible");
    app.press("id:recovery-discard-0")
        .expect("the recovery action is reachable");
    app.wait_for_gone("id:recovery-banner", Duration::from_secs(5))
        .expect("the recovery action resolves the banner");
}

#[test]
fn reduced_motion_fullscreen_entry_has_no_spatial_translation() {
    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<FullscreenProbe>().tokens(tokens::theme()));
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    config.environment.reduce_motion = true;
    let mut app = Headless::start(config).expect("start the reduced-motion probe");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("the viewport");
    app.wait_for("label:Markdown source")
        .expect("the source editor");
    let bindings: BindingLog = Arc::new(Mutex::new(Vec::new()));
    app.observe({
        let bindings = bindings.clone();
        move |_, batch| {
            for item in &batch.items {
                if let MountItem::AnimationBindings { id, bindings: list } = item {
                    bindings
                        .lock()
                        .expect("lock")
                        .push((*id, list.iter().map(|(property, _)| *property).collect()));
                }
            }
        }
    });

    app.press_key("shift+mod+r")
        .expect("enter full-screen reading");
    app.settle();
    wait_trace(&mut app, "mode:true view:Preview sidebar:true");
    app.wait_for("id:preview-column")
        .expect("the rendered preview");
    assert_fullscreen_surface(&app);

    let field = node(&app, "field").id;
    let recorded = bindings.lock().expect("lock");
    let field_bindings: Vec<&Vec<AnimationProp>> = recorded
        .iter()
        .filter(|(id, _)| *id == field)
        .map(|(_, properties)| properties)
        .collect();
    assert!(
        !field_bindings.is_empty(),
        "the reading surface records its opacity crossfade bindings"
    );
    assert!(
        field_bindings
            .iter()
            .flat_map(|properties| properties.iter())
            .any(|property| matches!(property, AnimationProp::Opacity)),
        "the reading surface uses an opacity binding"
    );
    assert!(
        field_bindings
            .iter()
            .flat_map(|properties| properties.iter())
            .all(|property| !matches!(property, AnimationProp::Transform(_))),
        "reduced motion must not add a spatial translation binding: {field_bindings:?}"
    );
    drop(recorded);

    app.press_key("shift+mod+r")
        .expect("leave full-screen reading");
    app.settle();
    wait_trace(&mut app, "mode:false view:Edit sidebar:true");
}

#[test]
fn narrow_sidebar_overlay_does_not_dim_fullscreen_stage_and_returns_on_exit() {
    let mut app = fullscreen_app_at(900.0, 900.0);
    assert!(
        (stage_opacity(&app) - 1.0).abs() <= 0.001,
        "the narrow stage starts undimmed"
    );
    app.press_key("mod+b")
        .expect("open the narrow sidebar overlay");
    app.settle();
    wait_trace(&mut app, "overlay:true");
    assert!(
        (stage_opacity(&app) - tokens::Layout::DIMMED).abs() <= 0.001,
        "the open sidebar overlay dims the stage"
    );

    app.press_key("shift+mod+r")
        .expect("enter full-screen reading over the open overlay");
    app.settle();
    wait_trace(&mut app, "mode:true view:Preview sidebar:true");
    app.wait_for("id:preview-column")
        .expect("the rendered preview");
    assert!(
        (stage_opacity(&app) - 1.0).abs() <= 0.001,
        "full-screen reading is not dimmed by the hidden sidebar overlay"
    );
    wait_trace(&mut app, "overlay:true");

    app.press_key("shift+mod+r")
        .expect("leave full-screen reading");
    app.settle();
    wait_trace(&mut app, "mode:false view:Edit sidebar:true");
    wait_trace(&mut app, "overlay:true");
    assert!(
        (stage_opacity(&app) - tokens::Layout::DIMMED).abs() <= 0.001,
        "the prior overlay state returns after leaving full-screen reading"
    );
    assert!(
        !hidden_from_layout(&app, "sidebar-panel-clip"),
        "the narrow sidebar panel returns with the prior overlay state"
    );
}

#[test]
fn reduced_motion_environment_toggle_updates_reading_bindings_reactively() {
    let mut app = fullscreen_app();
    let bindings: BindingLog = Arc::new(Mutex::new(Vec::new()));
    app.observe({
        let bindings = bindings.clone();
        move |_, batch| {
            for item in &batch.items {
                if let MountItem::AnimationBindings { id, bindings: list } = item {
                    bindings
                        .lock()
                        .expect("lock")
                        .push((*id, list.iter().map(|(property, _)| *property).collect()));
                }
            }
        }
    });

    app.press_key("shift+mod+r")
        .expect("enter full-screen reading");
    app.settle();
    wait_trace(&mut app, "mode:true view:Preview sidebar:true");
    app.wait_for("id:preview-column")
        .expect("the rendered preview");
    let normal = wait_for_field_bindings(&mut app, &bindings, true);
    assert!(
        normal
            .iter()
            .any(|property| matches!(property, AnimationProp::Transform(_))),
        "the normal reading surface binds its entry translation"
    );

    app.set_environment("reduced motion", |env| env.reduce_motion = true)
        .expect("switch to reduced motion while full screen");
    let reduced = wait_for_field_bindings(&mut app, &bindings, false);
    assert!(
        reduced
            .iter()
            .all(|property| !matches!(property, AnimationProp::Transform(_))),
        "the live reduced-motion switch drops the spatial binding"
    );

    app.set_environment("motion enabled", |env| env.reduce_motion = false)
        .expect("switch back to normal motion while full screen");
    let restored = wait_for_field_bindings(&mut app, &bindings, true);
    assert!(
        restored
            .iter()
            .any(|property| matches!(property, AnimationProp::Transform(_))),
        "disabling reduced motion restores the spatial binding"
    );

    app.press_key("shift+mod+r")
        .expect("leave full-screen reading");
    app.settle();
    wait_trace(&mut app, "mode:false view:Edit sidebar:true");
}
