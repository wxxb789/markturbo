//! The application root: startup, the checkpoint ticker, and the shell.
//!
//! Components run once; every changing value is a signal. The shell mounts
//! once: its copy-bearing regions follow the language, and crossing 1040 or
//! 1280 points re-lays the room out, both without replacing the mounted
//! editor (Goal 21's owner decisions, 2026-11-24 and 2026-12-08).

use std::{cell::Cell, path::PathBuf, rc::Rc, time::Duration};

use nsh_core::{
    Points,
    desktop::{QuitMode, TitleBarOptions, TitleBarStyle, WindowAttributes},
    element::desktop::{set_quit_mode, window},
    prelude::*,
};

use crate::{launch, state::AppState, ui};

pub const CHECKPOINT_TICK: Duration = Duration::from_secs(1);

/// The application's root component.
#[component]
pub fn App() -> impl IntoElement {
    crate::logging::init();
    // The fonts travel with the root (`main.rs` registers them before the first
    // render); this covers the hosts that build the root themselves, and nsh
    // ignores a font it has already seen.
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
    // platform's reopen reach this root for as long as it lives.
    launch::forwarded(state.clone());
    // Lane 21-E: inert unless `MT_FRAME_PROBE=1` (see the module).
    crate::frame_probe::start(&state);
    let tick_state = state.clone();
    let ticker_alive = Rc::new(Cell::new(true));
    let ticker_flag = ticker_alive.clone();
    let _ticker = stored(set_interval(CHECKPOINT_TICK, move || {
        if ticker_flag.get() {
            tick_state.checkpoint_tick();
            // The watcher's debounced batches are drained here too: the drain
            // is not a filesystem poll (nothing is stat'ed until an event
            // names a path), and it adds no timer of its own — a repeating
            // timer of its own perturbs nsh's deferred editor focus.
            tick_state.disk_tick();
        }
    }));
    let _ticker_guard = stored(TickerGuard(ticker_alive));
    let status = ui::notices::StatusPresence::new(state.clone());
    let close_state = state.clone();
    let content_state = state.clone();
    window()
        .id("main")
        .title("MarkTurbo")
        .default_size(size(px(1280.0), px(800.0)))
        .attributes(main_window_attributes())
        .on_close_press(move |_| close_state.request_quit())
        .content(move || {
            let state = content_state.clone();
            state
                .main_window
                .borrow_mut()
                .replace(nsh_core::element::desktop::current_window());
            if ui::cjk_optics::capture_requested() {
                return ui::cjk_optics::capture(state.companion_font.clone()).into_element();
            }
            ui::shell::shell_root(state, status).into_element()
        })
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
/// hosts (`nsh run`, `nsh package`, `nsh.json` `"root"`) mount `App` without
/// running `main.rs`.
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
/// (`ui::shell`), and a close press reaches `AppState::request_quit` instead
/// of closing the window by itself.
fn main_window_attributes() -> WindowAttributes {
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

/// Marks the checkpoint ticker inactive when the window's owner is disposed,
/// so a racing interval cannot read signals that are already gone.
struct TickerGuard(Rc<Cell<bool>>);

impl Drop for TickerGuard {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

#[cfg(test)]
mod tests {
    use super::{Startup, main_window_attributes, startup_target};
    use nsh_core::prelude::*;

    #[test]
    fn the_main_window_declares_the_minimum_size_token() {
        assert_eq!(
            main_window_attributes().min_size,
            Some(Some(size(
                px(crate::ui::tokens::WINDOW_MIN_W),
                px(crate::ui::tokens::WINDOW_MIN_H),
            ))),
            "the main window's minimum is the layout token, not an ad-hoc size"
        );
    }

    #[test]
    fn the_startup_argument_is_parsed_like_a_later_launch() {
        let cwd = std::env::current_dir().expect("the process directory");
        let parsed = startup_target(["--trace".into(), "notes.md".into()].into_iter(), false);
        assert_eq!(
            parsed,
            Some(Startup::Argument(cwd.join("notes.md"))),
            "a flag before the file is not the file (the one parser of `launch`)"
        );
        let absolute = cwd.join("vault").join("plan.md");
        assert_eq!(
            startup_target([absolute.clone().into_os_string()].into_iter(), false),
            Some(Startup::Argument(absolute)),
            "an absolute argument is the path"
        );
    }
}
