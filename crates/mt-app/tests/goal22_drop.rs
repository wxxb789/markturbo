//! Goal 22, lane 22-B: files and folders dropped on the window.
//!
//! The drop screen says only what a drag's names confirm; a drop opens each
//! supported document in order (the last one active), makes the last folder
//! the workspace while open tabs stay open, and reports what it skipped in
//! one count notice that names no paths. Both drop forms appear: with a
//! position (`FileDropAt`) and without one (Windows' `FileDrop`).

use std::path::Path;
use std::time::Duration;

use nsh_core::{
    EventKind, EventPayload, MountItem, NodeId,
    animation::{AnimationOp, AnimationProp, Driver},
    element::{Idiom, Os},
};
use nsh_testing::{Headless, Screen};

mod support;

fn file_uri(path: &Path) -> String {
    url::Url::from_file_path(path)
        .expect("an absolute file path")
        .to_string()
}

fn folder_uri(path: &Path) -> String {
    url::Url::from_directory_path(path)
        .expect("an absolute directory path")
        .to_string()
}

/// The app, with `MARKTURBO_OPEN` pointed at `open` when there is one.
fn start(fixture: &support::AppFixture, open: Option<&Path>) -> Headless {
    let start = support::Start::new().os(Os::Windows).idiom(Idiom::Desktop);
    match open {
        Some(path) => fixture.start_with(start.open(path)),
        None => fixture.start_with(start.clear_open()),
    }
}

/// The first view with test id `id`, as laid out.
fn node_id(app: &Headless, id: &str) -> NodeId {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no `{id}` on screen: {:?}", app.screen().texts()))
        .id
}

/// The open tabs the sidebar lists: one close affordance per open row — the
/// tree marks an open file's row, and the outside and unlisted groups list
/// their tabs. These tests run with the sidebar open, where every tab has its
/// row; the collapsed strip's ticks are not part of the count.
fn open_tabs(app: &Headless) -> usize {
    app.screen().count("id:rail-close").expect("selector")
}

/// The name the title row shows for the active tab.
fn active_title(screen: &Screen) -> Option<String> {
    screen
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("title-file-name"))
        .and_then(|node| node.text)
        .map(|text| text.text.text.clone())
}

/// One raw event on the shell, as a platform would deliver it.
fn dispatch(app: &mut Headless, kind: EventKind, payload: EventPayload) {
    let id = node_id(app, "shell");
    let engine = app.engine().control();
    engine.dispatch_event(id, kind, payload);
    let (send, receive) = std::sync::mpsc::channel();
    engine.flush(move |_| {
        let _ = send.send(());
    });
    receive
        .recv_timeout(Duration::from_secs(5))
        .expect("the event flushed");
    app.catch_up();
}

fn drag_enter(app: &mut Headless, uris: Vec<String>) {
    dispatch(app, EventKind::FileDragEnter, EventPayload::FileDrop(uris));
}

fn drag_leave(app: &mut Headless) {
    dispatch(app, EventKind::FileDragLeave, EventPayload::None);
}

#[cfg(windows)]
fn symlink_file(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

#[cfg(unix)]
fn symlink_file(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// The 8.3 short spelling of `path`, when the volume keeps one: another
/// spelling of the same filesystem object, which `canonicalize` returns in
/// its long form.
#[cfg(windows)]
fn short_path(path: &Path) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetShortPathNameW(long: *const u16, short: *mut u16, len: u32) -> u32;
    }

    let long: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut short = vec![0u16; 260];
    loop {
        // SAFETY: `long` is NUL-terminated and `short` is a live buffer whose
        // capacity is passed in.
        let written =
            unsafe { GetShortPathNameW(long.as_ptr(), short.as_mut_ptr(), short.len() as u32) };
        if written == 0 {
            return None;
        }
        if written < short.len() as u32 {
            short.truncate(written as usize);
            return Some(std::ffi::OsString::from_wide(&short).into());
        }
        short.resize(written as usize + 1, 0);
    }
}

/// The animation graph items of every view, recorded as the batches come: the
/// drop screen's own view id is only known while it is up, so the bindings it
/// declared are resolved after the fact.
#[derive(Default)]
struct ScreenBindings {
    bindings: Vec<(NodeId, AnimationProp, NodeId)>,
    sets: Vec<(NodeId, f32)>,
    starts: Vec<(NodeId, f32)>,
}

impl ScreenBindings {
    fn offsets(&self, translate: NodeId) -> Vec<f32> {
        self.sets
            .iter()
            .filter(|(node, _)| *node == translate)
            .map(|(_, value)| *value)
            .collect()
    }

    fn starts_to(&self, translate: NodeId) -> Vec<f32> {
        self.starts
            .iter()
            .filter(|(node, _)| *node == translate)
            .map(|(_, value)| *value)
            .collect()
    }

    /// The value node `view` binds to a translation, as mounted.
    fn translate_of(&self, view: NodeId) -> Option<NodeId> {
        self.bindings
            .iter()
            .find(|(id, prop, _)| *id == view && matches!(prop, AnimationProp::Transform(_)))
            .map(|(_, _, node)| *node)
    }

    /// The value node `view` binds to its opacity, as mounted.
    fn opacity_of(&self, view: NodeId) -> Option<NodeId> {
        self.bindings
            .iter()
            .find(|(id, prop, _)| *id == view && matches!(prop, AnimationProp::Opacity))
            .map(|(_, _, node)| *node)
    }

    fn observe(app: &mut Headless) -> std::sync::Arc<std::sync::Mutex<ScreenBindings>> {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(ScreenBindings::default()));
        let recorded = seen.clone();
        app.observe(move |_, batch| {
            let mut seen = recorded.lock().unwrap();
            for item in &batch.items {
                match item {
                    MountItem::AnimationBindings { id, bindings } => {
                        for (prop, node) in bindings {
                            seen.bindings.push((*id, *prop, *node));
                        }
                    }
                    MountItem::Animation(AnimationOp::Set { node, value }) => {
                        seen.sets.push((*node, *value));
                    }
                    MountItem::Animation(AnimationOp::Start {
                        node,
                        driver: Driver::Timing { to, .. },
                        ..
                    }) => {
                        seen.starts.push((*node, *to));
                    }
                    _ => {}
                }
            }
        });
        seen
    }
}

fn a_link_to_an_open_target_focuses_its_tab(fixture: &support::AppFixture, workspace: &Path) {
    let target = workspace.join("real.md");
    std::fs::write(&target, "# Real\n").expect("write the target");
    let other = workspace.join("other.md");
    std::fs::write(&other, "# Other\n").expect("write other.md");
    let link = workspace.join("link.md");
    if let Err(error) = symlink_file(&target, &link) {
        eprintln!("skipping file-symlink test: {error}");
        return;
    }

    let mut app = start(fixture, Some(workspace));
    app.wait_for("id:workspace-home")
        .expect("the workspace home");
    app.press("id:workspace-home >> label:real.md")
        .expect("open the target");
    app.wait_for("text:# Real").expect("the target document");
    assert_eq!(open_tabs(&app), 1, "the target is one tab");

    // A second, unrelated document is active, so the link's open must move
    // focus back to the target to pass.
    app.press("id:sidebar-tree >> role:button[other.md]")
        .expect("open the other document");
    support::wait_for_marker(
        &mut app,
        "the other document is active",
        Duration::from_secs(20),
        |screen| active_title(screen).as_deref() == Some("other.md"),
    );
    assert_eq!(open_tabs(&app), 2, "the other document is its own tab");

    app.drop_files("id:shell", vec![file_uri(&link)])
        .expect("drop the link");
    support::wait_for_marker(
        &mut app,
        "the drop focuses the target's tab",
        Duration::from_secs(20),
        |screen| active_title(screen).as_deref() == Some("real.md"),
    );
    assert_eq!(
        open_tabs(&app),
        2,
        "a link to an open target focuses its tab: {:?}",
        app.screen().texts()
    );

    app.press("id:sidebar-tree >> role:button[other.md]")
        .expect("activate the other document");
    support::wait_for_marker(
        &mut app,
        "the other document is active again",
        Duration::from_secs(20),
        |screen| active_title(screen).as_deref() == Some("other.md"),
    );
    app.press("id:sidebar-tree >> role:button[link.md]")
        .expect("open the link from the sidebar");
    support::wait_for_marker(
        &mut app,
        "the tree press focuses the target's tab",
        Duration::from_secs(20),
        |screen| active_title(screen).as_deref() == Some("real.md"),
    );
    assert_eq!(
        open_tabs(&app),
        2,
        "opening the link's own row keeps its tab: {:?}",
        app.screen().texts()
    );
}

#[path = "goal22_drop/identity_and_supersede.rs"]
mod identity_and_supersede;
#[path = "goal22_drop/overlay_and_guards.rs"]
mod overlay_and_guards;
