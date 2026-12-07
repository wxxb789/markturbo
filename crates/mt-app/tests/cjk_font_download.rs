//! The companion Chinese font: Settings says what a download would fetch
//! before anything is fetched, a failed download says why and offers to try
//! again, a verified one is installed and applied, a later launch applies it
//! without a request, and Remove deletes it.
//!
//! The font comes from a loopback server through the test-build seam
//! (`serve_companion_from`); no test build can reach the pinned remote host.

use std::fs::{self, File, FileTimes};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use mt_core::test_support::loopback::{CannedResponse, LoopbackEndpoint, serve_without_idle_limit};
use nsh_core::{ApproxTextEngine, AttributedText, Size, TextEngine, TextLayout, font_family};
use nsh_engine::Points;
use nsh_testing::Headless;

mod support;

/// A face not registered by the app stands in for the companion.
const FONT: &[u8] = include_bytes!("../../../fonts/katex/KaTeX_Main-Regular.ttf");
const INVALID_FONT: &[u8] = b"not a font";

type Registrations = Arc<Mutex<Vec<String>>>;

fn bounds(app: &Headless, id: &str) -> nsh_core::geometry::Bounds<Points> {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("`{id}` on screen: {:?}", app.screen().texts()))
        .bounds
}

struct FontProbe(Registrations);

impl TextEngine for FontProbe {
    type Prepared = <ApproxTextEngine as TextEngine>::Prepared;

    fn prepare(&self, text: &AttributedText) -> Self::Prepared {
        ApproxTextEngine.prepare(text)
    }

    fn measure(&self, prepared: &Self::Prepared, max_width: Option<Points>) -> Size<Points> {
        ApproxTextEngine.measure(prepared, max_width)
    }

    fn layout(&self, prepared: &Self::Prepared, size: Size<Points>) -> TextLayout {
        ApproxTextEngine.layout(prepared, size)
    }

    fn register_font(&self, data: &[u8]) -> Result<(), String> {
        let family = font_family(data)?;
        self.0.lock().unwrap().push(family);
        Ok(())
    }
}

fn serve_font(
    request_limit: usize,
    content: &'static [u8],
    corrupt_first: bool,
    stall_at: Option<usize>,
) -> LoopbackEndpoint {
    serve_without_idle_limit(request_limit, move |index, _| {
        if stall_at == Some(index) {
            return CannedResponse::Hold;
        }
        let mut body = content.to_vec();
        if corrupt_first && index == 0 {
            body[0] ^= 0xff;
        }
        CannedResponse::Reply {
            status: "200 OK".to_owned(),
            headers: Vec::new(),
            content_type: "application/octet-stream",
            body,
        }
    })
}

fn request_counter(endpoint: &LoopbackEndpoint) -> impl FnMut() -> usize + '_ {
    let mut total = 0;
    move || {
        total += endpoint.requests().try_iter().count();
        total
    }
}

fn start(fixture: &support::AppFixture) -> (Headless, Registrations) {
    let registrations = Arc::new(Mutex::new(Vec::new()));
    let probe = FontProbe(registrations.clone());
    let mut app = fixture.start_with_text_engine(support::Start::new(), move || probe);
    app.wait_for("id:shell").expect("shell");
    support::open_settings(&mut app);
    (app, registrations)
}

#[test]
fn the_chinese_font_is_downloaded_only_on_request_and_verified() {
    let fixture = support::AppFixture::new();
    let installed = fixture
        .config()
        .join("data/fonts")
        .join(mt_core::companion_font::FILE_NAME);
    let wait = Duration::from_secs(10);
    fs::create_dir_all(installed.parent().unwrap()).expect("fonts directory");
    fs::write(&installed, FONT).expect("existing font");
    let (mut app, _) = start(&fixture);
    app.idle(Duration::from_millis(300))
        .expect("idle with no test source");
    assert_eq!(
        fs::read(&installed).expect("the default test source left the file alone"),
        FONT
    );
    drop(app);

    let endpoint = serve_font(3, FONT, true, Some(2));
    let mut request_count = request_counter(&endpoint);
    mt_app::companion::serve_companion_from(endpoint.base_url(), FONT);

    fs::write(&installed, INVALID_FONT).expect("corrupt font");
    #[cfg(windows)]
    let deny_delete = {
        use std::os::windows::fs::OpenOptionsExt as _;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(1) // FILE_SHARE_READ, but not FILE_SHARE_DELETE
            .open(&installed)
            .expect("hold the corrupt font open without delete sharing")
    };
    #[cfg(not(windows))]
    {
        fs::remove_file(&installed).expect("clear the font path");
        fs::create_dir(&installed).expect("obstruct the font path");
    }
    let (mut app, registrations) = start(&fixture);
    app.wait_for_within(
        "text:Removal failed: the font could not be deleted from MarkTurbo's data folder.",
        wait,
    )
    .expect("restore reports the removal failure");
    app.wait_for("id:settings-cjk-font-remove")
        .expect("retry removal on restore");
    assert!(
        !app.screen()
            .matches("id:settings-cjk-font-download")
            .expect("valid download selector"),
        "download is hidden after restore removal failure"
    );
    app.wait_for("id:settings-cjk-font-retry")
        .expect("retry offered beside remove with the file on disk");
    assert!(installed.exists());
    assert!(
        !registrations
            .lock()
            .unwrap()
            .iter()
            .any(|family| family == "KaTeX_Main")
    );
    #[cfg(windows)]
    drop(deny_delete);
    #[cfg(not(windows))]
    fs::remove_dir(&installed).expect("clear the obstruction");
    app.press("id:settings-cjk-font-remove")
        .expect("retry removal");
    app.wait_for("text:Not installed. Chinese text uses the system's font.")
        .expect("no font was applied before removal");
    assert!(!installed.exists());
    assert_eq!(request_count(), 0);
    drop(app);

    // Keep restore pending while Settings opens: the stale-part sweep first
    // waits for the lifecycle lock held by another instance.
    fs::write(&installed, INVALID_FONT).expect("corrupt font");
    let stale = fixture.config().join("data/.companion-font-crashed.part");
    File::create(&stale)
        .and_then(|file| file.set_times(FileTimes::new().set_modified(SystemTime::UNIX_EPOCH)))
        .expect("stale partial download");
    let lock = File::create(fixture.config().join("data/.companion-font.lock"))
        .expect("lifecycle lock file");
    lock.lock().expect("hold the lifecycle lock");
    let (mut app, registrations) = start(&fixture);
    app.wait_for("text:Applying…").expect("restore pending");
    assert!(
        app.screen()
            .matches("id:settings-cjk-font-disclosure")
            .expect("valid disclosure selector"),
        "the disclosure stays while restore applies: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.screen()
            .matches("id:settings-cjk-font-download")
            .expect("valid download selector"),
        "download is hidden while restore is applying"
    );
    assert_eq!(request_count(), 0);
    drop(lock);
    app.wait_for("id:settings-cjk-font-download")
        .expect("download offered once restore finds no valid copy");
    assert!(!installed.exists(), "restore discarded the corrupt copy");
    assert!(
        !stale.exists(),
        "restore discarded the stale partial download"
    );
    // Absent: the disclosure and the action, and nothing fetched.
    app.wait_for("id:settings-cjk-font")
        .expect("the Chinese font entry");
    app.wait_for("text:Not installed. Chinese text uses the system's font.")
        .expect("absent status");
    app.wait_for("id:settings-cjk-font-disclosure")
        .expect("the disclosure");
    let disclosure = app
        .screen()
        .texts()
        .into_iter()
        .find(|text| text.starts_with("Source Han Sans CN by Adobe"))
        .expect("the disclosure's text");
    for named in [
        "raw.githubusercontent.com",
        "15.6 MB",
        "SIL Open Font License",
        "No document content is sent",
    ] {
        assert!(disclosure.contains(named), "{named} in {disclosure:?}");
    }
    app.wait_for("id:settings-cjk-font-download")
        .expect("the download action");
    app.idle(Duration::from_millis(300)).expect("idle");
    assert_eq!(request_count(), 0, "no request before the press");
    assert!(
        !registrations
            .lock()
            .unwrap()
            .iter()
            .any(|family| family == "KaTeX_Main"),
        "the app's embedded faces do not register the fixture family"
    );

    // Failed: the wrong bytes are refused, with the reason and a retry.
    app.press("id:settings-cjk-font-download")
        .expect("download");
    app.wait_for_within(
        "text:Download failed: the file was not the expected font, so it was discarded.",
        wait,
    )
    .expect("the verification failure");
    app.wait_for("id:settings-cjk-font-retry")
        .expect("the retry action");
    assert!(!installed.exists(), "an unverified file was kept");

    // Installed: the retry fetches the expected font and applies it.
    app.press("id:settings-cjk-font-retry").expect("retry");
    app.wait_for_within(
        "text:Installed and applied: Chinese text is set in Source Han Sans CN.",
        wait,
    )
    .expect("installed");
    app.wait_for("id:settings-cjk-font-remove")
        .expect("the remove action");
    assert!(
        registrations
            .lock()
            .unwrap()
            .iter()
            .any(|family| family == "KaTeX_Main"),
        "the companion face was registered"
    );
    assert!(!app.shows("Download and apply"));
    assert_eq!(std::fs::read(&installed).expect("installed file"), FONT);
    assert_eq!(request_count(), 2);
    drop(app);

    // A later launch applies it from disk, without a request.
    let (mut app, registrations) = start(&fixture);
    app.wait_for_within(
        "text:Installed and applied: Chinese text is set in Source Han Sans CN.",
        wait,
    )
    .expect("restored at startup");
    assert!(
        registrations
            .lock()
            .unwrap()
            .iter()
            .any(|family| family == "KaTeX_Main"),
        "the restored companion face was registered"
    );
    assert_eq!(request_count(), 2, "startup fetched nothing");

    fs::remove_file(&installed).expect("clear the installed file");
    fs::create_dir(&installed).expect("make the file path unremovable as a file");
    app.press("id:settings-cjk-font-remove").expect("remove");
    app.wait_for_within(
        "text:Removal failed: the font could not be deleted from MarkTurbo's data folder.",
        wait,
    )
    .expect("removal disk failure");
    app.wait_for("id:settings-cjk-font-remove")
        .expect("retry removal");
    app.wait_for("id:settings-cjk-font-retry")
        .expect("retry offered beside remove");
    assert!(
        !app.screen()
            .matches("id:settings-cjk-font-download")
            .expect("valid download selector"),
        "download is hidden after removal failure"
    );
    fs::remove_dir(&installed).expect("clear the obstruction");
    fs::write(&installed, FONT).expect("put the font back");

    // Removed: the file goes; the face stays until a restart.
    app.press("id:settings-cjk-font-remove").expect("remove");
    app.wait_for_within(
        "text:Removed. Chinese text keeps Source Han Sans CN until MarkTurbo restarts.",
        wait,
    )
    .expect("removed");
    app.wait_for("id:settings-cjk-font-download")
        .expect("downloadable again");
    assert!(!installed.exists(), "the file was removed");
    let download_at = bounds(&app, "settings-cjk-font-download").origin.y.0;
    app.press("id:settings-cjk-font-download")
        .expect("download again");
    app.wait_for("id:settings-cjk-font-cancel")
        .expect("cancel offered");
    assert!(
        app.screen()
            .matches("id:settings-cjk-font-disclosure")
            .expect("valid disclosure selector"),
        "the disclosure stays through the download: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        bounds(&app, "settings-cjk-font-cancel").origin.y.0,
        download_at,
        "the action row does not move when the download starts"
    );
    endpoint
        .requests()
        .recv_timeout(wait)
        .expect("the third request reached the server before Cancel");
    app.press("id:settings-cjk-font-cancel").expect("cancel");
    app.wait_for_within(
        "text:Removed. Chinese text keeps Source Han Sans CN until MarkTurbo restarts.",
        wait,
    )
    .expect("cancelling preserves the applied face's restart status");
    assert!(!installed.exists(), "cancelling did not install a file");
    drop(app);

    // Registration failures are reported after a verified file reaches nsh.
    // Keep room for an unexpected fetch during restore.
    let invalid_endpoint = serve_font(2, INVALID_FONT, false, None);
    let mut invalid_request_count = request_counter(&invalid_endpoint);
    mt_app::companion::serve_companion_from(invalid_endpoint.base_url(), INVALID_FONT);
    let (mut app, _) = start(&fixture);
    app.wait_for("id:settings-cjk-font-download")
        .expect("download offered once restore finds no valid copy");
    app.press("id:settings-cjk-font-download")
        .expect("download the invalid font");
    app.wait_for_within(
        "text:The font could not be registered and was not applied.",
        wait,
    )
    .expect("registration failure");
    assert!(!app.shows("Installed and applied: Chinese text is set in Source Han Sans CN."));
    app.wait_for("id:settings-cjk-font-remove")
        .expect("remove after registration failure");
    app.wait_for("id:settings-cjk-font-retry")
        .expect("retry offered beside remove while the file is on disk");
    assert_eq!(
        std::fs::read(&installed).expect("verified font file"),
        INVALID_FONT
    );
    assert_eq!(invalid_request_count(), 1);
    drop(app);

    // Restore uses the same registration result and does not claim success.
    let (mut app, _) = start(&fixture);
    app.wait_for_within(
        "text:The font could not be registered and was not applied.",
        wait,
    )
    .expect("registration failure on restore");
    app.wait_for("id:settings-cjk-font-remove")
        .expect("remove after registration failure on restore");
    app.press("id:settings-cjk-font-remove")
        .expect("remove the verified but unregistered file");
    app.wait_for("id:settings-cjk-font-download")
        .expect("downloadable again");
    app.wait_for("text:Not installed. Chinese text uses the system's font.")
        .expect("no font is applied after removing an unregistered copy");
    assert!(!installed.exists());
    assert_eq!(invalid_request_count(), 1);
}
