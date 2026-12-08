//! The palette: it names the missing folder instead of pretending a search
//! ran, and a search ticket keeps a stale answer from landing over a newer one.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nsh_core::MountItem;
use nsh_testing::Headless;

mod support;

const HINT: &str = "Open a folder first to search its files.";

#[test]
fn the_palette_without_a_folder_says_so_and_escape_returns_focus() {
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("welcome");

    // The file list says there is no folder to search.
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input").expect("the palette");
    app.wait_for(&format!("text:{HINT}"))
        .expect("the palette names the missing folder");
    app.press_key("escape").expect("close the palette");
    app.wait_for_gone("id:palette", Duration::from_secs(5))
        .expect("the palette closes");

    // A submitted search with no folder never marks itself as run: the line
    // still names the missing folder rather than `No matches.`.
    app.press_key("shift+mod+f").expect("open the search");
    app.wait_for("id:palette-input").expect("the search line");
    app.type_text("id:palette-input", "needle")
        .expect("type the query");
    app.submit("id:palette-input").expect("run the search");
    app.wait_for(&format!("text:{HINT}"))
        .expect("the search line still names the missing folder");
    assert!(
        !app.shows("No matches."),
        "an unrun search must not read as an empty result set: {:?}",
        app.screen().texts()
    );
    app.press_key("escape").expect("close the search");
    app.wait_for_gone("id:palette", Duration::from_secs(5))
        .expect("the search closes");

    // With a document open, closing the palette returns the keyboard to the
    // editor: the next plain key types into the document.
    app.press("label:New file").expect("new draft");
    app.wait_for("label:Markdown source")
        .expect("the draft editor");
    app.type_text("label:Markdown source", "body")
        .expect("edit the draft");
    app.press_key("mod+p").expect("open the palette again");
    app.wait_for("id:palette-input").expect("the palette");
    app.press_key("escape").expect("close the palette");
    app.wait_for_gone("id:palette", Duration::from_secs(5))
        .expect("the palette closes");
    app.press_key("x").expect("type without clicking");
    app.wait_until(
        "the keystroke to land in the editor",
        Duration::from_secs(5),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|text| *text == "bodyx" || *text == "xbody")
        },
    )
    .expect("the keystroke landed in the editor");
}

#[test]
fn an_open_title_menu_keeps_the_keyboard_from_a_finishing_load() {
    let work = tempfile::tempdir().expect("workspace");
    std::fs::write(work.path().join("plan.md"), "# Plan\n").expect("write plan");
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("the welcome page");
    app.on_pick_paths(vec![work.path().to_path_buf()])
        .expect("answer the folder picker");
    app.press("id:welcome-open-folder")
        .expect("open the folder");
    app.wait_for("id:workspace-home").expect("the workspace");

    // The menu is open when the not-yet-open file's load finishes: the
    // load's focus request must not hand the keyboard to the editor under
    // the menu.
    app.press("id:title-settings").expect("open the title menu");
    app.wait_for("id:title-menu").expect("the menu");
    app.press_key("mod+p")
        .expect("open the palette over the menu");
    app.wait_for("id:palette-input").expect("the palette");
    app.type_text("id:palette-input", "plan")
        .expect("filter to plan.md");
    app.submit("id:palette-input").expect("open plan.md");
    app.wait_for("text:# Plan").expect("the plan document");
    app.settle();

    app.press_key("x").expect("type at the open menu");
    support::wait_for_marker(
        &mut app,
        "the keystroke at the open menu",
        Duration::from_secs(5),
        |screen| screen.matches("id:title-menu").unwrap_or(false),
    );
    assert!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("read the editor")
            .is_none_or(|text| !text.contains('x')),
        "a finishing load handed the keyboard to the editor under the menu: {:?}",
        app.screen().input_text("label:Markdown source")
    );
    assert!(
        app.screen().matches("id:title-menu").expect("selector"),
        "the load closed the menu: {:?}",
        app.screen().texts()
    );
}

const TIMEOUT: Duration = Duration::from_secs(20);

fn start_app(fixture: &support::AppFixture, workspace: &Path) -> Headless {
    start_app_with(fixture, workspace, support::Start::new())
}

fn start_app_with(
    fixture: &support::AppFixture,
    workspace: &Path,
    start: support::Start,
) -> Headless {
    let mut app = fixture.start_with(start);
    app.wait_for("id:welcome-open-folder")
        .expect("the welcome's next action");
    app.on_pick_paths(vec![workspace.to_path_buf()])
        .expect("answer the folder picker");
    app.press("id:welcome-open-folder")
        .expect("open the workspace");
    app.wait_for("id:workspace-home").expect("the root commits");
    app.wait_for("id:workspace-home-file >> text:first.md")
        .expect("the workspace files are listed");
    app
}

fn submit_search(app: &mut Headless, query: &str) {
    app.press_key("shift+mod+f").expect("open the search");
    app.wait_for("id:palette-input").expect("the search line");
    app.type_text("id:palette-input", query)
        .expect("type the query");
    app.submit("id:palette-input").expect("run the search");
}

/// The row's hover ink lives on its labels: a color the row around them names
/// never reaches a text that names its own. The pointer eases over the hover
/// token; the keyboard's highlight step lands at once, on that row only, and
/// the next pointer step restores the hover timing.
#[test]
fn a_hovered_palette_row_steps_its_label_to_the_hover_ink() {
    use mt_app::ui::{motion, tokens};
    use nsh_core::platform::{Idiom, Os};

    let fixture = support::AppFixture::new();
    let workspace = workspace_with_two_documents();
    let mut app = start_app_with(
        &fixture,
        workspace.path(),
        support::Start::new().os(Os::Windows).idiom(Idiom::Desktop),
    );
    let batches = Arc::new(Mutex::new(Vec::<MountItem>::new()));
    app.observe({
        let batches = batches.clone();
        move |_, batch| {
            batches
                .lock()
                .expect("batch record")
                .extend(batch.items.iter().cloned());
        }
    });
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-rows").expect("the rows");
    let row = |app: &Headless, name: &str| {
        let style = app
            .screen()
            .span_style(&format!("id:palette-row >> text:{name}"))
            .unwrap_or_else(|why| panic!("the `{name}` label: {why}"));
        (style.color, label_transition(&batches, name).0)
    };

    let second = "id:palette-row >> text:second.md";
    assert_eq!(
        row(&app, "second.md").0,
        tokens::LIGHT.ink_rest,
        "the row rests in its quiet ink"
    );
    app.hover(second).expect("hover the row");
    app.settle();
    assert_eq!(
        row(&app, "second.md"),
        (tokens::LIGHT.ink, motion::HOVER_MS),
        "the ink steps to the hover ink over the hover token's ease-out"
    );

    // The keyboard's highlight step is in the "stays instant" list, and only
    // the row it lands on changes its timing.
    app.press_key("down").expect("step the highlight");
    app.settle();
    let stepped = ["first.md", "second.md"].map(|name| (name, row(&app, name)));
    let highlighted: Vec<&str> = stepped
        .iter()
        .filter(|(_, (color, _))| *color == tokens::LIGHT.ink)
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(highlighted.len(), 1, "one row is highlighted: {stepped:?}");
    for (name, (color, duration)) in stepped {
        if color == tokens::LIGHT.ink {
            assert_eq!(duration, 0.0, "`{name}` takes the highlight at once");
        } else {
            assert_eq!(
                duration,
                motion::HOVER_MS,
                "`{name}` was not stepped and keeps the hover timing"
            );
        }
    }
    assert_eq!(
        label_transition(&batches, "second.md").1,
        [0.23, 1.0, 0.32, 1.0],
        "the curve is the hover token's either way"
    );

    // The next pointer step puts the hover timing back.
    app.hover("id:palette-row >> text:first.md")
        .expect("hover the other row");
    app.settle();
    assert!(
        row(&app, "first.md").1 == motion::HOVER_MS || row(&app, "second.md").1 == motion::HOVER_MS,
        "a hover restores the hover timing"
    );
}

/// The latest colour transition mounted on the text whose content is
/// `content`, as its duration and curve.
fn label_transition(batches: &Arc<Mutex<Vec<MountItem>>>, content: &str) -> (f32, [f32; 4]) {
    let batches = batches.lock().expect("batch record");
    let label = batches
        .iter()
        .rev()
        .find_map(|item| match item {
            MountItem::Text { id, text, .. } if text.text == content => Some(*id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the `{content}` label"));
    batches
        .iter()
        .rev()
        .find_map(|item| match item {
            MountItem::ViewStyle { id, style } if *id == label => {
                style.transition.map(|t| (t.duration, t.easing))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("the `{content}` label's colour transition"))
}

fn workspace_with_two_documents() -> tempfile::TempDir {
    let workspace = tempfile::tempdir().expect("workspace");
    std::fs::write(workspace.path().join("first.md"), "# first\nalpha\n").expect("write first");
    std::fs::write(workspace.path().join("second.md"), "# second\nbeta\n").expect("write second");
    workspace
}

#[test]
fn a_stale_search_never_overwrites_a_newer_result() {
    let fixture = support::AppFixture::new();
    let workspace = workspace_with_two_documents();
    let mut app = start_app(&fixture, workspace.path());

    let old_release = fixture.config().join("release-old-search");
    let new_release = fixture.config().join("release-new-search");
    std::fs::write(&new_release, "go").expect("the newer search proceeds");
    mt_app::test_vault::gate_reads(workspace.path(), [old_release.clone(), new_release]);
    assert_eq!(
        mt_app::test_vault::gate_reads_started(workspace.path()),
        0,
        "the folder open was supposed to pass its gate before the searches"
    );
    let before = mt_app::state::search_superseded();

    submit_search(&mut app, "alpha");
    support::wait_for_marker(&mut app, "the old walk to reach its gate", TIMEOUT, |_| {
        mt_app::test_vault::gate_reads_started(workspace.path()) == 1
    });

    app.clear("id:palette-input").expect("clear the old query");
    app.type_text("id:palette-input", "beta")
        .expect("type the newer query");
    app.submit("id:palette-input")
        .expect("run the newer search");
    app.wait_for("id:palette-rows >> text:/beta/")
        .expect("the newer query's result");

    std::fs::write(&old_release, "go").expect("release the old search");
    support::wait_for_marker(&mut app, "the stale walk to be dropped", TIMEOUT, |_| {
        mt_app::state::search_superseded() > before
    });

    assert!(
        app.screen()
            .matches("id:palette-rows >> text:/beta/")
            .expect("selector"),
        "the newer result survives the stale answer: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.screen()
            .matches("id:palette-rows >> text:/alpha/")
            .expect("selector"),
        "the stale search replaced the newer result: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_stale_search_never_refills_a_cleared_palette() {
    let fixture = support::AppFixture::new();
    let workspace = workspace_with_two_documents();
    let mut app = start_app(&fixture, workspace.path());

    let release = fixture.config().join("release-old-search");
    mt_app::test_vault::gate_read(workspace.path(), &release);
    let before = mt_app::state::search_superseded();

    submit_search(&mut app, "alpha");
    support::wait_for_marker(&mut app, "the old walk to reach its gate", TIMEOUT, |_| {
        mt_app::test_vault::gate_reads_started(workspace.path()) == 1
    });

    app.press_key("escape").expect("close the search");
    app.wait_for_gone("id:palette", TIMEOUT)
        .expect("the palette closes");

    std::fs::write(&release, "go").expect("release the old search");
    support::wait_for_marker(&mut app, "the stale walk to be dropped", TIMEOUT, |_| {
        mt_app::state::search_superseded() > before
    });

    app.press_key("shift+mod+f").expect("reopen the search");
    app.wait_for("id:palette-input").expect("the search line");
    assert!(
        !app.screen().matches("text:/Searching/").expect("selector"),
        "the cleared search still reads as busy: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        app.screen().count("id:palette-row").expect("selector"),
        0,
        "the cleared search shows no rows: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.screen()
            .matches("id:palette-rows >> text:/alpha/")
            .expect("selector"),
        "the stale search refilled the cleared palette: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_released_old_search_keeps_the_newer_search_busy() {
    let fixture = support::AppFixture::new();
    let workspace = workspace_with_two_documents();
    let mut app = start_app(&fixture, workspace.path());

    let old_release = fixture.config().join("release-old-search");
    let new_release = fixture.config().join("release-new-search");
    mt_app::test_vault::gate_reads(workspace.path(), [old_release.clone(), new_release.clone()]);
    let before = mt_app::state::search_superseded();

    submit_search(&mut app, "alpha");
    support::wait_for_marker(&mut app, "the old walk to reach its gate", TIMEOUT, |_| {
        mt_app::test_vault::gate_reads_started(workspace.path()) == 1
    });

    app.clear("id:palette-input").expect("clear the old query");
    app.type_text("id:palette-input", "beta")
        .expect("type the newer query");
    app.submit("id:palette-input")
        .expect("run the newer search");
    support::wait_for_marker(
        &mut app,
        "the newer walk to reach its gate",
        TIMEOUT,
        |_| mt_app::test_vault::gate_reads_started(workspace.path()) == 2,
    );

    std::fs::write(&old_release, "go").expect("release the old search");
    support::wait_for_marker(&mut app, "the stale walk to be dropped", TIMEOUT, |_| {
        mt_app::state::search_superseded() > before
    });

    assert!(
        app.screen().matches("text:/Searching/").expect("selector"),
        "the palette stopped reading as busy while the newer search was blocked: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.screen()
            .matches("id:palette-rows >> text:/alpha/")
            .expect("selector"),
        "the released old search filled the palette: {:?}",
        app.screen().texts()
    );

    std::fs::write(&new_release, "go").expect("release the newer search");
    app.wait_for("id:palette-rows >> text:/beta/")
        .expect("the newer query's result");
}
