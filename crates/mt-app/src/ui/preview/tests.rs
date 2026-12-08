use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use nsh_core::{EventKind, EventPayload, MountItem, NativeProps, WebSource};
use nsh_engine::EngineConfig;
use nsh_testing::Headless;

use super::preprocess::preprocess_markdown;
use super::*;
use crate::state::AppState;
use crate::ui::motion;
use crate::ui::test_support::probe_file;

const INVALID_DIAGRAM: &str = "```mermaid\nnot a diagram\n```\n";

/// The fixture the probes open: headings, inline code, strong text, two
/// tasks and body lines.
fn probe_path() -> std::path::PathBuf {
    probe_file("preview", "probe.md", || {
        let mut text = String::from(
            "# Release plan\n\nthe `agent` runs\n\nlist **one** risk\n\n## Scope\n\n\
             - [ ] verify install\n- [x] verify uninstall\n\n",
        );
        for index in 0..20 {
            text.push_str(&format!("line {index}\n"));
        }
        text
    })
}

/// The state with the fixture open (the tab arrives on a task).
fn probe_state() -> AppState {
    let state = AppState::new();
    if let Some(parent) = probe_path().parent() {
        state.open_folder(parent.to_path_buf());
    }
    state.open_file(probe_path());
    state
}

fn failure_path() -> std::path::PathBuf {
    probe_file("preview-failure", "failure.md", || {
        INVALID_DIAGRAM.to_owned()
    })
}

fn failure_state() -> AppState {
    let state = AppState::new();
    if let Some(parent) = failure_path().parent() {
        state.open_folder(parent.to_path_buf());
    }
    state.open_file(failure_path());
    state
}

/// The rendered document in the column, in a column-sized box.
#[component]
fn ColumnProbe() -> impl IntoElement {
    let state = probe_state();
    view()
        .test_id("probe-column")
        .w(px(680.0))
        .h(px(700.0))
        .child(column(state, Language::English))
}

/// The rendered document in the field, in a field-sized box.
#[component]
fn FieldProbe() -> impl IntoElement {
    let state = probe_state();
    view()
        .test_id("probe-field")
        .w(px(352.0))
        .h(px(700.0))
        .child(field(state, Language::English))
}

/// The rendered document alone, without the field's label: the smallest
/// case the field builds on.
#[component]
fn ContentProbe() -> impl IntoElement {
    let state = probe_state();
    view()
        .test_id("probe-content")
        .w(px(352.0))
        .h(px(700.0))
        .child(rendered(state, Language::English))
}

#[component]
fn EmptyProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    if let Some(tab) = state.active_tab() {
        tab.text.set(SharedString::from(" \n\t"));
    }
    view()
        .test_id("probe-empty")
        .w(px(352.0))
        .h(px(700.0))
        .child(rendered(state, Language::English))
}

#[component]
fn EmptyWebProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    view()
        .test_id("probe-empty-web")
        .w(px(680.0))
        .h(px(700.0))
        .child(web(state, Language::English))
}

#[component]
fn PendingWebProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let text = state.active_tab().expect("document").text;
    text.set("First document".into());
    view()
        .test_id("probe-pending-web")
        .w(px(352.0))
        .h(px(700.0))
        .flex_col()
        .child(prims::quiet_action(
            "probe-web-clear",
            "Clear document",
            move || text.set("".into()),
        ))
        .child(prims::quiet_action(
            "probe-web-type",
            "Type document",
            move || text.set("Second document".into()),
        ))
        .child(web(state, Language::English))
}

#[component]
fn DiagramFailureProbe() -> impl IntoElement {
    view()
        .test_id("probe-diagram-failure")
        .w(px(680.0))
        .h(px(700.0))
        .flex_col()
        .child(rendered(failure_state(), Language::English))
        .child(rendered(failure_state(), Language::Chinese))
}

#[component]
fn WebDiagramFailureProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let source = state.active_tab().expect("diagram document").text;
    view()
        .flex_col()
        .child(prims::quiet_action(
            "type-diagram",
            "Type diagram",
            move || {
                source.set(INVALID_DIAGRAM.into());
            },
        ))
        .child(web(state, Language::Chinese))
}

#[component]
fn SplitWebProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    state.new_document();
    let tabs = state.tabs.get();
    for (index, tab) in tabs.iter().enumerate() {
        tab.pane.set(Pane::SplitWeb);
        tab.text
            .set(SharedString::from(format!("Document {}", index + 1)));
    }
    let first = tabs[0].id;
    let switch = state.clone();
    view()
        .test_id("probe-split-web")
        .w(px(352.0))
        .h(px(700.0))
        .flex_col()
        .child(prims::quiet_action(
            "probe-switch",
            "Probe switch",
            move || switch.set_active(first),
        ))
        .child(field(state, Language::English))
}

/// What a probe put on screen, for a failure message.
fn dump(app: &Headless) -> String {
    app.screen()
        .layout_nodes()
        .iter()
        .filter(|node| node.test_id.is_some() || node.text.is_some())
        .map(|node| {
            format!(
                "{:?} {}x{} @y{} text={:?}",
                node.test_id.as_deref(),
                node.bounds.size.width.0,
                node.bounds.size.height.0,
                node.bounds.origin.y.0,
                node.text.as_ref().map(|t| t.text.text.as_str())
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn texts(app: &Headless) -> String {
    app.screen().texts().join("\n")
}

fn matches(app: &Headless, selector: &str) -> bool {
    app.screen().matches(selector).expect("selector")
}

fn dispatch_web_event(app: &mut Headless, event: EventKind, payload: EventPayload) {
    let node = web_view_node_id(app);
    app.engine().control().dispatch_event(node, event, payload);
    app.settle();
}

/// [`dispatch_web_event`] without running a frame after it: the app has
/// answered the event, but an animation it started has not advanced.
fn dispatch_web_event_paused(app: &mut Headless, event: EventKind, payload: EventPayload) {
    let node = web_view_node_id(app);
    let engine = app.engine().control();
    engine.dispatch_event(node, event, payload);
    let (sent, received) = std::sync::mpsc::channel();
    engine.flush(move |_| {
        let _ = sent.send(());
    });
    received
        .recv_timeout(Duration::from_secs(5))
        .expect("the web event did not flush");
    app.catch_up();
}

/// The mounted WebView's height: a navigation must never change it.
fn web_view_height(app: &Headless) -> f32 {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("web-view"))
        .expect("the WebView is mounted")
        .bounds
        .size
        .height
        .0
}

/// Advance the manual clock past the status line's exit fade.
fn status_faded(app: &mut Headless) {
    app.wait(Duration::from_millis(motion::EXIT_MS as u64 + 16))
        .expect("advance past the status line's fade");
}

/// A diagram block leaves the preview as an inline SVG image the text view
/// can load, not as its fence; the rest of the document is untouched.
#[test]
fn a_diagram_becomes_an_inline_image() {
    let source = "# Plan\n\n```mermaid\ngraph LR\n  A --> B\n```\n\nAfter.\n";
    let rendered = preprocess_markdown(source, std::path::Path::new("plan.md"), Language::English);
    assert!(rendered.contains("data:image/svg+xml,"), "{rendered}");
    assert!(!rendered.contains("```mermaid"), "{rendered}");
    assert!(rendered.starts_with("# Plan\n\n"), "{rendered}");
    assert!(rendered.ends_with("\nAfter.\n"), "{rendered}");
}

/// A block no renderer handles (an unknown fence language) stays as it
/// was written.
#[test]
fn an_unknown_fence_stays_verbatim() {
    let source = "```nonexistent\nkeep me\n```\n";
    assert_eq!(
        preprocess_markdown(source, std::path::Path::new("plan.md"), Language::English),
        source
    );
}

#[test]
fn an_empty_preview_has_a_designed_state() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<EmptyProbe>()))
        .expect("start the probe");
    app.wait_for("id:preview").expect("the preview exists");
    app.settle();
    assert!(
        matches(&app, "id:preview-empty")
            && texts(&app).contains(i18n::t(Language::English, Key::PreviewEmpty))
            && !matches(&app, "id:preview-text"),
        "{}",
        dump(&app)
    );
}

#[test]
fn an_empty_web_preview_has_a_designed_state() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<EmptyWebProbe>(),
    ))
    .expect("start the probe");
    app.wait_for("id:web-pane").expect("the web pane renders");
    app.settle();
    assert!(
        matches(&app, "id:preview-empty")
            && texts(&app).contains(i18n::t(Language::English, Key::PreviewEmpty))
            && !matches(&app, "id:web-view"),
        "{}",
        dump(&app)
    );
}

#[test]
fn a_web_preview_delays_loading_for_every_navigation() {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<PendingWebProbe>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(config).expect("start the probe");
    app.settle();
    assert!(matches(&app, "id:web-view"));
    assert!(!matches(&app, "id:preview-loading"), "{}", dump(&app));
    // The status slot is there whether or not it speaks, and the WebView
    // keeps one height as the line comes and goes.
    assert!(matches(&app, "id:preview-status"), "{}", dump(&app));
    let ready_height = web_view_height(&app);
    dispatch_web_event(&mut app, EventKind::LoadStart, EventPayload::None);
    assert!(!matches(&app, "id:preview-loading"), "{}", dump(&app));
    app.wait(Duration::from_millis(motion::LOAD_LABEL_DELAY_MS + 16))
        .expect("advance past the loading threshold");
    assert!(
        matches(&app, "id:preview-loading")
            && texts(&app).contains(i18n::t(Language::English, Key::PreviewLoading)),
        "{}",
        dump(&app)
    );
    assert_eq!(
        web_view_height(&app),
        ready_height,
        "the waiting line never resizes the WebView: {}",
        dump(&app)
    );
    dispatch_web_event_paused(&mut app, EventKind::Load, EventPayload::None);
    assert!(
        matches(&app, "id:preview-loading"),
        "the line stays mounted through its exit fade: {}",
        dump(&app)
    );
    status_faded(&mut app);
    assert!(!matches(&app, "id:preview-loading"), "{}", dump(&app));
    dispatch_web_event(&mut app, EventKind::LoadStart, EventPayload::None);
    assert!(!matches(&app, "id:preview-loading"), "{}", dump(&app));
    dispatch_web_event(&mut app, EventKind::Load, EventPayload::None);
    app.wait(Duration::from_millis(motion::LOAD_LABEL_DELAY_MS + 16))
        .expect("finish the short navigation delay");
    assert!(!matches(&app, "id:preview-loading"), "{}", dump(&app));
    dispatch_web_event(&mut app, EventKind::LoadStart, EventPayload::None);
    assert!(!matches(&app, "id:preview-loading"), "{}", dump(&app));
    app.wait(Duration::from_millis(motion::LOAD_LABEL_DELAY_MS + 16))
        .expect("advance a slow re-navigation from ready");
    assert!(matches(&app, "id:preview-loading"), "{}", dump(&app));
    dispatch_web_event(&mut app, EventKind::Load, EventPayload::None);
    status_faded(&mut app);
    assert!(!matches(&app, "id:preview-loading"), "{}", dump(&app));
    app.press("id:probe-web-clear").expect("clear the document");
    app.wait_for("id:preview-empty").expect("empty preview");
    assert!(!matches(&app, "id:web-view"), "{}", dump(&app));
    app.press("id:probe-web-type").expect("retype the document");
    app.wait_for("id:web-view").expect("remounted WebView");
    dispatch_web_event(&mut app, EventKind::LoadStart, EventPayload::None);
    app.wait(Duration::from_millis(motion::LOAD_LABEL_DELAY_MS + 16))
        .expect("advance the pending navigation");
    assert!(matches(&app, "id:preview-loading"), "{}", dump(&app));
    dispatch_web_event(
        &mut app,
        EventKind::Error,
        EventPayload::Error {
            message: "load failed".into(),
        },
    );
    assert!(
        matches(&app, "id:web-view")
            && matches(&app, "id:web-preview-failed")
            && !matches(&app, "id:preview-loading"),
        "{}",
        dump(&app)
    );
    assert_eq!(
        web_view_height(&app),
        ready_height,
        "the failure line never resizes the WebView: {}",
        dump(&app)
    );
    // A retry after a failure leaves the old line fading: the clock runs
    // through the exit, so the new delay may already have elapsed.
    dispatch_web_event(&mut app, EventKind::LoadStart, EventPayload::None);
    app.wait(Duration::from_millis(motion::LOAD_LABEL_DELAY_MS + 16))
        .expect("advance the re-navigation delay");
    assert!(matches(&app, "id:preview-loading"), "{}", dump(&app));
    dispatch_web_event(&mut app, EventKind::Load, EventPayload::None);
    status_faded(&mut app);
    assert!(!matches(&app, "id:preview-loading"), "{}", dump(&app));
}

/// Under reduced motion the status line leaves at once, and the WebView
/// keeps its height either way.
#[test]
fn a_reduced_motion_web_status_keeps_the_viewport_still() {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<PendingWebProbe>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    config.environment.reduce_motion = true;
    let mut app = Headless::start(config).expect("start the probe");
    app.settle();
    let ready_height = web_view_height(&app);
    dispatch_web_event(&mut app, EventKind::LoadStart, EventPayload::None);
    app.wait(Duration::from_millis(motion::LOAD_LABEL_DELAY_MS + 16))
        .expect("advance past the loading threshold");
    assert!(matches(&app, "id:preview-loading"), "{}", dump(&app));
    assert_eq!(
        web_view_height(&app),
        ready_height,
        "the waiting line never resizes the WebView: {}",
        dump(&app)
    );
    dispatch_web_event(&mut app, EventKind::Load, EventPayload::None);
    assert!(
        !matches(&app, "id:preview-loading"),
        "reduced motion clears the line at once: {}",
        dump(&app)
    );
    assert_eq!(
        web_view_height(&app),
        ready_height,
        "the cleared line never resizes the WebView: {}",
        dump(&app)
    );
}

#[test]
fn a_failed_diagram_is_labelled_and_keeps_its_source() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<DiagramFailureProbe>().tokens(tokens::theme()),
    ))
    .expect("start the probe");
    app.wait_for("id:preview").expect("the preview exists");
    app.settle();
    let shown = texts(&app);
    assert!(
        shown.contains("Mermaid could not render")
            && shown.contains("Mermaid 无法渲染")
            && shown.contains("not a diagram"),
        "{}",
        dump(&app)
    );
}

#[test]
fn a_failed_web_diagram_is_labelled_and_keeps_its_source() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        WebDiagramFailureProbe,
    >()))
    .expect("start the probe");
    app.wait_for("id:preview-empty").expect("empty web preview");
    let (sent, received) = std::sync::mpsc::channel();
    app.observe(move |_, batch| {
        for item in &batch.items {
            if let MountItem::NativeProps {
                props: NativeProps::WebView(props),
                ..
            } = item
                && let WebSource::Html { html, .. } = &props.source
                && !html.is_empty()
            {
                sent.send(html.clone()).expect("capture WebView HTML");
            }
        }
    });
    app.press("id:type-diagram").expect("type the diagram");
    app.settle();
    let html = received.try_iter().last().expect("WebView receives HTML");
    let page = html.replace("&quot;", "\"");
    assert!(
        page.contains(r#"class="mt-error-title">Mermaid 无法渲染.</div>"#),
        "{page}"
    );
    assert!(page.contains("<pre>not a diagram"), "{page}");
}

/// The preview renders the document's own content — a heading, its inline
/// code and its body — in the column, and keeps the source out of it.
#[test]
fn the_preview_renders_the_document() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<ColumnProbe>().tokens(tokens::theme()),
    ))
    .expect("start the probe");
    app.wait_for("id:preview").expect("the preview renders");
    let shown = texts(&app);
    assert!(shown.contains("Release plan"), "{}", dump(&app));
    assert!(shown.contains("agent"), "{}", dump(&app));
    assert!(!shown.contains("# Release plan"), "{}", dump(&app));

    // The preview body is Martian Grotesk 16/27 (the registered Regular
    // instance, under the name the text engine finds it by).
    let body = app
        .screen()
        .span_style("text:line 0")
        .expect("a body line's style");
    assert_eq!(body.font_size.0, tokens::TYPE_PREVIEW);
    assert_eq!(body.line_height.0, tokens::TYPE_PREVIEW_LINE);
    let family = body
        .font_family
        .as_ref()
        .map(|family| family.name().to_string())
        .unwrap_or_default();
    assert!(
        family.contains("Martian Grotesk"),
        "the preview body is set in {family:?}"
    );

    // Inline code reads at the source's own size and face, not
    // text_view's 13pt system monospace.
    let code = app
        .screen()
        .span_style("text:agent")
        .expect("the inline code's style");
    assert_eq!(code.font_size.0, tokens::TYPE_SOURCE);
    let family = code
        .font_family
        .as_ref()
        .map(|family| family.name().to_string())
        .unwrap_or_default();
    assert!(
        family.contains("Martian Mono"),
        "inline code is set in {family:?}"
    );
}

/// The preview's typography stays under the model's 22px light: H1 is
/// 20/28 and H2 18, both in the Medium instance; strong text is Medium
/// (500), not a synthetic bold; a task's box is a 12px square.
#[test]
fn the_preview_typography_is_calm() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<ColumnProbe>().tokens(tokens::theme()),
    ))
    .expect("start the probe");
    app.wait_for("id:preview").expect("the preview renders");
    app.settle();
    let medium = |style: &nsh_core::ResolvedTextStyle| {
        style
            .font_family
            .as_ref()
            .map(|family| family.name().to_string())
            .unwrap_or_default()
            .starts_with("Martian Grotesk Std Md")
    };

    let h1 = app
        .screen()
        .span_style("text:Release plan")
        .expect("the first heading's style");
    assert_eq!(
        (h1.font_size.0, h1.line_height.0, h1.font_weight),
        (PREVIEW_H1, PREVIEW_H1_LINE, 500),
        "H1"
    );
    assert!(
        h1.font_size.0 < tokens::TYPE_MODEL,
        "H1 under the model's size"
    );
    assert!(medium(&h1), "H1 in {:?}", h1.font_family);

    let h2 = app
        .screen()
        .span_style("text:Scope")
        .expect("the second heading's style");
    assert_eq!((h2.font_size.0, h2.font_weight), (PREVIEW_H2, 500), "H2");
    assert!(medium(&h2), "H2 in {:?}", h2.font_family);

    let strong = app
        .screen()
        .span_style("text:one")
        .expect("the strong text's style");
    assert_eq!(strong.font_weight, 500, "strong text's weight");
    assert!(medium(&strong), "strong text in {:?}", strong.font_family);
    assert_eq!(strong.font_size.0, tokens::TYPE_PREVIEW);

    // The two task boxes are 12px squares; text_view's 15px box is gone.
    let boxes = |side: f32| {
        app.screen()
            .layout_nodes()
            .iter()
            .filter(|node| {
                node.text.is_none()
                    && (node.bounds.size.width.0 - side).abs() < 0.01
                    && (node.bounds.size.height.0 - side).abs() < 0.01
            })
            .count()
    };
    assert_eq!(boxes(TASK_BOX), 2, "{}", dump(&app));
    assert_eq!(boxes(15.0), 0, "{}", dump(&app));
}

/// The same document renders in the field's docked column (Split), under
/// the pane's quiet label.
#[test]
fn the_field_shows_the_preview() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<FieldProbe>()))
        .expect("start the probe");
    app.wait_for("id:preview-field").expect("the field renders");
    // The fixture opens on a task: wait for the document itself.
    app.wait_for("id:preview").expect("the preview renders");
    let shown = texts(&app);
    assert!(shown.contains("Preview"), "{}", dump(&app));
    assert!(shown.contains("Release plan"), "{}", dump(&app));
}

/// The field's content alone renders too: whatever the field adds around
/// it, the document is there.
#[test]
fn the_field_content_renders_alone() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<ContentProbe>(),
    ))
    .expect("start the probe");
    app.wait_for("id:preview").expect("the preview renders");
    assert!(texts(&app).contains("Release plan"), "{}", dump(&app));
}

#[test]
fn the_field_web_pane_follows_the_active_tab() {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<SplitWebProbe>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(config).expect("start the probe");
    let sources = Arc::new(Mutex::new(HashMap::new()));
    let observed_sources = Arc::clone(&sources);
    app.observe(move |_, batch| {
        let mut sources = observed_sources.lock().unwrap();
        for item in &batch.items {
            if let MountItem::NativeProps {
                id,
                props: NativeProps::WebView(web),
            } = item
            {
                sources.insert(*id, web.source.clone());
            }
        }
    });
    let assert_document = |app: &Headless, active: &str, inactive: &str| {
        let sources = sources.lock().unwrap();
        let Some(WebSource::Html { html, .. }) = sources.get(&web_view_node_id(app)) else {
            panic!("the mounted web view did not receive HTML");
        };
        assert!(
            html.contains(active) && !html.contains(inactive),
            "expected only {active} in the mounted web view"
        );
    };
    app.wait_for("id:web-pane").expect("the web pane renders");
    app.settle();
    dispatch_web_event(&mut app, EventKind::LoadStart, EventPayload::None);
    app.wait(Duration::from_millis(motion::LOAD_LABEL_DELAY_MS + 16))
        .expect("advance the first page load");
    assert!(
        matches(&app, "id:web-view") && matches(&app, "id:preview-loading"),
        "the first page stays mounted while it loads: {}",
        dump(&app)
    );
    assert_eq!(web_view_count(&app), 1, "{}", dump(&app));
    assert_document(&app, "Document 2", "Document 1");

    app.press("label:Probe switch")
        .expect("switch to the first tab");
    app.settle();
    dispatch_web_event(&mut app, EventKind::LoadStart, EventPayload::None);
    app.wait(Duration::from_millis(motion::LOAD_LABEL_DELAY_MS + 16))
        .expect("advance the next page load");
    assert!(
        matches(&app, "id:web-view") && matches(&app, "id:preview-loading"),
        "the next tab's page stays mounted while it loads: {}",
        dump(&app)
    );
    assert_eq!(web_view_count(&app), 1, "{}", dump(&app));
    assert_document(&app, "Document 1", "Document 2");
}

#[component]
fn WebPaneProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    if let Some(tab) = state.active_tab() {
        tab.text.set(SharedString::from("Page"));
    }
    web(state, Language::English)
}

#[component]
fn LinkProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    if let Some(tab) = state.active_tab() {
        tab.text.set(SharedString::from(
            "[link](https://example.com/from-link)\n",
        ));
    }
    web(state, Language::English)
}

#[test]
fn a_link_message_opens_once_and_the_preview_page_stays() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<LinkProbe>()))
        .expect("start the probe");
    let pages = Arc::new(Mutex::new(Vec::new()));
    let observed_pages = Arc::clone(&pages);
    app.observe(move |_, batch| {
        for item in &batch.items {
            if let MountItem::NativeProps {
                props: NativeProps::WebView(web),
                ..
            } = item
                && let WebSource::Html { html, .. } = &web.source
            {
                observed_pages.lock().unwrap().push(html.clone());
            }
        }
    });
    app.wait_for("id:web-pane").expect("the web pane renders");
    app.settle();
    let id = web_view_node_id(&app);
    let page = pages
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("the mounted page");
    assert!(page.contains("https://example.com/from-link"), "{page}");

    let deliver = |app: &Headless, data: &str| {
        app.engine().control().dispatch_event(
            id,
            nsh_core::EventKind::Message,
            nsh_core::EventPayload::Map(vec![(
                "data",
                nsh_core::PayloadValue::Str(data.to_owned()),
            )]),
        );
    };
    deliver(&app, "file:///etc/passwd");
    deliver(&app, r#"{"url":"https://example.com/from-link"}"#);
    app.settle();
    assert!(
        app.screen().opened_urls().is_empty(),
        "{:?}",
        app.screen().opened_urls()
    );

    deliver(&app, "https://example.com/from-link");
    app.settle();
    assert_eq!(
        app.screen().opened_urls().to_vec(),
        vec!["https://example.com/from-link".to_owned()]
    );
    assert_eq!(
        pages.lock().unwrap().last().unwrap(),
        &page,
        "the preview page was rebuilt or navigated"
    );
}

#[test]
fn web_pane_mounts_with_scripts_enabled() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<WebPaneProbe>(),
    ))
    .expect("start the web pane probe");
    let javascript_enabled = Arc::new(Mutex::new(Vec::new()));
    let observed_javascript_enabled = Arc::clone(&javascript_enabled);
    app.observe(move |_, batch| {
        for item in &batch.items {
            if let MountItem::NativeProps {
                props: NativeProps::WebView(web),
                ..
            } = item
            {
                observed_javascript_enabled
                    .lock()
                    .unwrap()
                    .push(web.javascript_enabled);
            }
        }
    });
    app.settle();
    assert!(
        web_view_count(&app) == 1,
        "the WebView must remain mounted: {}",
        dump(&app)
    );
    assert!(
        javascript_enabled.lock().unwrap().contains(&true),
        "the mounted WebView must run scripts: {}",
        dump(&app)
    );
}

fn web_view_count(app: &Headless) -> usize {
    app.screen()
        .layout_nodes()
        .iter()
        .filter(|node| node.test_id.as_deref() == Some("web-view"))
        .count()
}

fn web_view_node_id(app: &Headless) -> u32 {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("web-view"))
        .expect("the web view is mounted")
        .id
}

/// The shell with the fixture open in Split — chosen here, not left to
/// the default pane — re-keyed at each breakpoint as `app.rs` re-keys it.
#[component]
fn SplitShellProbe() -> impl IntoElement {
    use crate::ui::{shell, tokens::Layout};
    let state = probe_state();
    let split_state = state.clone();
    effect(move || {
        if let Some(tab) = split_state.active_tab() {
            tab.pane.set(Pane::Split);
        }
    });
    each(
        move || vec![Layout::of(shell::client_width_now())],
        |layout: &Layout| format!("{layout:?}"),
        move |layout: ReadSignal<Layout>, _| {
            shell::shell(state.clone(), Language::English, layout.get()).into_element()
        },
    )
}

/// The shell with a document open in Split: the field holds the preview,
/// not just its label.
#[test]
fn the_shell_shows_the_preview_in_the_field() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        SplitShellProbe,
    >()))
    .expect("start the probe");
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1000.0),
        nsh_core::Points(900.0),
    ))
    .expect("a narrow window");
    app.wait_for("label:Markdown source")
        .expect("the source editor");
    // The probe chooses Split directly, independently of the preference.
    app.wait_for("id:preview-field").expect("the field renders");
    app.wait_for("text:Release plan")
        .expect("the document renders");
    let shown = texts(&app);
    assert!(shown.contains("Preview"), "{}", dump(&app));
    assert!(shown.contains("Release plan"), "{}", dump(&app));
    // The preview is on screen, not just in the tree: its scroll has room
    // and the rendered heading lies inside it, in the narrow window's
    // overlay and at the wide breakpoint alike.
    assert_preview_is_visible(&app);
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1440.0),
        nsh_core::Points(900.0),
    ))
    .expect("a 1440x900 window");
    app.wait_until(
        "the wide dock reaches Split",
        Duration::from_secs(5),
        |screen| {
            let nodes = screen.layout_nodes();
            let width = |id| {
                nodes
                    .iter()
                    .find(|node| node.test_id.as_deref() == Some(id))
                    .map_or(0.0, |node| node.bounds.size.width.0)
            };
            width("stage-dock") > 0.0 && width("stage-source") == width("stage-dock")
        },
    )
    .expect("the divider reaches the middle");
    assert_preview_is_visible(&app);
}

/// The field's preview scroll has a visible height, and the document's
/// rendered heading starts inside it: a scroll laid out at zero height
/// clips the whole document away.
fn assert_preview_is_visible(app: &Headless) {
    let nodes = app.screen().layout_nodes();
    let scroll = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some("preview-text"))
        .unwrap_or_else(|| panic!("the preview scroll: {}", dump(app)))
        .bounds;
    assert!(
        scroll.size.height.0 > 100.0,
        "the preview scroll is {}pt tall: {}",
        scroll.size.height.0,
        dump(app)
    );
    let heading = nodes
        .iter()
        .find(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.text.as_str() == "Release plan")
        })
        .unwrap_or_else(|| panic!("the rendered heading: {}", dump(app)))
        .bounds;
    let top = scroll.origin.y.0;
    let bottom = top + scroll.size.height.0;
    assert!(
        heading.origin.y.0 >= top && heading.origin.y.0 < bottom,
        "the heading at y{} is outside the preview scroll y{top}..{bottom}: {}",
        heading.origin.y.0,
        dump(app)
    );
}
