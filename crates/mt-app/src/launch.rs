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

use nsh_core::{file_type::FileType, prelude::*, single_instance::SecondInstance};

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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use mt_core::{DocType, MARKDOWN_EXTENSIONS};
    use nsh_core::{
        prelude::*,
        single_instance::SecondInstance,
        url_scheme::{self, AppLinks},
    };
    use nsh_testing::{Headless, Screen};

    use super::{file_types, forwarded_as_file, launch_parent, launch_path, single_instance};
    use crate::state::AppState;

    #[test]
    fn the_manifest_declares_the_markdown_documents_the_app_recognizes() {
        let types = file_types();
        assert_eq!(types.len(), 1, "one file type: Markdown");
        let markdown = &types[0];
        assert_eq!(markdown.name, "Markdown");
        assert_eq!(markdown.role, nsh_core::file_type::FileTypeRole::Editor);
        assert_eq!(
            markdown.extensions, MARKDOWN_EXTENSIONS,
            "the file type claims the extensions DocType::of reads as Markdown"
        );
        for extension in MARKDOWN_EXTENSIONS {
            let path = std::path::PathBuf::from(format!("notes.{extension}"));
            assert_eq!(
                DocType::of(&path),
                DocType::Markdown,
                "`{extension}` is a Markdown document the app opens"
            );
            assert!(markdown.matches(&path), "`{extension}` is a file to open");
        }
        assert!(single_instance(), "the manifest asks for one instance");
    }

    #[test]
    fn a_forwarded_launch_names_its_first_non_flag_argument() {
        let cwd = if cfg!(windows) { "C:\\vault" } else { "/vault" };
        let root = std::path::Path::new(cwd);
        assert_eq!(
            launch_path(["--wait", "notes.md"], Some(root)),
            Some(root.join("notes.md")),
            "the file after a flag is the one to open, relative to the launch"
        );
        let absolute = root.join("sub").join("plan.md");
        assert_eq!(
            launch_path([absolute.to_string_lossy().into_owned()], Some(root)),
            Some(absolute),
            "an absolute argument is the path"
        );
        assert_eq!(
            launch_path(Vec::<String>::new(), Some(root)),
            None,
            "no argument names nothing"
        );
        assert_eq!(
            launch_path(["--new-window"], Some(root)),
            None,
            "flags name no path"
        );
        assert_eq!(
            launch_path([""], Some(root)),
            None,
            "an empty argument names no path"
        );
        assert_eq!(
            launch_path(["notes.md"], None),
            Some(std::path::PathBuf::from("notes.md")),
            "without a launch directory the argument stays as it came"
        );
    }

    #[test]
    fn a_bare_file_name_names_no_folder_to_open() {
        assert_eq!(
            launch_parent(std::path::Path::new("notes.md")),
            None,
            "a bare file name has no folder of its own; it must not scan `\"\"`"
        );
        let relative = std::path::Path::new("vault").join("notes.md");
        assert_eq!(
            launch_parent(&relative),
            Some(std::path::Path::new("vault")),
            "a relative path opens its folder"
        );
        let absolute = std::env::temp_dir().join("notes.md");
        assert_eq!(
            launch_parent(&absolute),
            Some(std::env::temp_dir().as_path()),
            "an absolute path opens its folder"
        );
    }

    #[test]
    fn an_argument_the_file_channel_forwards_is_left_to_it() {
        let folder = tempfile::tempdir().expect("launch folder");
        let document = folder.path().join("notes.md");
        std::fs::write(&document, "# Notes\n").expect("write the document");
        let plain = folder.path().join("notes.txt");
        std::fs::write(&plain, "plain").expect("write a type the app does not open");
        let missing = folder.path().join("missing.md");

        assert_eq!(
            forwarded_as_file(&document),
            super::forwards_file_arguments(),
            "an existing file of a declared type is also the file channel's, \
             where the platform forwards file arguments"
        );
        assert!(
            !forwarded_as_file(&plain),
            "an undeclared type reaches the app on the command line only"
        );
        assert!(
            !forwarded_as_file(&missing),
            "a missing file is never forwarded as a file"
        );
        assert!(
            !forwarded_as_file(folder.path()),
            "a folder is no file to forward"
        );
    }

    #[test]
    fn the_native_root_claims_the_file_scheme_files_arrive_as() {
        let root = super::root();
        assert_eq!(
            root.url_schemes_ref(),
            [nsh_core::file_type::FILE_SCHEME],
            "a file the system opens the app with is a `file:` URL the core lets through"
        );
    }

    /// The app's real launch intake over the probe's state: later launches,
    /// system-opened files and the platform's reopen.
    #[component]
    fn LaunchProbe() -> impl IntoElement {
        let state = AppState::new();
        // As `App` does in its window's content: the ref a launch brings
        // forward.
        state
            .main_window
            .borrow_mut()
            .replace(nsh_core::element::desktop::current_window());
        crate::launch::forwarded(state.clone());
        let tabs = state.tabs;
        let active = state.active;
        let status = state.status;
        let root = state.root;
        view()
            .w_full()
            .h(relative(1.0))
            .flex_col()
            .child(
                view()
                    .test_id("probe-minimize")
                    .w(px(8.0))
                    .h(px(8.0))
                    .on_press(|| nsh_core::element::desktop::current_window().minimize()),
            )
            .child(text(move || {
                let titles: Vec<String> =
                    tabs.with(|tabs| tabs.iter().map(|tab| tab.title.to_string()).collect());
                format!("active: {:?} tabs: {titles:?}", active.get())
            }))
            .child(text(move || {
                format!("status: {}", status.with(|status| status.text.to_string()))
            }))
            .child(text(move || {
                let name = root
                    .with(|root| {
                        root.as_ref()
                            .and_then(|root| root.file_name())
                            .map(|name| name.to_string_lossy().into_owned())
                    })
                    .unwrap_or_else(|| "none".to_owned());
                format!("root: {name}")
            }))
    }

    fn probe_app() -> Headless {
        let mut links = AppLinks::default();
        links.set_schemes([nsh_core::file_type::FILE_SCHEME]);
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LaunchProbe>().links(links));
        config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
        config.environment.os = nsh_core::platform::Os::Windows;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).expect("start the launch probe");
        app.set_viewport(nsh_core::Size::new(Points(900.0), Points(600.0)))
            .expect("the probe's window");
        app.wait_for("id:probe-minimize").expect("the probe mounts");
        app
    }

    /// Waits until the probe's line reads `want` after `active:`.
    fn wait_for_active(app: &mut Headless, want: &str) {
        let prefix = format!("active: {want} ");
        app.wait_until(
            &format!("the active tab to be {want}"),
            Duration::from_secs(5),
            |screen: &Screen| screen.texts().iter().any(|text| text.starts_with(&prefix)),
        )
        .unwrap_or_else(|why| {
            panic!("{why}: the probe reads {:?}", app.screen().texts());
        });
    }

    /// Whether the probe's lines hold `want` anywhere.
    fn shows_text(app: &Headless, want: &str) -> bool {
        app.screen().texts().iter().any(|text| text.contains(want))
    }

    fn send(app: &Headless, launch: SecondInstance) {
        app.engine().control().dispatch_event(
            nsh_core::ROOT_ID,
            nsh_core::EventKind::SecondInstance,
            launch.to_payload(),
        );
    }

    fn send_file(app: &Headless, path: &std::path::Path) {
        let url = url::Url::from_file_path(path).expect("a file URL");
        app.engine().control().dispatch_event(
            nsh_core::ROOT_ID,
            nsh_core::EventKind::UrlScheme,
            nsh_core::EventPayload::Map(vec![(
                url_scheme::URL,
                nsh_core::PayloadValue::Str(url.to_string()),
            )]),
        );
    }

    /// A later launch naming `path`, as Windows and Linux report one: the
    /// command line [(`EventKind::SecondInstance`)] and, for a file of a
    /// declared type, the same file as a system-opened one.
    fn relaunch(app: &Headless, path: &std::path::Path) {
        send(
            app,
            SecondInstance::new(vec![path.display().to_string()], ""),
        );
        if path.is_file() {
            send_file(app, path);
        }
    }

    /// A folder of documents and the file `name` in it, kept alive by the
    /// returned directory.
    fn launch_folder(name: &str, text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let folder = tempfile::tempdir().expect("launch folder");
        let path = folder.path().join(name);
        std::fs::write(&path, text).expect("write the launched document");
        (folder, path)
    }

    #[test]
    fn a_relaunch_with_a_document_opens_it_once() {
        let (folder, document) = launch_folder("forwarded.md", "# Forwarded\n");
        let mut app = probe_app();
        assert!(!shows_text(&app, "forwarded.md"), "nothing is open yet");

        relaunch(&app, &document);
        wait_for_active(&mut app, "Some(1)");
        assert!(
            shows_text(&app, "forwarded.md"),
            "the forwarded document is open: {:?}",
            app.screen().texts()
        );
        assert!(
            shows_text(&app, r#"tabs: ["forwarded.md"]"#),
            "one tab, opened once: {:?}",
            app.screen().texts()
        );
        assert!(
            !crate::test_vault::open_superseded(folder.path()),
            "the launch scans its folder once, not twice"
        );
        assert!(
            !crate::test_vault::duplicate_open_focused(&document),
            "the launch reads its document once"
        );
    }

    #[test]
    fn a_second_launch_of_a_missing_document_reports_it_and_opens_nothing() {
        let (folder, missing) = launch_folder("present.md", "# Present\n");
        let missing = missing.with_file_name("absent.md");
        let mut app = probe_app();

        send(
            &app,
            SecondInstance::new(vec![missing.display().to_string()], ""),
        );
        app.wait_until(
            "the failed open to be reported",
            Duration::from_secs(5),
            |screen: &Screen| {
                screen
                    .texts()
                    .iter()
                    .any(|text| text.starts_with("status: Open failed"))
            },
        )
        .unwrap_or_else(|why| panic!("{why}: the probe reads {:?}", app.screen().texts()));
        // Wait for the folder's own scan to commit: its success line must not
        // replace the failure the read reported (the launch's folder is
        // context, opened without a notice of its own).
        let name = folder
            .path()
            .file_name()
            .expect("a folder name")
            .to_string_lossy()
            .into_owned();
        app.wait_until(
            "the folder to become the workspace",
            Duration::from_secs(5),
            |screen: &Screen| {
                screen
                    .texts()
                    .iter()
                    .any(|text| text == &format!("root: {name}"))
            },
        )
        .unwrap_or_else(|why| panic!("{why}: the probe reads {:?}", app.screen().texts()));
        assert!(
            !shows_text(&app, "status: Opened"),
            "the folder scan replaced the failed document's notice: {:?}",
            app.screen().texts()
        );
        assert!(
            shows_text(&app, "active: None"),
            "no tab opened for the missing document: {:?}",
            app.screen().texts()
        );
    }

    #[test]
    fn a_second_launch_of_an_open_document_activates_its_tab() {
        let (folder, first) = launch_folder("first.md", "# First\n");
        let second = folder.path().join("second.md");
        std::fs::write(&second, "# Second\n").expect("write the second document");
        let mut app = probe_app();
        relaunch(&app, &first);
        wait_for_active(&mut app, "Some(1)");
        relaunch(&app, &second);
        wait_for_active(&mut app, "Some(2)");

        relaunch(&app, &first);
        wait_for_active(&mut app, "Some(1)");
        assert!(
            shows_text(&app, r#"tabs: ["first.md", "second.md"]"#),
            "the forwarded path reuses the open tab: {:?}",
            app.screen().texts()
        );
        assert!(
            !crate::test_vault::open_superseded(folder.path()),
            "no relaunch scans the folder a second time"
        );
        assert!(
            !crate::test_vault::duplicate_open_focused(&first),
            "an open document is activated without another read"
        );
    }

    #[test]
    fn a_later_launch_naming_a_folder_opens_it() {
        let (folder, _) = launch_folder("note.md", "# Note\n");
        let mut app = probe_app();

        send(
            &app,
            SecondInstance::new(vec![folder.path().display().to_string()], ""),
        );
        let name = folder
            .path()
            .file_name()
            .expect("a folder name")
            .to_string_lossy()
            .into_owned();
        app.wait_until(
            "the launched folder to become the workspace",
            Duration::from_secs(5),
            |screen: &Screen| {
                screen
                    .texts()
                    .iter()
                    .any(|text| text == &format!("root: {name}"))
            },
        )
        .unwrap_or_else(|why| panic!("{why}: the probe reads {:?}", app.screen().texts()));
        assert!(
            shows_text(&app, "status: Opened"),
            "the user asked for the folder, so its notice is theirs: {:?}",
            app.screen().texts()
        );
    }

    #[test]
    fn the_files_the_system_opens_arrive_as_documents() {
        let (_folder, document) = launch_folder("system.md", "# System\n");
        let mut app = probe_app();
        send_file(&app, &document);
        wait_for_active(&mut app, "Some(1)");
        assert!(
            shows_text(&app, "system.md"),
            "the file the system opened is on screen: {:?}",
            app.screen().texts()
        );
    }

    #[test]
    fn a_launch_without_a_path_brings_a_minimized_window_forward() {
        let mut app = probe_app();
        app.press("id:probe-minimize").expect("minimize the window");
        app.settle();
        assert!(
            app.window_state("main")
                .expect("the main window")
                .expect("open")
                .minimized,
            "the probe minimized the window"
        );

        send(&app, SecondInstance::new(Vec::new(), ""));
        app.settle();
        let state = app
            .window_state("main")
            .expect("the main window")
            .expect("open");
        assert!(
            state.focused && !state.minimized,
            "a launch without a path brings the window forward: {state:?}"
        );
    }
}
