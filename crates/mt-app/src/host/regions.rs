//! The shell's regions. A root composes them as [`shell`] does: `App.tsx`
//! holds the same tree, so either root can be read as the other's.

use nsh_core::prelude::*;

use super::state;
use crate::ui;

pub(super) fn register(registry: &mut Registry) {
    registry.register::<ShellFrame>();
    registry.register::<TitleBar>();
    registry.register::<Room>();
    registry.register::<Workspace>();
    registry.register::<Rail>();
    registry.register::<Stage>();
    registry.register::<SettingsLayer>();
    registry.register::<OverlayLayer>();
}

/// The whole shell, for the Rust root.
pub(crate) fn shell() -> impl IntoElement {
    shell_frame()
        .child(title_bar().child(ui::shell::title_strip(state())))
        .child(
            room()
                .child(workspace().child(rail()).child(stage()))
                .child(settings_layer()),
        )
        .child(overlay_layer())
}

#[derive(Clone, PartialEq, Props)]
pub struct RegionProps {
    /// The regions inside this one.
    pub children: Prop<Children>,
}

/// The window's ground: the title bar, the room and the overlay layer go in it.
#[component]
pub fn ShellFrame(props: RegionProps) -> impl IntoElement {
    let state = state();
    if ui::cjk_optics::capture_requested() {
        return ui::cjk_optics::capture(state.companion_font.clone()).into_element();
    }
    ui::shell::frame(state, props.children.get_untracked()).into_element()
}

/// The title row's place and its key bindings; the row goes in it.
#[component]
pub fn TitleBar(props: RegionProps) -> impl IntoElement {
    ui::shell::title_region(state(), props.children.get_untracked())
}

/// What is below the title row: the workspace and the settings layer.
#[component]
pub fn Room(props: RegionProps) -> impl IntoElement {
    ui::shell::room_region(props.children.get_untracked())
}

/// The sidebar and the stage, side by side.
#[component]
pub fn Workspace(props: RegionProps) -> impl IntoElement {
    ui::shell::workspace_region(state(), props.children.get_untracked())
}

/// The sidebar's place and its key bindings; the surface goes in it.
#[component]
pub fn Rail(props: RegionProps) -> impl IntoElement {
    ui::shell::rail_region(state(), props.children.get_untracked())
}

/// The source column and the docked surface.
#[component]
pub fn Stage() -> impl IntoElement {
    ui::shell::stage_region(state())
}

/// The Settings page while it covers the room.
#[component]
pub fn SettingsLayer() -> impl IntoElement {
    ui::shell::settings_region(state())
}

/// The consent card, the notices guard and the file-drop screen.
#[component]
pub fn OverlayLayer() -> impl IntoElement {
    ui::shell::overlay_region(state())
}
