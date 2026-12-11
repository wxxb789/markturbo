//! The Shoji sidebar and view track, exercised through the mounted app.

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use mt_app::ui::{motion, tokens};
use nsh_core::{
    AccessibilityRole, Bounds, Command, EventKind, EventPayload, MountItem, NodeId, PayloadValue,
    Point, PointerType, ROOT_ID, Size, TouchEvent, TouchPhase, TouchPoint,
    animation::{AnimationOp, AnimationProp, Animator, Driver},
    geometry::{point, px},
    keymap::{Keymap, Keystroke},
    platform::{Idiom, Os},
};
use nsh_engine::Points;
use nsh_testing::{DragOptions, Headless, LayoutNode, Screen};

mod support;

const WAIT: Duration = Duration::from_secs(5);
const WIDE: Size<Points> = Size::new(Points(1440.0), Points(900.0));
const NARROW: Size<Points> = Size::new(Points(900.0), Points(700.0));
const COLLAPSED: f32 = 44.0;
const EDIT: &str = "View: Edit — switch to Split";
const SPLIT: &str = "View: Split — switch to Preview";
const PREVIEW: &str = "View: Preview — switch to Edit";
const DIVIDER: &str = "id:stage-divider";

struct Fixture {
    env: support::AppFixture,
    dir: tempfile::TempDir,
    open: PathBuf,
}

impl Fixture {
    fn new(startup: &str, body: &str) -> Self {
        let env = support::AppFixture::new();
        let dir = tempfile::tempdir().expect("test directory");
        let open = dir.path().join(startup);
        std::fs::create_dir_all(open.parent().expect("document directory"))
            .expect("create document directory");
        std::fs::write(&open, body).expect("write Markdown fixture");
        Self { env, dir, open }
    }

    fn notes() -> Self {
        Self::new("workspace/notes.md", "# Notes\n")
    }

    fn write(&self, relative: &str, body: &str) -> PathBuf {
        let path = self.dir.path().join(relative);
        std::fs::create_dir_all(path.parent().expect("document directory"))
            .expect("create document directory");
        std::fs::write(&path, body).expect("write Markdown fixture");
        path
    }

    fn start(&self, reduce_motion: bool) -> Headless {
        let start = support::Start::new()
            .os(Os::Windows)
            .idiom(Idiom::Desktop)
            .manual_clock()
            .open(&self.open)
            .without_viewport_step();
        let start = if reduce_motion {
            start.reduce_motion()
        } else {
            start
        };
        self.env.start_with(start)
    }

    fn start_in(&self, viewport: Size<Points>) -> Headless {
        let mut app = self.start(false);
        open_document_at(&mut app, viewport);
        app
    }
}

fn open_document_at(app: &mut Headless, viewport: Size<Points>) {
    // Until the app's own window mounts, Headless would resize its hidden host.
    app.wait_for("id:title-view").expect("mount the app window");
    app.set_viewport(viewport).expect("set the viewport");
    app.wait_until("workspace fills the requested viewport", WAIT, |screen| {
        node(screen, "workspace")
            .is_some_and(|workspace| workspace.bounds.size.width == viewport.width)
    })
    .expect("resize the visible app window");
    app.wait_for("id:source-editor").expect("open the document");
}

fn node(screen: &Screen, id: &str) -> Option<LayoutNode> {
    screen
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(id))
}

fn bounds(screen: &Screen, id: &str) -> Bounds<Points> {
    node(screen, id)
        .unwrap_or_else(|| panic!("no `{id}` on screen"))
        .bounds
}

fn wait_for_sidebar_width(app: &mut Headless, width: f32) {
    app.wait_until(&format!("sidebar width is {width}"), WAIT, |screen| {
        node(screen, "sidebar").is_some_and(|sidebar| sidebar.bounds.size.width.0 == width)
    })
    .expect("the sidebar reaches its expected width");
}

fn title_is(screen: &Screen, title: &str) -> bool {
    node(screen, "title-file-name")
        .and_then(|node| node.text)
        .is_some_and(|text| text.text.text == title)
}

fn wait_for_title(app: &mut Headless, title: &str) {
    app.wait_until(&format!("active file is {title}"), WAIT, |screen| {
        title_is(screen, title)
    })
    .expect("the title row names the active document");
}

fn assert_row(app: &Headless, selector: &str, id: &str) {
    let screen = app.screen();
    let row = screen.id(selector).expect("the named button exists");
    assert!(
        screen
            .layout_nodes()
            .iter()
            .any(|node| node.id == row && node.test_id.as_deref() == Some(id)),
        "{selector} must be a `{id}` button"
    );
}

fn assert_view(app: &Headless, name: &str) {
    let button = app
        .screen()
        .accessibility(Some("id:title-view"))
        .expect("one view button")
        .expect("the view button is mounted");
    assert_eq!(button.role, Some(AccessibilityRole::Button));
    assert_eq!(button.name, name);
}

fn divider_x(app: &Headless) -> f32 {
    let screen = app.screen();
    bounds(screen, "stage-divider").center().x.0 - bounds(screen, "stage").origin.x.0
}

fn stage_width(app: &Headless) -> f32 {
    bounds(app.screen(), "stage").size.width.0
}

fn assert_stop(app: &Headless, ratio: f32) {
    let actual = divider_x(app);
    let expected = stage_width(app) * ratio;
    assert!(
        (actual - expected).abs() <= 1.0,
        "divider at {actual:.2}, expected {expected:.2} points (stop {ratio})"
    );
}

fn finish_camera(app: &mut Headless) {
    app.run_for(Duration::from_millis(motion::CAMERA_MS as u64 + 32))
        .expect("finish the camera tween");
}

fn touch_path(app: &Headless, id: &str) -> Vec<NodeId> {
    let nodes = app.screen().layout_nodes();
    let node = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no `{id}` to touch"));
    let mut path = vec![node.id];
    let mut parent = node.parent;
    while parent != ROOT_ID && !path.contains(&parent) {
        path.push(parent);
        let Some(node) = nodes.iter().find(|node| node.id == parent) else {
            break;
        };
        parent = node.parent;
    }
    path
}

fn send_touch(app: &mut Headless, phase: TouchPhase, path: &[NodeId], page: Point<Points>) {
    let point = TouchPoint {
        id: 1,
        target: path[0],
        path: if phase == TouchPhase::Start {
            path.to_vec()
        } else {
            Vec::new()
        },
        page,
        location: point(px(0.0), px(0.0)),
        changed: true,
        pointer_type: PointerType::Mouse,
        pressure: TouchPoint::default_pressure(phase, true),
        tilt_x: 0.0,
        tilt_y: 0.0,
        coalesced: Vec::new(),
        eraser: false,
        barrel: false,
    };
    let event = TouchEvent {
        phase,
        timestamp: 0.0,
        points: vec![point],
        activated: None,
        modifiers: nsh_core::keymap::Modifiers::default(),
    };
    let engine = app.engine().control();
    engine.dispatch_event(
        ROOT_ID,
        EventKind::Touch,
        EventPayload::Touch(Box::new(event)),
    );
    let (sent, received) = mpsc::channel();
    engine.flush(move |_| {
        let _ = sent.send(());
    });
    received.recv_timeout(WAIT).expect("apply the touch event");
    app.catch_up();
}

fn step_view(app: &mut Headless) {
    app.press("id:title-view").expect("press the view button");
    finish_camera(app);
}

#[derive(Default)]
struct MountTrace {
    keymap: Option<Arc<Keymap>>,
    bindings: Vec<(NodeId, AnimationProp, u32)>,
    animation: Vec<MountItem>,
}

fn traced_document(fixture: &Fixture, reduce_motion: bool) -> (Headless, Arc<Mutex<MountTrace>>) {
    let mut app = fixture.start(reduce_motion);
    let trace = Arc::new(Mutex::new(MountTrace::default()));
    app.observe({
        let trace = trace.clone();
        move |_, batch| {
            let mut trace = trace.lock().expect("mount trace");
            for item in &batch.items {
                match item {
                    MountItem::Keymap(keymap) => trace.keymap = Some(keymap.clone()),
                    MountItem::AnimationBindings { id, bindings } => trace
                        .bindings
                        .extend(bindings.iter().map(|&(prop, node)| (*id, prop, node))),
                    MountItem::Animation(_) => trace.animation.push(item.clone()),
                    _ => {}
                }
            }
        }
    });
    open_document_at(&mut app, WIDE);
    (app, trace)
}

/// Dispatch the mounted shortcut as the native keymap does, but don't let
/// Headless's normal `press_key` settle advance the manual clock to the stop.
fn dispatch_shortcut(app: &mut Headless, trace: &Mutex<MountTrace>, keys: &str) {
    let stroke = Keystroke::parse(keys, Os::Windows)
        .unwrap_or_else(|why| panic!("`{keys}` is a keystroke: {why}"));
    let id = trace
        .lock()
        .expect("mount trace")
        .keymap
        .as_ref()
        .expect("mounted keymap")
        .bindings()
        .iter()
        .rev()
        .find(|binding| binding.keystroke == stroke)
        .unwrap_or_else(|| panic!("the `{keys}` binding"))
        .id;
    let engine = app.engine().control();
    engine.dispatch_event(
        ROOT_ID,
        EventKind::KeyCommand,
        EventPayload::Value(PayloadValue::Number(f64::from(id))),
    );
    let (sent, received) = mpsc::channel();
    engine.flush(move |_| {
        let _ = sent.send(());
    });
    received.recv_timeout(WAIT).expect("apply the shortcut");
    app.catch_up();
}

fn cycle_without_advancing(app: &mut Headless, trace: &Mutex<MountTrace>) {
    dispatch_shortcut(app, trace, "mod+e");
}

/// The sidebar panel's own opacity.
fn sidebar_opacity(app: &Headless) -> f32 {
    app.screen()
        .view_style("id:sidebar-panel")
        .expect("the sidebar panel selector")
        .expect("the sidebar panel on screen")
        .opacity
}

fn stage_subtree(screen: &Screen) -> HashSet<NodeId> {
    let mut ids = HashSet::new();
    // layout_nodes visits each parent before its children.
    for node in screen.layout_nodes() {
        if node.test_id.as_deref() == Some("stage") || ids.contains(&node.parent) {
            ids.insert(node.id);
        }
    }
    ids
}

fn dock_opacity_animation(app: &Headless, trace: &MountTrace) -> u32 {
    let dock = node(app.screen(), "stage-dock").expect("the dock").id;
    trace
        .bindings
        .iter()
        .rev()
        .find_map(|&(id, prop, animation)| {
            (id == dock && prop == AnimationProp::Opacity).then_some(animation)
        })
        .expect("the dock is bound to an opacity value")
}

fn assert_dock_fade(app: &Headless, trace: &Mutex<MountTrace>, transition: &str) {
    let trace = trace.lock().expect("mount trace");
    let node = dock_opacity_animation(app, &trace);
    // Replay the operations the press emitted against the native animator.
    // Start opaque: without an explicit reset on this press, sampling from
    // the dock's settled opacity would never dip below one.
    let mut animator = Animator::default();
    animator.apply(&MountItem::Animation(AnimationOp::CreateValue {
        node,
        value: 1.0,
    }));
    for item in &trace.animation {
        animator.apply(item);
    }
    let duration = f64::from(motion::REDUCED_CROSSFADE_MS) / 1000.0;
    animator.tick(1.0);
    assert_eq!(
        animator.value(node),
        0.0,
        "{transition} resets the displayed dock to transparent"
    );
    animator.tick(1.0 + duration / 2.0);
    let middle = animator.value(node);
    assert!(
        0.0 < middle && middle < 1.0,
        "{transition} fades through an intermediate opacity: {middle}"
    );
    animator.tick(1.0 + duration + 0.01);
    assert_eq!(animator.value(node), 1.0, "{transition} ends opaque");
}

#[path = "sidebar_view/layout_and_motion.rs"]
mod layout_and_motion;
#[path = "sidebar_view/tabs_and_overlays.rs"]
mod tabs_and_overlays;
