use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tempfile::TempDir;

use mt_core::Document;
use mt_core::credentials::CredentialVault;
use mt_core::model::{EndpointIdentity, Provider};
use mt_core::settings::Language;
use mt_core::test_support::credentials::FakeCredentialStore;
use mt_core::translate::TranslationService;
use mt_core::translate::bilingual::BilingualDocument;
use mt_core::translate::cache::{CacheBudget, CacheEntry, TranslationCache};
use mt_core::translate::provider::TranslationIdentity;
use nsh_core::geometry::{point, px};
use nsh_engine::EngineConfig;
use nsh_testing::{DragOptions, Headless};

use crate::state::AppState;
use crate::ui::tokens;

use super::*;

mod bloom;
mod stale;

use self::bloom::bloom_opacity;

const SOURCE: &str = "# Deployment\n\nRead the runbook before shipping.\n\n```rust\nlet kept = 1;\n```\n\nA final paragraph.\n";

static SCENARIO_LOCK: Mutex<()> = Mutex::new(());
static SCENARIO: Mutex<Option<Scenario>> = Mutex::new(None);

/// The cache directory the current headless test owns. A `TempDir` never
/// names the real per-user data directory, so a run cannot read or clear the
/// user's cache; nextest isolates each test in its own process.
static TEST_CACHE: Mutex<Option<(TempDir, PathBuf)>> = Mutex::new(None);

struct Scenario {
    source: String,
    cache: bool,
    translate: bool,
    fail_read: bool,
    service: Option<Arc<dyn TranslationService>>,
}

impl Default for Scenario {
    fn default() -> Self {
        Self {
            source: SOURCE.to_owned(),
            cache: false,
            translate: false,
            fail_read: false,
            service: None,
        }
    }
}

/// Every provider call's inputs, in order.
#[derive(Default)]
struct Recording {
    calls: Mutex<Vec<Vec<String>>>,
}

impl Recording {
    fn calls(&self) -> Vec<Vec<String>> {
        self.calls.lock().expect("the calls").clone()
    }

    fn call_count(&self) -> usize {
        self.calls.lock().expect("the calls").len()
    }
}

impl TranslationService for Recording {
    fn translate(&self, texts: &[String], _target_lang: &str) -> anyhow::Result<Vec<String>> {
        self.calls.lock().expect("the calls").push(texts.to_vec());
        Ok(texts.iter().map(|text| format!("译{text}")).collect())
    }
}

/// A provider call that stays open until the test releases it.
struct Gated {
    started: Mutex<Option<Sender<()>>>,
    release: Mutex<Option<Receiver<()>>>,
    calls: Mutex<Vec<Vec<String>>>,
}

impl Gated {
    fn new(started: Sender<()>, release: Receiver<()>) -> Self {
        Self {
            started: Mutex::new(Some(started)),
            release: Mutex::new(Some(release)),
            calls: Mutex::new(Vec::new()),
        }
    }
}

impl TranslationService for Gated {
    fn translate(&self, _texts: &[String], _target_lang: &str) -> anyhow::Result<Vec<String>> {
        anyhow::bail!("the gated fake only supports the bounded path")
    }

    fn translate_with(
        &self,
        texts: &[String],
        _target_lang: &str,
        _cancelled: &std::sync::atomic::AtomicBool,
        _timeout: Duration,
    ) -> anyhow::Result<Vec<String>> {
        self.calls.lock().expect("the calls").push(texts.to_vec());
        if let Some(started) = self.started.lock().expect("started").take() {
            let _ = started.send(());
        }
        if let Some(release) = self.release.lock().expect("release").take() {
            let _ = release.recv_timeout(Duration::from_secs(10));
        }
        Ok(texts.iter().map(|text| format!("译{text}")).collect())
    }
}

static LAST_STORE: Mutex<Option<Arc<FakeCredentialStore>>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, ()> {
    SCENARIO_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn set_scenario(scenario: Scenario) {
    *SCENARIO
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(scenario);
}

fn configure(state: &AppState) {
    state.settings.update(|settings| {
        settings.model_provider = Provider::OpenAiChat.key().to_owned();
        settings.model_name = "translation-model".to_owned();
        settings.model_base_url = "http://127.0.0.1:8000/v1".to_owned();
        settings.translate_to = "zh".to_owned();
    });
}

fn seed(state: &AppState, source: &str) {
    let identity = TranslationIdentity::from_settings(&state.settings.get_untracked())
        .expect("identity")
        .expect("provider");
    let cache_identity = identity.cache_identity("zh");
    let document =
        BilingualDocument::new(&Document::new(Some("plan.md".into()), source.to_owned()));
    let cache = state.translation_cache();
    let entries = document
        .translatable_blocks()
        .into_iter()
        .map(|index| {
            let block = document.block(index).expect("block");
            CacheEntry::new(
                cache_identity.block_key(block.source.as_bytes()),
                block.source.len() as u64,
                format!("缓存块 {index}。{}\n\n", "内容".repeat(60)),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(cache.store(cache.epoch(), &entries), entries.len());
}

#[component]
fn Harness() -> impl IntoElement {
    crate::ui::fonts::register();
    let scenario = SCENARIO
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
        .expect("a scenario");
    let store = Arc::new(FakeCredentialStore::new());
    *LAST_STORE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Arc::clone(&store));
    if scenario.fail_read {
        store.set_fail_read(true);
    } else {
        let endpoint =
            EndpointIdentity::parse(Provider::OpenAiChat, Some("http://127.0.0.1:8000/v1"))
                .expect("endpoint");
        store.insert(endpoint.credential_target().as_str(), "placeholder");
    }
    let state = AppState::with_vault(CredentialVault::with_test_store(store));
    let path = test_cache_path();
    let dir = path.parent().expect("the temp cache directory");
    let cache = TranslationCache::open_in(dir, CacheBudget::default(), true);
    let _ = cache.clear();
    state.install_translation_cache_for_test(cache);
    configure(&state);
    if let Some(service) = scenario.service.clone() {
        crate::state::set_translation_service_for_test(&state, Some(service));
    }
    state.new_document();
    let tab = state.active_tab().expect("the new document");
    tab.text.set(SharedString::from(scenario.source.clone()));
    tab.dirty.set(false);
    if scenario.cache {
        seed(&state, &scenario.source);
    }
    if scenario.translate {
        state.translate_active();
    }
    #[cfg(test)]
    let probe_state = state.clone();
    let root = view()
        .flex_1()
        .h(relative(1.0))
        .w_full()
        .flex_col()
        .bg(move || tokens::palette().room)
        .text_color(move || tokens::palette().ink)
        .font_family(tokens::FONT_UI)
        .text_size(px(tokens::TYPE_UI))
        .line_height(px(tokens::TYPE_UI_LINE))
        .child(crate::ui::shell::shell(
            state,
            Language::English,
            tokens::Layout::of(1440.0),
        ));
    #[cfg(test)]
    let root = root.child(
        view()
            .test_id("bilingual-editor-line-probe")
            .child(prims::faint(move || {
                SharedString::from(format!(
                    "editor-line: {}",
                    probe_state.bilingual_editor_line.get()
                ))
            })),
    );
    root
}

fn start() -> Headless {
    start_with(false)
}

fn start_with(reduce_motion: bool) -> Headless {
    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<Harness>().tokens(tokens::theme()));
    config.environment.reduce_motion = reduce_motion;
    let mut app = Headless::start(config).expect("start the bilingual harness");
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1440.0),
        nsh_core::Points(900.0),
    ))
    .expect("viewport");
    app
}

fn to_view(app: &mut Headless, target: &str) {
    for _ in 0..4 {
        app.press("id:title-view").expect("the view control");
        app.next_frame(Duration::from_millis(16))
            .expect("advance the view track");
        let label = app
            .screen()
            .accessibility(Some("id:title-view"))
            .expect("the view control")
            .and_then(|node| node.label)
            .unwrap_or_default();
        if label.starts_with(target) {
            return;
        }
    }
    panic!(
        "the view never reached {target}: {:?}",
        app.screen().accessibility(Some("id:title-view"))
    );
}

fn to_preview(app: &mut Headless) {
    to_view(app, "View: Preview");
}

fn hold_send(app: &mut Headless) {
    app.drag_and_hold(
        "id:consent-send",
        point(px(0.0), px(0.0)),
        DragOptions::default(),
    )
    .expect("hold the send control");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while app
        .screen()
        .matches("id:consent-card")
        .expect("the consent selector")
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the consent hold never authorized: {:?}",
            app.screen().texts()
        );
        app.next_frame(Duration::from_millis(16))
            .expect("advance the hold");
    }
    app.drop_held().expect("release the send control");
}

fn long_source() -> String {
    let mut source = String::new();
    for index in 0..12 {
        source.push_str(&format!(
            "## Section {index}\n\nParagraph {index} carries enough words to make a tall block that scrolls.\n\n"
        ));
    }
    source
}

fn fresh_cache() {
    let dir = tempfile::tempdir().expect("a temp cache directory");
    let path = dir.path().join("translation-cache.db");
    let _ = TranslationCache::open_in(dir.path(), CacheBudget::default(), true).clear();
    *TEST_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((dir, path));
}

fn test_cache_path() -> PathBuf {
    let mut current = TEST_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if current.is_none() {
        let dir = tempfile::tempdir().expect("a temp cache directory");
        let path = dir.path().join("translation-cache.db");
        *current = Some((dir, path));
    }
    current.as_ref().expect("the temp cache").1.clone()
}

fn store_reads() -> u64 {
    LAST_STORE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map_or(0, |store| store.reads())
}

fn cache_file() -> std::path::PathBuf {
    test_cache_path()
}

fn open_menu_item(app: &mut Headless, item_id: &str) {
    app.press("id:title-settings").expect("open the menu");
    app.press(item_id).expect("menu item");
}

fn open_settings(app: &mut Headless) {
    open_menu_item(app, "id:title-menu-settings");
    app.wait_for("id:settings-page").expect("the page");
}

fn close_settings(app: &mut Headless) {
    app.press("id:settings-close").expect("close Settings");
    app.wait_for_gone("id:settings-page", Duration::from_secs(2))
        .expect("Settings closed");
}

fn settle(app: &mut Headless, frames: usize) {
    for _ in 0..frames {
        app.next_frame(Duration::from_millis(16)).expect("settle");
    }
}

fn start_gated() -> (Headless, Sender<()>) {
    fresh_cache();
    let (started, started_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let service = Arc::new(Gated::new(started, release_rx));
    set_scenario(Scenario {
        translate: true,
        service: Some(service),
        ..Scenario::default()
    });
    let mut app = start();
    app.wait_for("id:consent-card").expect("the disclosure");
    hold_send(&mut app);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while started_rx.try_recv().is_err() {
        assert!(
            std::time::Instant::now() < deadline,
            "the request never started: {:?}",
            app.screen().texts()
        );
        app.next_frame(Duration::from_millis(16)).expect("frame");
    }
    (app, release)
}

fn right_block_y(app: &Headless) -> f32 {
    app.screen()
        .layout("id:bilingual-right-block-2")
        .expect("layout")
        .expect("block")
        .bounds
        .origin
        .y
        .0
}

fn start_long_preview(reduce_motion: bool) -> Headless {
    fresh_cache();
    set_scenario(Scenario {
        source: long_source(),
        cache: true,
        translate: true,
        fail_read: true,
        ..Scenario::default()
    });
    let mut app = start_with(reduce_motion);
    app.wait_for("id:bilingual-right-block-2 >> text:/缓存块/")
        .expect("the cache-hit pane");
    app.press_key("mod+e").expect("split");
    to_preview(&mut app);
    app.wait_for("id:bilingual-left-scroll")
        .expect("the left pane");
    app
}

#[test]
fn a_cache_hit_renders_the_right_pane_without_consent_or_heat() {
    let _guard = lock();
    set_scenario(Scenario {
        source: SOURCE.to_owned(),
        cache: true,
        translate: true,
        fail_read: true,
        service: None,
    });
    let mut app = start();
    app.wait_for("id:bilingual-surface")
        .expect("the bilingual surface");
    assert!(
        !app.screen().matches("id:consent-card").expect("consent"),
        "a cache hit opened a consent card: {:?}",
        app.screen().texts()
    );
    app.wait_for("id:bilingual-right-block-2 >> text:/缓存块/")
        .unwrap_or_else(|error| {
            panic!(
                "the translated pane: {error}; texts: {:?}",
                app.screen().texts()
            )
        });
    assert!(
        !app.screen().matches("id:bilingual-heat").expect("heat"),
        "a cache hit emitted heat"
    );
    assert_eq!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("source"),
        Some(SOURCE),
        "the source buffer changed"
    );
    assert!(
        !app.screen().matches("id:title-dirty").expect("dirty mark"),
        "the source tab was dirtied"
    );
}

#[test]
fn uncached_consent_discloses_blocks_and_cancel_sends_nothing() {
    let _guard = lock();
    fresh_cache();
    let service = Arc::new(Recording::default());
    set_scenario(Scenario {
        translate: true,
        service: Some(service.clone()),
        ..Scenario::default()
    });
    let mut app = start();
    app.wait_for("id:consent-card")
        .expect("the translation disclosure");
    assert!(service.calls().is_empty(), "a request left before consent");
    let rows = app
        .screen()
        .count("text:translation block")
        .expect("the block rows");
    assert!(rows >= 2, "the card named {rows} blocks");
    assert!(
        app.shows("Content total"),
        "the card totals the prose bytes"
    );
    let bilingual =
        BilingualDocument::new(&Document::new(Some("plan.md".into()), SOURCE.to_owned()));
    let expected: usize = bilingual
        .translatable_blocks()
        .into_iter()
        .map(|index| bilingual.block(index).expect("block").input_bytes())
        .sum();
    assert!(
        app.shows(&format!("{expected} B")),
        "the card did not disclose the exact {expected} prose bytes: {:?}",
        app.screen().texts()
    );
    assert!(
        app.wait_for("id:consent-destination").is_ok(),
        "the endpoint identity is disclosed"
    );
    app.press("id:consent-cancel-button")
        .expect("cancel the translation");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the card closed");
    assert!(service.calls().is_empty(), "cancel still sent a request");
    assert_eq!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("source"),
        Some(SOURCE)
    );
    assert!(!app.screen().matches("id:title-dirty").expect("dirty"));
}

#[test]
fn approving_consent_populates_copies_and_reruns_from_cache() {
    let _guard = lock();
    fresh_cache();
    let service = Arc::new(Recording::default());
    set_scenario(Scenario {
        translate: true,
        service: Some(service.clone()),
        ..Scenario::default()
    });
    let mut app = start();
    app.wait_for("id:consent-card").expect("the disclosure");
    hold_send(&mut app);
    app.wait_for("id:bilingual-right-block-2 >> text:/译/")
        .expect("the unlocked translation");
    assert!(
        app.screen().matches("id:bilingual-heat").expect("heat"),
        "model output did not emit light"
    );
    assert_eq!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("source"),
        Some(SOURCE)
    );
    assert!(!app.screen().matches("id:title-dirty").expect("dirty"));

    app.press("id:bilingual-copy")
        .expect("copy the translation");
    app.wait_until("the clipboard", Duration::from_secs(2), |screen| {
        screen
            .clipboard()
            .is_some_and(|text| text.contains("译") && text.contains("```rust"))
    })
    .expect("the translated Markdown reached the clipboard");
    assert!(!app.screen().matches("id:title-dirty").expect("dirty"));

    let calls = service.call_count();
    let reads = store_reads();
    open_menu_item(&mut app, "id:title-menu-translate");
    app.wait_for("id:bilingual-status >> text:Served from the local cache.")
        .expect("the cache-hit status");
    assert!(
        !app.screen().matches("id:consent-card").expect("consent"),
        "a full cache hit opened consent"
    );
    assert_eq!(service.call_count(), calls, "a cache hit called the model");
    assert_eq!(store_reads(), reads, "a cache hit read the credential");
    assert!(
        !app.screen().matches("id:bilingual-heat").expect("heat"),
        "a cache hit emitted light"
    );
}

#[test]
fn model_arrival_ignites_heat_and_a_cache_hit_stays_cold() {
    let _guard = lock();
    fresh_cache();
    let service = Arc::new(Recording::default());
    set_scenario(Scenario {
        translate: true,
        service: Some(service.clone()),
        ..Scenario::default()
    });
    let mut app = start();
    let batches = Arc::new(Mutex::new(Vec::new()));
    app.observe({
        let batches = batches.clone();
        move |_, batch| {
            batches
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .extend(batch.items.iter().cloned());
        }
    });
    app.wait_for("id:consent-card").expect("the disclosure");
    assert!(
        bloom_opacity(&app, &batches).unwrap_or(0.0) < 0.01,
        "the bloom was hot before any remote answer"
    );
    hold_send(&mut app);
    app.wait_for("id:bilingual-right-block-2 >> text:/译/")
        .expect("the model translation");
    app.wait_for("id:bilingual-bloom")
        .expect("the arrival's bloom mounted");
    settle(&mut app, 2);
    let ignited = bloom_opacity(&app, &batches).expect("the bloom's animated opacity binding");
    assert!(
        ignited > 0.0,
        "the model arrival never ignited the bloom: {ignited}"
    );

    open_menu_item(&mut app, "id:title-menu-translate");
    app.wait_for("id:bilingual-status >> text:Served from the local cache.")
        .expect("the cache-hit rerun");
    assert!(
        !app.screen().matches("id:bilingual-heat").expect("heat"),
        "a full cache hit emitted light"
    );
    assert!(
        bloom_opacity(&app, &batches).unwrap_or(0.0) < 0.01,
        "the cache hit left a hot bloom"
    );
}

#[test]
fn editing_one_paragraph_sends_only_that_block() {
    let _guard = lock();
    fresh_cache();
    let service = Arc::new(Recording::default());
    set_scenario(Scenario {
        translate: true,
        service: Some(service.clone()),
        ..Scenario::default()
    });
    let mut app = start();
    app.wait_for("id:consent-card").expect("the disclosure");
    hold_send(&mut app);
    app.wait_for("id:bilingual-right-block-2 >> text:/译/")
        .expect("the first translation");
    app.type_text("label:Markdown source", " Edited.")
        .expect("edit the final paragraph");
    app.wait_for("id:title-dirty").expect("the edit is dirty");
    open_menu_item(&mut app, "id:title-menu-translate");
    app.wait_for("id:consent-card")
        .expect("the second disclosure");
    assert_eq!(
        app.screen()
            .count("text:translation block")
            .expect("the block rows"),
        1,
        "an unchanged block entered the second request"
    );
    let before = service.call_count();
    hold_send(&mut app);
    app.wait_until(
        "the changed block's request",
        Duration::from_secs(10),
        |_| service.call_count() == before + 1,
    )
    .expect("the changed block was sent");
    let calls = service.calls();
    let last = calls.last().expect("the last call");
    assert_eq!(last.len(), 1, "the request carried {} segments", last.len());
    assert!(last[0].contains("Edited"), "the request was {:?}", last[0]);
}

#[test]
fn switching_the_model_isolates_the_cache() {
    let _guard = lock();
    fresh_cache();
    let service = Arc::new(Recording::default());
    set_scenario(Scenario {
        translate: true,
        service: Some(service.clone()),
        ..Scenario::default()
    });
    let mut app = start();
    app.wait_for("id:consent-card")
        .expect("the first disclosure");
    hold_send(&mut app);
    app.wait_for("id:bilingual-right-block-2 >> text:/译/")
        .expect("the first translation");
    open_settings(&mut app);
    app.type_text("id:settings-model", "-other")
        .expect("change the model");
    close_settings(&mut app);
    open_menu_item(&mut app, "id:title-menu-translate");
    app.wait_for("id:consent-card")
        .expect("the new model missed the old cache");
    assert!(
        app.screen()
            .count("text:translation block")
            .expect("the rows")
            > 0
    );
}

#[test]
fn the_left_pane_follows_the_view_mode_and_keeps_the_editor_mounted() {
    let _guard = lock();
    fresh_cache();
    set_scenario(Scenario {
        cache: true,
        translate: true,
        fail_read: true,
        ..Scenario::default()
    });
    let mut app = start();
    app.wait_for("id:bilingual-right-block-2 >> text:/缓存块/")
        .expect("the cache-hit pane");
    assert!(
        app.screen().matches("id:source-editor").expect("editor"),
        "the editable source is not mounted in Edit"
    );
    app.press_key("mod+e").expect("split");
    app.wait_for("id:bilingual-right-scroll")
        .expect("the translated pane in Split");
    assert!(
        app.screen().matches("id:source-editor").expect("editor"),
        "Split lost the mounted editor"
    );
    to_preview(&mut app);
    app.wait_for("id:bilingual-left-scroll")
        .expect("the rendered source pane");
    app.wait_for("id:bilingual-left-block-0 >> text:Deployment")
        .expect("rendered source Markdown");
    open_menu_item(&mut app, "id:title-menu-fullscreen");
    app.wait_for("id:reading-exit").expect("the reading chrome");
    app.wait_for("id:bilingual-left-scroll")
        .expect("rendered source in full-screen reading");
    assert!(
        app.screen()
            .matches("id:bilingual-right-scroll")
            .expect("translated pane"),
        "full-screen reading dropped the translated pane"
    );
    app.press("id:reading-exit")
        .expect("exit full-screen reading");
    app.wait_for_gone("id:reading-exit", Duration::from_secs(2))
        .expect("reading exited");
    to_view(&mut app, "View: Edit");
    app.wait_for_gone("id:bilingual-left-scroll", Duration::from_secs(2))
        .expect("the rendered left pane left Edit");
    assert!(app.screen().matches("id:source-editor").expect("editor"));
    assert_eq!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("source"),
        Some(SOURCE),
        "the mounted editor lost its text across the view modes"
    );
}

#[test]
fn block_anchor_scroll_sync_moves_the_other_pane_once() {
    let _guard = lock();
    let mut app = start_long_preview(false);
    let before = right_block_y(&app);
    app.scroll("id:bilingual-left-scroll", nsh_core::Points(240.0))
        .expect("scroll the source pane");
    app.wait_until(
        "the translated pane to follow",
        Duration::from_secs(2),
        |screen| {
            screen
                .layout("id:bilingual-right-block-2")
                .ok()
                .flatten()
                .is_some_and(|layout| layout.bounds.origin.y.0 < before - 20.0)
        },
    )
    .expect("the right pane did not follow the left");
    let settled = right_block_y(&app);
    settle(&mut app, 6);
    let again = right_block_y(&app);
    assert!(
        (again - settled).abs() < 1.0,
        "the panes oscillated: {settled} then {again}"
    );
}

#[test]
fn split_scroll_aligns_the_mounted_editor_with_the_translated_pane() {
    let _guard = lock();
    fresh_cache();
    set_scenario(Scenario {
        source: long_source(),
        cache: true,
        translate: true,
        fail_read: true,
        ..Scenario::default()
    });
    let mut app = start();
    app.wait_for("id:bilingual-right-block-2 >> text:/缓存块/")
        .expect("the cache-hit pane");
    app.press_key("mod+e").expect("split");
    app.wait_for("id:bilingual-right-scroll")
        .expect("the translated pane in Split");
    assert!(
        app.screen().matches("id:source-editor").expect("editor"),
        "Split lost the mounted editor"
    );

    let before = right_block_y(&app);
    app.scroll("id:source-editor", px(600.0))
        .expect("scroll the editor");
    app.wait_until(
        "the translated pane to follow the editor",
        Duration::from_secs(2),
        |screen| {
            screen
                .layout("id:bilingual-right-block-2")
                .ok()
                .flatten()
                .is_some_and(|layout| layout.bounds.origin.y.0 < before - 20.0)
        },
    )
    .expect("the right pane did not follow the Split editor");
    let settled = right_block_y(&app);
    settle(&mut app, 6);
    let again = right_block_y(&app);
    assert!(
        (again - settled).abs() < 1.0,
        "the Split panes oscillated: {settled} then {again}"
    );

    app.scroll("id:bilingual-right-scroll", px(-2000.0))
        .expect("scroll the translated pane back");
    app.wait_for("id:bilingual-editor-line-probe >> text:editor-line: 0")
        .expect("the translated pane did not drive the editor");
}

#[test]
fn reduced_motion_snaps_the_follower() {
    let _guard = lock();
    let mut app = start_long_preview(true);
    let before = right_block_y(&app);
    app.scroll("id:bilingual-left-scroll", nsh_core::Points(240.0))
        .expect("scroll");
    app.next_frame(Duration::from_millis(16)).expect("a frame");
    let after = right_block_y(&app);
    assert!(
        after < before - 20.0,
        "reduced motion did not snap: {after}"
    );
}

#[test]
fn escape_cancels_a_cancelled_translation_and_keeps_the_source() {
    let _guard = lock();
    let (mut app, release) = start_gated();
    app.press_key("escape").expect("cancel");
    app.wait_for("text:Cancelled — nothing will be applied.")
        .expect("the cancellation notice");
    release.send(()).expect("release the answer");
    settle(&mut app, 8);
    assert!(
        !app.screen()
            .matches("id:bilingual-surface")
            .expect("surface"),
        "a cancelled answer opened the bilingual view"
    );
    assert!(!app.shows("译"), "a cancelled answer was applied");
    assert_eq!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("source"),
        Some(SOURCE)
    );
}

#[test]
fn a_tab_switch_discards_the_superseded_answer() {
    let _guard = lock();
    let (mut app, release) = start_gated();
    open_menu_item(&mut app, "id:title-menu-new-file");
    app.wait_for("text:Untitled 2").expect("the second tab");
    release.send(()).expect("release the answer");
    settle(&mut app, 8);
    assert!(
        !app.screen()
            .matches("id:bilingual-surface")
            .expect("surface"),
        "another tab inherited the answer"
    );
    assert!(!app.shows("译"), "the other tab showed the translation");
}

#[test]
fn settings_cache_controls_clear_and_disable() {
    let _guard = lock();
    fresh_cache();
    set_scenario(Scenario {
        cache: true,
        translate: true,
        fail_read: true,
        ..Scenario::default()
    });
    let mut app = start();
    app.wait_for("id:bilingual-surface")
        .expect("the cache-hit view");
    assert!(cache_file().is_file(), "the cache did not open");
    open_settings(&mut app);
    app.press("id:settings-translation-cache-clear")
        .expect("clear the cache");
    app.wait_for("text:Translation cache cleared.")
        .expect("the clear notice");
    assert!(!cache_file().exists(), "Clear left the database in place");

    app.press("id:settings-translation-cache-off")
        .expect("disable the cache");
    let state = app
        .screen()
        .accessibility_state("id:settings-translation-cache-off")
        .expect("the off choice");
    assert!(state.selected, "the off choice was not selected");
    app.press("id:settings-translation-cache-on")
        .expect("enable the cache");
    let state = app
        .screen()
        .accessibility_state("id:settings-translation-cache-on")
        .expect("the on choice");
    assert!(state.selected);
}

#[test]
fn clearing_during_a_backfill_blocks_the_write() {
    let _guard = lock();
    let (mut app, release) = start_gated();
    open_settings(&mut app);
    app.press("id:settings-translation-cache-clear")
        .expect("clear during the request");
    app.wait_for("text:Translation cache cleared.")
        .expect("the clear notice");
    close_settings(&mut app);
    release.send(()).expect("release the answer");
    app.wait_for("id:bilingual-right-block-2 >> text:/译/")
        .expect("the answer still populates the in-memory pane");
    settle(&mut app, 4);
    assert!(
        !cache_file().exists(),
        "a post-Clear backfill recreated the database"
    );
}

#[test]
fn a_modified_document_discards_the_late_answer() {
    let _guard = lock();
    let (mut app, release) = start_gated();
    app.type_text("label:Markdown source", " Edited.")
        .expect("edit while the request is out");
    app.wait_for("id:title-dirty").expect("the edit is dirty");
    release.send(()).expect("release the answer");
    app.wait_for(
        "text:The document changed while approval was pending. Review the updated scope and try again.",
    )
    .expect("the stale answer is refused");
    settle(&mut app, 4);
    assert!(
        !app.screen()
            .matches("id:bilingual-surface")
            .expect("surface"),
        "a stale answer opened the bilingual view"
    );
    assert!(!app.shows("译"), "a stale answer was applied");
    assert!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("source")
            .is_some_and(|text| text.contains("Edited."))
    );
}
