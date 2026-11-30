//! The one app fixture of the integration tests.
//!
//! A test's app reads its config and data directories, its recovery lock
//! namespace and the startup document from process-global variables, and
//! tests in a binary run as threads of one process. The fixture owns those
//! variables, the lock that serializes them and the temporary tree they
//! point at; `Start` carries the engine choices a test used to make by hand.
#![allow(dead_code)] // Each test binary uses a subset of these options.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::SystemTime;

use nsh_core::platform::{ColorScheme, Idiom, Os};
use nsh_core::time::Clock;
use nsh_engine::{EngineConfig, Points, Root};
use nsh_testing::Headless;

static APP_LOCK: Mutex<()> = Mutex::new(());

/// One integration test's process-wide app state: the lock, the config tree
/// and the environment every `AppState` reads at startup.
pub struct AppFixture {
    config: tempfile::TempDir,
    _lock: MutexGuard<'static, ()>,
}

impl AppFixture {
    /// Takes the process lock and points the app's config and data
    /// directories at a fresh tree; the fixture owns them until it drops.
    pub fn new() -> Self {
        let lock = APP_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let config = tempfile::tempdir().expect("config dir");
        // SAFETY: the fixture holds the process lock for its whole life, so
        // no other test in this binary reads the environment concurrently.
        unsafe {
            std::env::remove_var("MARKTURBO_OPEN");
            std::env::set_var("MARKTURBO_CONFIG_DIR", config.path());
            std::env::set_var("MARKTURBO_DATA_DIR", config.path().join("data"));
            std::env::set_var(
                "MARKTURBO_TEST_LOCK_NAMESPACE",
                std::process::id().to_string(),
            );
        }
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
        // SAFETY: the fixture holds the process lock.
        unsafe { std::env::set_var(name, value) };
    }

    pub fn remove_var(&self, name: &str) {
        // SAFETY: the fixture holds the process lock.
        unsafe { std::env::remove_var(name) };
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
        app.set_viewport(nsh_core::Size::new(
            Points(start.width),
            Points(start.height),
        ))
        .expect("the fixture viewport");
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
        app.set_viewport(nsh_core::Size::new(
            Points(start.width),
            Points(start.height),
        ))
        .expect("the fixture viewport");
        app
    }
}

/// One start's engine options; [`AppFixture::start`] uses the defaults.
#[derive(Default)]
pub struct Start {
    os: Option<Os>,
    idiom: Option<Idiom>,
    color_scheme: Option<ColorScheme>,
    width: f32,
    height: f32,
    clock: Option<Clock>,
    reduce_motion: bool,
    open: Option<PathBuf>,
    clear_open: bool,
}

impl Start {
    pub fn new() -> Self {
        Self {
            width: 1280.0,
            height: 800.0,
            ..Self::default()
        }
    }

    pub fn viewport(mut self, width: f32, height: f32) -> Self {
        self.width = width;
        self.height = height;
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
        // SAFETY: the fixture holds the process lock across the start.
        unsafe {
            if let Some(open) = &self.open {
                std::env::set_var("MARKTURBO_OPEN", open);
            } else if self.clear_open {
                std::env::remove_var("MARKTURBO_OPEN");
            }
        }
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
