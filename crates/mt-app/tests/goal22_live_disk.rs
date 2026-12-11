//! Goal 22, lane 22-B: live disk changes without locks.
//!
//! A clean document reloads from disk with a quiet notice, a dirty one raises
//! the conflict banner at once, the app's own save is never an external
//! change, a delete raises the Save As banner and an older read never clears
//! it, a file opened with no workspace is still watched, a workspace with no
//! tabs keeps its tree current, and a symbolic link's target outside the
//! workspace is watched through the link.

use std::path::Path;
use std::time::Duration;

use nsh_core::element::{Idiom, Os};
use nsh_core::{
    MountItem, NodeId,
    animation::{AnimationOp, AnimationProp, Driver},
};
use nsh_testing::{Headless, Screen};

mod support;

use support::wait_for_marker;

const EDITOR: &str = "label:Markdown source";

fn file_uri(path: &Path) -> String {
    url::Url::from_file_path(path)
        .expect("an absolute file path")
        .to_string()
}

/// The app with `MARKTURBO_OPEN` pointed at `open` (a folder or a file).
fn start(fixture: &support::AppFixture, open: Option<&Path>) -> Headless {
    let start = support::Start::new().os(Os::Windows).idiom(Idiom::Desktop);
    match open {
        Some(path) => fixture.start_with(start.open(path)),
        None => fixture.start_with(start.clear_open()),
    }
}

/// A workspace with no tab open: its home lists the tree, which proves the
/// folder committed (and therefore that the recursive watch is installed)
/// before the test writes anything.
fn start_workspace(fixture: &support::AppFixture, workspace: &Path) -> Headless {
    let mut app = start(fixture, Some(workspace));
    app.wait_for("id:workspace-home")
        .expect("the workspace home");
    app
}

fn open_from_home(app: &mut Headless, name: &str) {
    // The sidebar lists the same file with the same label; the workspace home
    // is the surface this helper opens from.
    app.press(&format!("id:workspace-home >> label:{name}"))
        .unwrap_or_else(|why| panic!("open `{name}` from the workspace home: {why}"));
    app.wait_for(EDITOR).expect("the source editor");
}

fn shows(screen: &Screen, text: &str) -> bool {
    screen
        .texts()
        .iter()
        .any(|shown| shown.trim() == text || shown.contains(text))
}

/// Pump frames until `deadline` of real time passed, so real-clock work (the
/// watcher's debouncer) lands while the app keeps ticking.
fn pump_for(app: &mut Headless, duration: Duration) {
    let deadline = std::time::Instant::now() + duration;
    while std::time::Instant::now() < deadline {
        let _ = app.next_change(Duration::from_millis(25));
    }
}

fn wait_for_text(app: &mut Headless, text: &str, what: &str) {
    wait_for_marker(app, what, Duration::from_secs(20), |screen| {
        shows(screen, text)
    });
}

/// Whether the sidebar lists `name` as a tree row.
fn tree_lists(screen: &Screen, name: &str) -> bool {
    screen
        .matches(&format!("id:sidebar-file >> text:{name}"))
        .unwrap_or(false)
}

/// The laid-out view with test id `id`.
fn node_id(app: &Headless, id: &str) -> NodeId {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no `{id}` on screen: {:?}", app.screen().texts()))
        .id
}

/// The clean-reload slip's own animation values (`ui/document.rs`): the text
/// arrives 6 points off its place and at part ink, and settles to both at
/// once. Its nodes are the ones a batch sets to these values, so the test
/// reads the graph the screen is drawn from, not a rendered frame.
const SLIP_OFFSET_PX: f32 = 6.0;
const SLIP_DIM: f32 = 0.35;

#[derive(Default)]
struct SlipMarks {
    sets: Vec<(NodeId, f32)>,
    starts: Vec<(NodeId, f32)>,
    created: Vec<(NodeId, f32)>,
    bindings: Vec<(NodeId, AnimationProp, NodeId)>,
}

impl SlipMarks {
    fn observe(app: &mut Headless) -> std::sync::Arc<std::sync::Mutex<SlipMarks>> {
        let marks = std::sync::Arc::new(std::sync::Mutex::new(SlipMarks::default()));
        let recorded = marks.clone();
        app.observe(move |_, batch| {
            let mut marks = recorded.lock().unwrap();
            for item in &batch.items {
                match item {
                    MountItem::Animation(AnimationOp::Set { node, value }) => {
                        marks.sets.push((*node, *value));
                    }
                    MountItem::Animation(AnimationOp::Start {
                        node,
                        driver: Driver::Timing { to, .. },
                        ..
                    }) => {
                        marks.starts.push((*node, *to));
                    }
                    MountItem::Animation(AnimationOp::CreateValue { node, value }) => {
                        marks.created.push((*node, *value));
                    }
                    MountItem::AnimationBindings { id, bindings } => {
                        for (prop, node) in bindings {
                            marks.bindings.push((*id, *prop, *node));
                        }
                    }
                    _ => {}
                }
            }
        });
        marks
    }

    /// The value node a batch set to `value`, when one did.
    fn node_set_to(&self, value: f32) -> Option<NodeId> {
        self.sets
            .iter()
            .find(|(_, set)| *set == value)
            .map(|(node, _)| *node)
    }

    /// The value node the reduced-motion fade set to [`SLIP_DIM`], once its
    /// tween to full ink was also seen.
    fn faded_in(&self) -> Option<NodeId> {
        let ink = self.node_set_to(SLIP_DIM)?;
        self.starts_to(ink, 1.0).then_some(ink)
    }

    /// The value node `view` binds to a horizontal translation, as mounted.
    fn translate_of(&self, view: NodeId) -> Option<NodeId> {
        self.bindings
            .iter()
            .find(|(id, prop, _)| *id == view && matches!(prop, AnimationProp::Transform(_)))
            .map(|(_, _, node)| *node)
    }

    /// The initial value a node was created with, when it was created.
    fn created_for(&self, node: NodeId) -> Option<f32> {
        self.created
            .iter()
            .find(|(created, _)| *created == node)
            .map(|(_, value)| *value)
    }

    fn starts_to(&self, node: NodeId, to: f32) -> bool {
        self.starts
            .iter()
            .any(|(started, value)| *started == node && *value == to)
    }

    fn starts_on(&self, node: NodeId) -> bool {
        self.starts.iter().any(|(started, _)| *started == node)
    }
}

#[cfg(windows)]
fn symlink_file(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

#[cfg(unix)]
fn symlink_file(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// The linked document and its target, or a skip when this machine cannot
/// create file symbolic links.
fn linked_document(workspace: &Path, outside: &Path) -> Option<std::path::PathBuf> {
    let target = outside.join("target.md");
    std::fs::write(&target, "# Target one\n").expect("write the target");
    let link = workspace.join("link.md");
    if let Err(error) = symlink_file(&target, &link) {
        eprintln!("skipping file-symlink test: {error}");
        return None;
    }
    Some(target)
}

// Make `dir` keep `Plan.md` and `plan.md` apart, where the platform and the
// filesystem allow it; a filesystem that folds them reports false and the
// caller skips its case-only test.
fn enable_case_sensitive_directory(dir: &Path) -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("fsutil")
            .arg("file")
            .arg("setCaseSensitiveInfo")
            .arg(dir)
            .arg("enable")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        true
    }
}

#[path = "goal22_live_disk/races_and_watches.rs"]
mod races_and_watches;
#[path = "goal22_live_disk/reloads_and_links.rs"]
mod reloads_and_links;
