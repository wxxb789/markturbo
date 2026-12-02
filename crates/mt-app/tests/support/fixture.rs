//! The one app fixture of the integration tests.
//!
//! A test's app reads its config and data directories, its recovery lock
//! namespace and the startup document from process-global variables, and
//! tests in a binary run as threads of one process. The fixture owns those
//! variables, the process-wide lock that serializes them
//! ([`mt_app::test_env::lock`], one per test binary), the temporary tree
//! they point at, and the variables' previous values, which the lock's drop
//! restores; `Start` carries the engine choices a test used to make by hand.
#![allow(dead_code)] // Each test binary uses a subset of these options.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use nsh_core::platform::{ColorScheme, Idiom, Os};
use nsh_core::time::Clock;
use nsh_engine::{EngineConfig, Points, Root};
use nsh_testing::Headless;

/// One integration test's process-wide app state: the lock, the config tree
/// and the environment every `AppState` reads at startup.
pub struct AppFixture {
    config: tempfile::TempDir,
    _lock: mt_app::test_env::EnvLock,
}

impl AppFixture {
    /// Takes the process lock and points the app's config and data
    /// directories at a fresh tree; the fixture owns them until it drops.
    pub fn new() -> Self {
        let lock = mt_app::test_env::lock();
        let config = tempfile::tempdir().expect("config dir");
        mt_app::test_env::remove_var("MARKTURBO_OPEN");
        mt_app::test_env::set_var("MARKTURBO_CONFIG_DIR", config.path());
        mt_app::test_env::set_var("MARKTURBO_DATA_DIR", config.path().join("data"));
        mt_app::test_env::set_var(
            "MARKTURBO_TEST_LOCK_NAMESPACE",
            std::process::id().to_string(),
        );
        Self {
            config,
            _lock: lock,
        }
    }

    pub fn config(&self) -> &Path {
        self.config.path()
    }

    pub fn data(&self) -> PathBuf {
        self.config.path().join("data")
    }

    /// Sets one more process-global variable under the fixture's lock.
    pub fn set_var(&self, name: &str, value: impl AsRef<OsStr>) {
        mt_app::test_env::set_var(name, value);
    }

    pub fn remove_var(&self, name: &str) {
        mt_app::test_env::remove_var(name);
    }

    /// Moves the process's working directory under the fixture's lock.
    pub fn set_current_dir(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        mt_app::test_env::set_current_dir(path)
    }

    pub fn start(&self) -> Headless {
        self.start_with(Start::new())
    }

    pub fn start_with(&self, start: Start) -> Headless {
        self.start_root(start, Root::of::<mt_app::App>())
    }

    pub fn start_root(&self, start: Start, root: Root) -> Headless {
        let mut engine = EngineConfig::new(root);
        start.apply(&mut engine);
        let mut app = Headless::start(engine).expect("start the app");
        start.apply_viewport(&mut app);
        app
    }

    pub fn start_with_text_engine<M, F>(&self, start: Start, text_engine: F) -> Headless
    where
        M: nsh_core::TextEngine + 'static,
        F: FnOnce() -> M + Send + 'static,
    {
        let mut engine = EngineConfig::new(Root::of::<mt_app::App>());
        start.apply(&mut engine);
        let mut app = Headless::start_with_text_engine(engine, text_engine).expect("start the app");
        start.apply_viewport(&mut app);
        app
    }
}

/// One start's engine options; [`AppFixture::start`] uses the defaults.
#[derive(Default)]
pub struct Start {
    os: Option<Os>,
    idiom: Option<Idiom>,
    color_scheme: Option<ColorScheme>,
    viewport: Option<(f32, f32)>,
    clock: Option<Clock>,
    reduce_motion: bool,
    open: Option<PathBuf>,
    clear_open: bool,
}

impl Start {
    pub fn new() -> Self {
        Self {
            viewport: Some((1280.0, 800.0)),
            ..Self::default()
        }
    }

    pub fn viewport(mut self, width: f32, height: f32) -> Self {
        self.viewport = Some((width, height));
        self
    }

    /// Starts on the engine's own default viewport, with no viewport step:
    /// a test that observes the first mount installs its observer before any
    /// step and sets its viewport after.
    pub fn without_viewport_step(mut self) -> Self {
        self.viewport = None;
        self
    }

    pub fn os(mut self, os: Os) -> Self {
        self.os = Some(os);
        self
    }

    pub fn idiom(mut self, idiom: Idiom) -> Self {
        self.idiom = Some(idiom);
        self
    }

    pub fn light(mut self) -> Self {
        self.color_scheme = Some(ColorScheme::Light);
        self
    }

    pub fn manual_clock(mut self) -> Self {
        self.clock = Some(Clock::manual(SystemTime::now()));
        self
    }

    pub fn reduce_motion(mut self) -> Self {
        self.reduce_motion = true;
        self
    }

    pub fn open(mut self, path: impl Into<PathBuf>) -> Self {
        self.open = Some(path.into());
        self.clear_open = false;
        self
    }

    pub fn clear_open(mut self) -> Self {
        self.open = None;
        self.clear_open = true;
        self
    }

    fn apply(&self, engine: &mut EngineConfig) {
        if let Some(os) = self.os {
            engine.environment.os = os;
        }
        if let Some(idiom) = self.idiom {
            engine.environment.idiom = idiom;
        }
        if let Some(color_scheme) = self.color_scheme {
            engine.environment.color_scheme = color_scheme;
        }
        if self.reduce_motion {
            engine.environment.reduce_motion = true;
        }
        if let Some(clock) = self.clock.clone() {
            engine.clock = clock;
        }
        if let Some(open) = &self.open {
            mt_app::test_env::set_var("MARKTURBO_OPEN", open);
        } else if self.clear_open {
            mt_app::test_env::remove_var("MARKTURBO_OPEN");
        }
    }

    fn apply_viewport(&self, app: &mut Headless) {
        let Some((width, height)) = self.viewport else {
            return;
        };
        app.set_viewport(nsh_core::Size::new(Points(width), Points(height)))
            .expect("the fixture viewport");
    }
}

/// Opens the Settings page from the title row's menu.
pub fn open_settings(app: &mut Headless) {
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-settings").expect("open settings");
    app.wait_for("id:settings-page").expect("settings page");
}

/// Opens `folder` through the welcome's folder picker.
pub fn open_folder(app: &mut Headless, folder: &Path) {
    app.on_pick_paths(vec![folder.to_path_buf()])
        .expect("answer the folder picker");
    app.press("id:welcome-open-folder")
        .expect("open the folder");
    app.wait_for("id:workspace-home").expect("the workspace");
}
