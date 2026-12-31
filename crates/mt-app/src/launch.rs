//! Launch intake: what MarkTurbo opens, and the paths that reach a running
//! window.
//!
//! A file the system opens the app with — a double click, Open With, a path on
//! a later launch — arrives as a `file:` URL (`nsh.json` `fileTypes`) and the
//! core hands it over as absolute paths (`next_open_files`); a later launch's
//! command line arrives whole (`next_second_instance`). The two channels
//! overlap: Windows and Linux forward a later launch's file argument as such
//! a URL too (`nsh-platform-windows/src/linking.rs`'s `relaunched`,
//! `nsh-platform-linux/src/app.rs`'s `connect_command_line`), so the command
//! line opens only what that channel will not ([`open_launch_argument`]).
//! Everything goes through [`open_launch_path`], the first launch's own
//! folder-and-document logic, so one file opens one way whichever launch
//! named it.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

use nsh_core::{
    access::Capabilities, file_type::FileType, prelude::*, single_instance::SecondInstance,
};

use crate::state::AppState;

/// The app's `nsh.json`, compiled in: the file types and the single-instance
/// flag the toolchain and the release runner read are the ones the shipped
/// binary declares to the platform, not a second copy of them.
const MANIFEST: &str = include_str!("../nsh.json");

fn manifest() -> serde_json::Value {
    serde_json::from_str(MANIFEST).expect("nsh.json is JSON, pinned by a test")
}

/// The file types the app opens (`nsh.json` `fileTypes`): ordinary Markdown,
/// as an editor. The packaged `nsh/app.json` carries the same list, so the
/// release runner's registration and the platform's agree.
pub fn file_types() -> Vec<FileType> {
    let declared = manifest()
        .get("fileTypes")
        .cloned()
        .unwrap_or(serde_json::Value::Array(Vec::new()));
    nsh_core::file_type::file_types_from_json(&declared)
}

/// Whether the app runs once (`nsh.json` `singleInstance`): a later launch
/// hands the running window its command line and exits.
pub fn single_instance() -> bool {
    manifest()
        .get("singleInstance")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// What the app may reach, under either root: web views with no host, and the
/// link schemes the system browser is handed.
pub fn capabilities() -> Capabilities {
    let mut capabilities = Capabilities::all();
    capabilities.webview = Some(Vec::new());
    let mut open_url = nsh_core::access::OpenUrlGrant::default();
    open_url.schemes = ["http", "https", "mailto"].map(str::to_owned).to_vec();
    capabilities.open_url = Some(open_url);
    capabilities
}

/// The app's root for a native host, before the host's own tokens and
/// capabilities: the app claims the `file` scheme, which the core lets a
/// file the system opens it with through as (`nsh.json` `fileTypes`). `file`
/// is no `nsh.json` scheme — nsh's generated hosts add it the same way.
pub fn root() -> nsh_core::element::Root {
    nsh_core::element::Root::of::<crate::App>().url_schemes([nsh_core::file_type::FILE_SCHEME])
}

/// The path a launch names: its first argument that is not a flag, an empty
/// argument skipped, a relative one resolved against `cwd` when it is known.
/// One rule for the first launch's command line and a later launch's, which
/// the platform forwards whole: a flag before the file is not the file.
pub fn launch_path<I, S>(args: I, cwd: Option<&Path>) -> Option<PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    args.into_iter()
        .map(|arg| PathBuf::from(arg.as_ref()))
        .filter(|arg| !arg.as_os_str().is_empty() && !arg.to_string_lossy().starts_with('-'))
        .map(|arg| match cwd {
            Some(cwd) if arg.is_relative() => cwd.join(arg),
            _ => arg,
        })
        .next()
}

/// The folder a launched file belongs to, when it names one: a bare file
/// name and a root have none to open.
fn launch_parent(path: &Path) -> Option<&Path> {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
}

/// Whether the platform reports a launch's file argument as a file it opens
/// (`next_open_files`) as well as on the command line. Windows
/// (`nsh-platform-windows`'s `relaunched`) and Linux (`connect_command_line`)
/// do, on the first launch and on a later one. macOS does not: its runner has
/// no file types of its own, and files come only from the bundle the system
/// launched (`application:openURLs:`), never from a command line — so there a
/// command-line file is the only channel that names it.
fn forwards_file_arguments() -> bool {
    !cfg!(target_os = "macos")
}

/// Whether `path` reaches the app through both channels: an existing file of
/// a type the app declares, on a platform that forwards file arguments. Such
/// an argument must not open it a second time.
fn forwarded_as_file(path: &Path) -> bool {
    forwards_file_arguments()
        && path.is_file()
        && file_types().iter().any(|kind| kind.matches(path))
}

/// Opens the file or folder a launch names, as the first launch's argument
/// is opened: a folder becomes the workspace; a file's folder is opened
/// without its own success notice and the file with it, which activates the
/// tab already showing it. A path that is not a readable document reaches
/// the same "Open failed" notice a first launch's does, and the folder's
/// scan cannot replace it with "Opened <folder>".
pub fn open_launch_path(state: &AppState, path: PathBuf) {
    if path.is_dir() {
        state.open_folder(path);
        return;
    }
    if let Some(parent) = launch_parent(&path) {
        state.open_folder_as_context(parent.to_path_buf());
    }
    state.open_file(path);
}

/// Opens what a launch's argument names, unless the platform also delivers
/// it to the app's file channel ([`forwarded_as_file`]): that channel opens
/// it, and opening both would scan its folder twice and read it twice.
pub fn open_launch_argument(state: &AppState, path: PathBuf) {
    if forwarded_as_file(&path) {
        return;
    }
    open_launch_path(state, path);
}

/// Brings the app's window forward and hands it the keyboard: what a launch
/// the user made means, with a path or without one. `show` restores it when
/// it was minimized; both requests are no-ops while it does not exist yet.
pub fn focus_main_window(state: &AppState) {
    if let Some(window) = state.main_window.borrow().clone() {
        window.show();
        window.focus();
    }
}

/// A later launch of a single-instance app: its command line. A path among
/// the arguments opens as a first launch's would; without one the window
/// comes forward.
pub fn open_forwarded_launch(state: &AppState, launch: &SecondInstance) {
    focus_main_window(state);
    let cwd = (!launch.cwd.is_empty()).then(|| Path::new(launch.cwd.as_str()));
    if let Some(path) = launch_path(launch.args.iter(), cwd) {
        open_launch_argument(state, path);
    }
}

/// The files the system opens the app with: at launch, from Open With, or
/// forwarded from a later launch.
pub fn open_forwarded_files(state: &AppState, files: &[PathBuf]) {
    focus_main_window(state);
    for path in files {
        open_launch_path(state, path.clone());
    }
}

/// Hears what later launches and the system hand the running window, for as
/// long as the root lives: the second launch's command line, the files opened
/// with the app, and the platform's reopen (a Dock icon press, a relaunch),
/// which brings the window forward.
pub fn forwarded(state: AppState) {
    let launch_state = state.clone();
    spawn(async move {
        loop {
            let launch = next_second_instance().await;
            open_forwarded_launch(&launch_state, &launch);
        }
    });
    let files_state = state.clone();
    spawn(async move {
        loop {
            let files = next_open_files().await;
            open_forwarded_files(&files_state, &files);
        }
    });
    let reopen_state = state;
    nsh_core::element::desktop::on_reopen(move || focus_main_window(&reopen_state));
}
