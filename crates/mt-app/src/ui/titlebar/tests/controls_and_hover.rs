use super::*;
use crate::ui::test_support::press_without_settling;
use std::sync::{Arc, Mutex};

use nsh_core::{MountItem, platform::ColorScheme, tailwind::state::HOVERED};
use nsh_engine::{EngineConfig, Points};
use nsh_testing::Headless;

#[component]
fn FileNameProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    state.tabs.update(|tabs| {
        let tab = &mut tabs[0];
        tab.title = SharedString::from("Plan");
        tab.path = std::path::PathBuf::from("workspace").join("plan.md");
        tab.untitled = false;
    });
    let shown = signal(false);
    view()
        .flex_col()
        .child(prims::quiet_action("file-name-show", "Show", move || {
            shown.set(true)
        }))
        .child(when(
            move || shown.get(),
            move || title_row(state.clone(), Language::English),
        ))
}

fn view_transition(batches: &Arc<Mutex<Vec<MountItem>>>, id: nsh_core::NodeId) -> (f32, [f32; 4]) {
    batches
        .lock()
        .expect("batch record")
        .iter()
        .rev()
        .find_map(|item| match item {
            MountItem::ViewStyle { id: styled, style } if *styled == id => {
                style.transition.map(|t| (t.duration, t.easing))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("view {id:?}'s colour transition"))
}

fn label_transition(batches: &Arc<Mutex<Vec<MountItem>>>, content: &str) -> (f32, [f32; 4]) {
    let batches = batches.lock().expect("batch record");
    let label = batches
        .iter()
        .rev()
        .find_map(|item| match item {
            MountItem::Text { id, text, .. } if text.text == content => Some(*id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the `{content}` label"));
    batches
        .iter()
        .rev()
        .find_map(|item| match item {
            MountItem::ViewStyle { id, style } if *id == label => {
                style.transition.map(|t| (t.duration, t.easing))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("the `{content}` label's colour transition"))
}

#[test]
fn review_stays_visible_and_disabled_without_a_document() {
    let mut app = manual_app(nsh_testing::windowed_root::<ReviewProbe>());
    app.wait_for("id:title-review")
        .expect("Review stays in the row");

    assert!(
        app.screen()
            .accessibility_state("id:title-review")
            .expect("Review's state")
            .disabled,
        "Review is announced as disabled"
    );
    assert_eq!(
        app.screen()
            .press_target("id:title-review")
            .expect("Review press target"),
        None,
        "a disabled Review cannot be pressed"
    );
}

#[test]
fn the_file_name_steps_to_the_hover_ink() {
    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<FileNameProbe>().tokens(tokens::theme()));
    config.environment.color_scheme = ColorScheme::Light;
    config.environment.reduce_motion = true;
    let mut app = Headless::start(config).expect("start the title row");
    app.set_viewport(nsh_core::Size::new(Points(600.0), Points(400.0)))
        .expect("set the viewport");
    let batches = Arc::new(Mutex::new(Vec::<MountItem>::new()));
    app.observe({
        let batches = batches.clone();
        move |_, batch| {
            batches
                .lock()
                .expect("batch record")
                .extend(batch.items.iter().cloned());
        }
    });
    app.wait_for("id:file-name-show")
        .expect("the probe's button");
    app.press("id:file-name-show").expect("mount the title row");
    app.wait_for("id:title-file-name")
        .expect("the document's name");
    let name = "id:title-file >> text:Plan";
    let folder = "id:title-file >> text:workspace /";
    let resting = app
        .screen()
        .span_style(name)
        .expect("the resting file name")
        .color;
    let resting_folder = app
        .screen()
        .span_style(folder)
        .expect("the resting folder")
        .color;
    let file = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("title-file"))
        .expect("the file control")
        .id;
    app.engine().control().set_states(file, HOVERED);
    app.settle();
    let hovered = app
        .screen()
        .span_style(name)
        .expect("the hovered file name");
    assert_eq!(
        (
            resting,
            resting_folder,
            hovered.color,
            hovered.decoration.underline,
            app.screen()
                .span_style(folder)
                .expect("the hovered folder")
                .color,
        ),
        (
            tokens::LIGHT.ink_rest,
            tokens::LIGHT.ink_caption,
            tokens::LIGHT.ink,
            true,
            tokens::LIGHT.ink_rest,
        ),
        "the hover ink reaches the folder and the name"
    );
    for label in ["Plan", "workspace /"] {
        assert_eq!(
            label_transition(&batches, label),
            (motion::HOVER_MS, [0.23, 1.0, 0.32, 1.0]),
            "`{label}` steps over the hover token's ease-out"
        );
    }
    app.set_environment("system appearance becomes dark", |env| {
        env.color_scheme = ColorScheme::Dark;
    })
    .expect("report OS appearance");
    app.settle();
    for label in ["Plan", "workspace /"] {
        assert_eq!(
            label_transition(&batches, label).0,
            0.0,
            "a theme switch lands `{label}` at once"
        );
    }
    app.engine().control().set_states(file, 0);
    app.settle();
    assert_eq!(
        app.screen()
            .span_style(name)
            .expect("the resting file name again")
            .color,
        tokens::DARK.ink_rest,
        "the name rests again"
    );
}

#[test]
fn the_title_controls_step_over_the_hover_token_ease() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<FileNameProbe>().tokens(tokens::theme()),
    ))
    .expect("start the title row");
    app.set_viewport(nsh_core::Size::new(Points(600.0), Points(400.0)))
        .expect("set the viewport");
    let batches = Arc::new(Mutex::new(Vec::<MountItem>::new()));
    app.observe({
        let batches = batches.clone();
        move |_, batch| {
            batches
                .lock()
                .expect("batch record")
                .extend(batch.items.iter().cloned());
        }
    });
    app.wait_for("id:file-name-show")
        .expect("the probe's button");
    app.press("id:file-name-show").expect("mount the title row");
    app.wait_for("id:title-view").expect("the view button");
    assert_eq!(
        label_transition(&batches, "Edit"),
        (motion::HOVER_MS, [0.23, 1.0, 0.32, 1.0]),
        "the view button's label eases out"
    );
    let glyph = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("title-view-glyph"))
        .expect("the view glyph")
        .id;
    assert_eq!(
        view_transition(&batches, glyph),
        (motion::HOVER_MS, [0.23, 1.0, 0.32, 1.0]),
        "the glyph's border eases out"
    );

    app.press("id:title-settings").expect("open the menu");
    app.wait_for("id:title-menu-open-folder")
        .expect("the menu's rows");
    for label in ["Open folder\u{2026}", "Settings"] {
        assert_eq!(
            label_transition(&batches, label),
            (motion::HOVER_MS, [0.23, 1.0, 0.32, 1.0]),
            "`{label}` eases out"
        );
    }
}

#[test]
fn hovered_titlebar_text_tracks_the_current_theme() {
    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<ReviewProbe>().tokens(tokens::theme()));
    config.environment.color_scheme = ColorScheme::Light;
    config.environment.reduce_motion = true;
    let mut app = Headless::start(config).expect("start the titlebar");
    app.set_viewport(nsh_core::Size::new(Points(600.0), Points(400.0)))
        .expect("set the viewport");
    app.wait_for("id:title-settings")
        .expect("the title Settings action");
    let settings = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("title-settings"))
        .expect("the title Settings action")
        .id;
    app.engine().control().set_states(settings, HOVERED);
    app.settle();
    press_without_settling(&app, "id:title-settings");
    app.wait_for("id:title-menu-open-folder")
        .expect("the first title menu row");
    let open_folder = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("title-menu-open-folder"))
        .expect("the first title menu row")
        .id;
    app.engine().control().set_states(open_folder, HOVERED);
    app.settle();
    let light_colors = (
        app.screen()
            .span_style("id:title-settings >> text:Settings")
            .expect("the hovered title Settings text")
            .color,
        app.screen()
            .span_style("id:title-menu-open-folder >> text:Open folder\u{2026}")
            .expect("the hovered menu row text")
            .color,
    );
    assert_eq!(light_colors, (tokens::LIGHT.ink, tokens::LIGHT.ink));

    app.set_environment("system appearance becomes dark", |env| {
        env.color_scheme = ColorScheme::Dark;
    })
    .expect("report OS appearance");
    app.settle();
    let dark_colors = (
        app.screen()
            .span_style("id:title-settings >> text:Settings")
            .expect("the hovered title Settings text")
            .color,
        app.screen()
            .span_style("id:title-menu-open-folder >> text:Open folder\u{2026}")
            .expect("the hovered menu row text")
            .color,
    );
    assert_eq!(dark_colors, (tokens::DARK.ink, tokens::DARK.ink));
}

#[component]
fn ReviewWaitProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let first = state.active.get().expect("the first document");
    state.arm_request_for_test(crate::state::RequestKind::Review, first);
    state.new_document();
    title_row(state, Language::English)
}

#[test]
fn review_entry_points_wait_for_another_documents_review() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        ReviewWaitProbe,
    >()))
    .expect("start the probe");
    app.set_viewport(nsh_core::Size::new(Points(600.0), Points(900.0)))
        .expect("viewport");
    app.wait_for("id:title-review").expect("the row");
    assert!(
        app.screen()
            .accessibility_state("id:title-review")
            .expect("Review's state")
            .disabled,
        "the Review action waits"
    );
    assert_eq!(
        app.screen()
            .accessibility_description("id:title-review")
            .expect("Review's description")
            .as_deref(),
        Some("Waiting for Review on another document."),
        "the Review action says why"
    );
    app.wait_for("id:title-review-wait >> text:Waiting for Review on another document.")
        .expect("the Review action shows the reason visibly");
    app.press("id:title-settings").expect("open the menu");
    app.wait_for("id:title-menu-review-selection")
        .expect("the menu's Review row");
    assert!(
        app.screen()
            .accessibility_state("id:title-menu-review-selection")
            .expect("Review selection's state")
            .disabled,
        "the menu's Review waits"
    );
    assert_eq!(
        app.screen()
            .accessibility_description("id:title-menu-review-selection")
            .expect("Review selection's description")
            .as_deref(),
        Some("Waiting for Review on another document."),
        "the menu's Review says why"
    );
    app.wait_for("id:title-menu-review-wait >> text:Waiting for Review on another document.")
        .expect("the menu's Review shows the reason visibly");
}
