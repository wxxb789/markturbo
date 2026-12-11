//! Launch intake: what MarkTurbo opens, and the paths that reach a running
//! window.
//!
//! A file the system opens the app with — a double click, Open With, a path on
//! a later launch — arrives as a `file:` URL (`nsh.json` `fileTypes`) and the
//! core hands it over as absolute paths (`next_open_files`); a later launch's
//! command line arrives whole (`next_second_instance`). Both go through
//! [`open_launch_path`], the folder-and-document logic the first launch's
//! argument uses, so one file opens one way whichever launch named it.

use std::path::{Path, PathBuf};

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

/// The path a later launch names: its first argument that is not a flag, a
/// relative one resolved against the directory the launch was started in.
/// The platform forwards the whole command line, so a flag before the file is
/// not the file.
pub fn launch_path(args: &[String], cwd: &str) -> Option<PathBuf> {
    let cwd = (!cwd.is_empty()).then(|| Path::new(cwd));
    args.iter()
        .filter(|arg| !arg.is_empty() && !arg.starts_with('-'))
        .map(|arg| {
            let path = PathBuf::from(arg);
            match cwd {
                Some(cwd) if path.is_relative() => cwd.join(path),
                _ => path,
            }
        })
        .next()
}

/// Opens the file or folder a launch names, as the first launch's argument
/// is opened: a folder becomes the workspace; a file's folder is opened and
/// the file with it, which activates the tab already showing it. A path that
/// is not a readable document reaches the same "Open failed" notice a first
/// launch's does.
pub fn open_launch_path(state: &AppState, path: PathBuf) {
    if path.is_dir() {
        state.open_folder(path);
        return;
    }
    if let Some(parent) = path.parent() {
        state.open_folder(parent.to_path_buf());
    }
    state.open_file(path);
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
    if let Some(path) = launch_path(&launch.args, &launch.cwd) {
        open_launch_path(state, path);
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

    use super::{file_types, launch_path, single_instance};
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
        assert_eq!(
            launch_path(&["--wait".to_owned(), "notes.md".to_owned()], cwd),
            Some(std::path::Path::new(cwd).join("notes.md")),
            "the file after a flag is the one to open, relative to the launch"
        );
        let absolute = std::path::Path::new(cwd).join("sub").join("plan.md");
        assert_eq!(
            launch_path(&[absolute.display().to_string()], cwd),
            Some(absolute),
            "an absolute argument is the path"
        );
        assert_eq!(launch_path(&[], cwd), None, "no argument names nothing");
        assert_eq!(
            launch_path(&["--new-window".to_owned()], cwd),
            None,
            "flags name no path"
        );
        assert_eq!(
            launch_path(&["".to_owned()], cwd),
            None,
            "an empty argument names no path"
        );
        assert_eq!(
            launch_path(&["notes.md".to_owned()], ""),
            Some(std::path::PathBuf::from("notes.md")),
            "without a launch directory the argument stays as it came"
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

    fn fixture(key: &'static str, name: &'static str, text: &str) -> std::path::PathBuf {
        crate::ui::test_support::probe_file(key, name, || text.to_owned())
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

    #[test]
    fn a_second_launch_with_a_document_opens_it() {
        let document = fixture("launch-open", "forwarded.md", "# Forwarded\n");
        let mut app = probe_app();
        assert!(!shows_text(&app, "forwarded.md"), "nothing is open yet");

        send(
            &app,
            SecondInstance::new(vec![document.display().to_string()], ""),
        );
        wait_for_active(&mut app, "Some(1)");
        assert!(
            shows_text(&app, "forwarded.md"),
            "the forwarded document is open: {:?}",
            app.screen().texts()
        );
    }

    #[test]
    fn a_second_launch_of_a_missing_document_reports_it_and_opens_nothing() {
        let mut app = probe_app();
        let missing = std::path::Path::new("no-such-folder").join("absent.md");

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
        assert!(
            shows_text(&app, "active: None"),
            "no tab opened for the missing document: {:?}",
            app.screen().texts()
        );
    }

    #[test]
    fn a_second_launch_of_an_open_document_activates_its_tab() {
        let first = fixture("launch-first", "first.md", "# First\n");
        let second = fixture("launch-second", "second.md", "# Second\n");
        let mut app = probe_app();
        send_file(&app, &first);
        wait_for_active(&mut app, "Some(1)");
        send_file(&app, &second);
        wait_for_active(&mut app, "Some(2)");

        send(
            &app,
            SecondInstance::new(vec![first.display().to_string()], ""),
        );
        wait_for_active(&mut app, "Some(1)");
        assert!(
            shows_text(&app, r#"tabs: ["first.md", "second.md"]"#),
            "the forwarded path reuses the open tab: {:?}",
            app.screen().texts()
        );
    }

    #[test]
    fn the_files_the_system_opens_arrive_as_documents() {
        let document = fixture("launch-files", "system.md", "# System\n");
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
