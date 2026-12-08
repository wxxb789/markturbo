use std::sync::{Arc, Mutex};

use mt_core::settings::Language;
use nsh_core::{
    Color, MountItem, Points, TransitionProps,
    platform::{ColorScheme, Idiom, Os},
    prelude::*,
};
use nsh_engine::EngineConfig;
use nsh_testing::Headless;

use super::{Palette, rail};
use crate::{
    state::AppState,
    ui::{
        motion, prims, room,
        tokens::{self, Layout},
    },
};

#[component]
fn PaletteProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    state
        .tabs
        .update(|tabs| tabs[0].title = SharedString::from("Inactive"));
    state.new_document();
    let palette = Palette::new(&state);
    room::bind_room_keys(
        &state,
        room::RoomKeys::new(palette, computed(|| Layout::Narrow)),
    );
    view()
        .w(px(640.0))
        .h(px(400.0))
        .flex_row()
        .child(rail(state, Language::English, Layout::Narrow, palette))
        .child(prims::primary_action("palette-primary", "Primary", || {}))
}

fn node_with(app: &Headless, test_id: &str) -> nsh_core::NodeId {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("the `{test_id}` view is mounted"))
        .id
}

fn rail_name_color(app: &Headless) -> Color {
    app.screen()
        .span_style("id:sidebar-panel >> text:Inactive")
        .expect("the hovered inactive rail name style")
        .color
}

fn palette_app(reduce_motion: bool) -> Headless {
    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<PaletteProbe>().tokens(tokens::theme()));
    config.environment.color_scheme = ColorScheme::Light;
    config.environment.idiom = Idiom::Desktop;
    config.environment.os = Os::Windows;
    config.environment.reduce_motion = reduce_motion;
    let mut app = Headless::start(config).expect("start the palette probe");
    app.set_viewport(nsh_core::Size::new(Points(640.0), Points(400.0)))
        .expect("set the viewport");
    app.wait_for("id:sidebar-strip")
        .expect("the collapsed sidebar");
    app
}

#[test]
fn a_hovered_sidebar_row_steps_its_label_to_the_hover_ink() {
    for reduce_motion in [true, false] {
        let mut app = palette_app(reduce_motion);
        app.press_key("mod+b").expect("open the sidebar panel");
        app.wait_for("id:sidebar-panel >> text:Inactive")
            .expect("the inactive rail name");
        let name = "id:sidebar-panel >> text:Inactive";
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
        let resting = app
            .screen()
            .span_style(name)
            .expect("the resting rail name style")
            .color;
        app.hover(name).expect("hover the inactive rail name");
        app.settle();
        assert_eq!(
            (resting, rail_name_color(&app)),
            (tokens::LIGHT.ink_rest, tokens::LIGHT.ink),
            "the row's ink steps to the hover ink (reduced motion: {reduce_motion})"
        );

        let close = node_with(&app, "rail-close");
        let close_transition = batches
            .lock()
            .expect("batch record")
            .iter()
            .rev()
            .find_map(|item| match item {
                MountItem::ViewStyle { id, style } if *id == close => style.transition,
                _ => None,
            })
            .expect("the close control's transition");
        assert!(
            close_transition.properties.has(TransitionProps::COLORS)
                && close_transition.properties.has(TransitionProps::OPACITY),
            "the close control eases its plate and its appearance: {close_transition:?}"
        );
        assert_eq!(
            close_transition.duration,
            motion::HOVER_MS,
            "on the row's own timing"
        );

        app.set_environment("system appearance becomes dark", |env| {
            env.color_scheme = ColorScheme::Dark;
        })
        .expect("report OS appearance");
        app.settle();
        assert_eq!(
            view_transition(&batches, close).0,
            0.0,
            "a theme switch lands the close control at once"
        );
    }
}

fn view_transition(batches: &Arc<Mutex<Vec<MountItem>>>, id: nsh_core::NodeId) -> (f32, [f32; 4]) {
    let batches = batches.lock().expect("batch record");
    batches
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

#[test]
fn hovered_sidebar_and_focused_actions_track_the_current_theme() {
    let mut app = palette_app(true);
    app.press_key("mod+b").expect("open the sidebar panel");
    app.settle();
    app.wait_for("id:sidebar-panel >> text:Inactive")
        .expect("the inactive rail name");
    app.hover("id:sidebar-panel >> text:Inactive")
        .expect("hover the inactive rail name");
    app.settle();

    let rail_close = node_with(&app, "rail-close");
    let primary = node_with(&app, "palette-primary");

    let border_colors = Arc::new(Mutex::new(Vec::new()));
    app.observe({
        let border_colors = border_colors.clone();
        move |_, batch| {
            for item in &batch.items {
                if let MountItem::ViewStyle { id, style } = item
                    && (*id == rail_close || *id == primary)
                {
                    border_colors
                        .lock()
                        .expect("lock the border record")
                        .push((*id, style.borders.colors[0]));
                }
            }
        }
    });
    let border_color = |node| {
        border_colors
            .lock()
            .expect("lock the border record")
            .iter()
            .rev()
            .find(|(id, _)| *id == node)
            .map(|(_, color)| *color)
    };

    for _ in 0..8 {
        if border_color(rail_close) == Some(tokens::LIGHT.ink) {
            break;
        }
        app.press_key("tab").expect("focus the rail close control");
    }
    let light_name_before_switch = rail_name_color(&app);
    let light_close_before_switch = border_color(rail_close);

    app.set_environment("system appearance becomes dark", |env| {
        env.color_scheme = ColorScheme::Dark;
    })
    .expect("report OS appearance");
    app.settle();

    let dark_name_color = rail_name_color(&app);
    let dark_close_color = border_color(rail_close);

    for _ in 0..8 {
        if [tokens::LIGHT.ink, tokens::DARK.ink]
            .contains(&border_color(primary).unwrap_or(Color::TRANSPARENT))
        {
            break;
        }
        app.press_key("tab").expect("focus the primary action");
    }
    let dark_primary_color = border_color(primary);

    app.set_environment("system appearance becomes light", |env| {
        env.color_scheme = ColorScheme::Light;
    })
    .expect("report OS appearance");
    app.settle();

    let light_name_after_switch = rail_name_color(&app);
    let light_primary_color = border_color(primary);
    assert_eq!(
        (
            light_name_before_switch,
            light_close_before_switch,
            dark_name_color,
            dark_close_color,
            dark_primary_color,
            light_name_after_switch,
            light_primary_color
        ),
        (
            tokens::LIGHT.ink,
            Some(tokens::LIGHT.ink),
            tokens::DARK.ink,
            Some(tokens::DARK.ink),
            Some(tokens::DARK.ink),
            tokens::LIGHT.ink,
            Some(tokens::LIGHT.ink)
        )
    );
}
