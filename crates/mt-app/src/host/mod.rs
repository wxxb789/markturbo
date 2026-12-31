//! What a host mounts: the process's one [`AppState`], and the Rust surfaces
//! a TSX root places as components.

use std::{path::PathBuf, time::Duration};

use nsh_core::{
    Points,
    desktop::{QuitMode, TitleBarOptions, TitleBarStyle, WindowAttributes},
    element::{
        create_root,
        desktop::{current_window, set_quit_mode},
    },
    prelude::*,
};

use crate::{launch, state::AppState, ui};

pub const CHECKPOINT_TICK: Duration = Duration::from_secs(1);

pub const WEBVIEW2_ARGUMENTS_ENV: &str = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS";

// WebView2 reads these browser arguments when its environment is created.
pub const WEBVIEW2_NETWORK_BLOCK_ARGUMENTS: &str = concat!(
    "--host-resolver-rules=\"MAP * ^NOTFOUND\" ",
    "--proxy-server=http://proxy.invalid:9 ",
    "--proxy-bypass-list=<-loopback> ",
    "--webrtc-ip-handling-policy=disable_non_proxied_udp",
);

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<Host>();
    registry.register::<Shell>();
    registry.register::<FocusAnchor>();
}

/// The engine's one [`AppState`], started on first use. It belongs to no
/// component, so a hot update that remounts the root keeps it. A full reload
/// starts a new engine, and a new state with it.
pub fn state() -> AppState {
    let slot = global::<Option<AppState>>();
    if let Some(state) = slot.get_untracked() {
        return state;
    }
    let (_, state) = Owner::detached().run(|| create_root(start));
    slot.set(Some(state.clone()));
    state
}

fn start() -> AppState {
    crate::logging::init();
    // nsh's own hosts skip `main.rs`, which sets this before the first window.
    #[cfg(target_os = "windows")]
    // SAFETY: std::env::set_var is documented as safe on Windows, even when
    // other threads access the process environment.
    unsafe {
        std::env::set_var(WEBVIEW2_ARGUMENTS_ENV, WEBVIEW2_NETWORK_BLOCK_ARGUMENTS);
    }
    // A bundle root carries no fonts.
    ui::fonts::register();
    // The app ends when its last window closes on every platform; the
    // platform default would leave it in the macOS Dock.
    set_quit_mode(QuitMode::LastWindowClosed);
    let state = AppState::new();
    // A downloaded companion CJK face is read, verified and registered on a
    // blocking thread, after the first frame is on its way.
    state.companion_font.restore();
    // The command line is parsed as a later launch's is; a file the platform
    // also hands the app as a system-opened file opens through that channel
    // only. `MARKTURBO_OPEN` is a host's own override, not an OS launch.
    match startup_target(std::env::args_os().skip(1), test_args_ignored()) {
        Some(Startup::Path(path)) => {
            log::debug!("startup: opening {}", path.display());
            launch::open_launch_path(&state, path);
        }
        Some(Startup::Argument(path)) => {
            log::debug!("startup: opening the launched {}", path.display());
            launch::open_launch_argument(&state, path);
        }
        None => {}
    }
    // Later launches, the files the system opens with the app and the
    // platform's reopen reach this state for as long as it lives.
    launch::forwarded(state.clone());
    // Lane 21-E: inert unless `MT_FRAME_PROBE=1` (see the module).
    crate::frame_probe::start(&state);
    let tick_state = state.clone();
    stored(set_interval(CHECKPOINT_TICK, move || {
        tick_state.checkpoint_tick();
        // The watcher's debounced batches are drained here too: the drain
        // is not a filesystem poll (nothing is stat'ed until an event
        // names a path), and it adds no timer of its own — a repeating
        // timer of its own perturbs nsh's deferred editor focus.
        tick_state.disk_tick();
    }));
    state
}

/// Draws nothing: binds the window around it to the state, so a close press
/// reaches `AppState::request_quit`. The window declares `closeOnPress: false`
/// itself, so that it holds from the first frame.
#[component]
pub fn Host() -> impl IntoElement {
    let state = state();
    let window = current_window();
    let close_state = state.clone();
    window.on_close_press(move |_| close_state.request_quit());
    state.main_window.borrow_mut().replace(window);
    view().absolute()
}

/// The whole Rust shell.
#[component]
pub fn Shell() -> impl IntoElement {
    let state = state();
    if ui::cjk_optics::capture_requested() {
        return ui::cjk_optics::capture(state.companion_font.clone()).into_element();
    }
    let status = ui::notices::StatusPresence::new(state.clone());
    ui::shell::shell_root(state, status).into_element()
}

#[derive(Clone, PartialEq, Props)]
pub struct FocusAnchorProps {
    /// `guard`, `compare` or `palette`.
    pub name: Prop<SharedString>,
    /// What the anchor wraps.
    pub children: Prop<Children>,
}

/// The Rust-held view a focus move lands on, around content a TSX root draws.
#[component]
pub fn FocusAnchor(props: FocusAnchorProps) -> impl IntoElement {
    let state = state();
    let anchor = element_ref();
    match &*props.name.get_untracked() {
        "guard" => state.attach_guard_view(anchor),
        "compare" => state.attach_compare_view(anchor),
        "palette" => state.attach_palette_view(anchor),
        other => log::warn!("unknown focus anchor {other:?}"),
    }
    view()
        .focusable(true)
        .element_ref(&anchor)
        .child(props.children.get_untracked())
}

/// What a launch opens at startup.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Startup {
    /// `MARKTURBO_OPEN`: a host's own override, not an operating-system
    /// launch, so it is opened even when the platform also delivers it.
    Path(PathBuf),
    /// The command line's first path, parsed as a later launch's is.
    Argument(PathBuf),
}

/// Whether test binaries' arguments are test filters rather than an app
/// launch.
fn test_args_ignored() -> bool {
    cfg!(any(test, feature = "test-vault"))
}

/// The file or folder to open at startup: the first command-line argument
/// ([`launch::launch_path`], the one parser a later launch uses), else
/// `MARKTURBO_OPEN`. Read here rather than in `main.rs` because nsh's own
/// hosts mount the app without running `main.rs`.
fn startup_target(
    args: impl Iterator<Item = std::ffi::OsString>,
    ignore_args: bool,
) -> Option<Startup> {
    if !ignore_args {
        let cwd = std::env::current_dir().ok();
        if let Some(path) = launch::launch_path(args, cwd.as_deref()) {
            return Some(Startup::Argument(path));
        }
    }
    std::env::var_os("MARKTURBO_OPEN")
        .map(PathBuf::from)
        .map(Startup::Path)
}

/// The main window's attributes: the app draws its own title row
/// (`ui::shell`).
pub(crate) fn main_window_attributes() -> WindowAttributes {
    // The option structs are `#[non_exhaustive]`: built from their defaults,
    // then set field by field.
    let mut title_bar = TitleBarOptions::default();
    title_bar.style = TitleBarStyle::Hidden;
    title_bar.height = Some(Points(ui::tokens::TITLE_ROW_H));
    let mut attributes = WindowAttributes::default();
    attributes.close_on_press = Some(false);
    attributes.title_bar = Some(title_bar);
    attributes.min_size = Some(Some(size(
        px(ui::tokens::WINDOW_MIN_W),
        px(ui::tokens::WINDOW_MIN_H),
    )));
    attributes
}
