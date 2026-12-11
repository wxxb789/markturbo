//! Every integration test in this directory, linked into one binary for the
//! app suites: the per-pull-request `ci` runs and the nightly release-profile
//! run.
//!
//! Each test binary links the whole app, so one binary per
//! file dominated the suite's build time. This target compiles the same files
//! as modules and links once: `autotests = false` in `Cargo.toml` keeps Cargo
//! from building each file as its own target, so this is the one integration
//! target. The workflows select it with `--test suite` under `cargo nextest`,
//! which runs each test in its own process. Most of these tests read the process
//! environment when their app starts, so every test that owns that environment
//! holds the one process-wide lock (`mt_app::test_env::lock`, taken by
//! `support::AppFixture`): a threaded run of this binary serializes them
//! instead of interleaving their environments.
//!
//! Keep the list in step with the directory; `.harness/tests/test_checks.py`
//! fails when a test file is missing here.

// Each file declares its own `mod support;`, resolving to this directory's
// `support/` through the `#[path]` anchors.
#![allow(clippy::duplicate_mod)]

#[path = "cjk_font_download.rs"]
mod cjk_font_download;
#[path = "close_guards.rs"]
mod close_guards;
#[path = "conflict.rs"]
mod conflict;
#[path = "context_escape.rs"]
mod context_escape;
#[path = "context_new_root.rs"]
mod context_new_root;
#[path = "ctrl_enter_editor.rs"]
mod ctrl_enter_editor;
#[path = "focus_after_close.rs"]
mod focus_after_close;
#[path = "folder_open_token.rs"]
mod folder_open_token;
#[path = "goal22_drop.rs"]
mod goal22_drop;
#[path = "goal22_live_disk.rs"]
mod goal22_live_disk;
#[path = "layouts.rs"]
mod layouts;
#[path = "palette.rs"]
mod palette;
#[path = "paste_document.rs"]
mod paste_document;
#[path = "recovery_restore.rs"]
mod recovery_restore;
#[path = "recovery_undo.rs"]
mod recovery_undo;
#[path = "reload_edit_race.rs"]
mod reload_edit_race;
#[path = "review.rs"]
mod review;
#[path = "revision_flow.rs"]
mod revision_flow;
#[path = "save_as_boundary.rs"]
mod save_as_boundary;
#[path = "save_as_overwrite.rs"]
mod save_as_overwrite;
#[path = "save_twice.rs"]
mod save_twice;
#[path = "second_instance.rs"]
mod second_instance;
#[path = "settings.rs"]
mod settings;
#[path = "shell.rs"]
mod shell;
#[path = "shortcuts.rs"]
mod shortcuts;
#[path = "sidebar_view.rs"]
mod sidebar_view;
#[path = "tab_close.rs"]
mod tab_close;
#[path = "tab_switch.rs"]
mod tab_switch;
#[path = "title_menu.rs"]
mod title_menu;
#[path = "title_row.rs"]
mod title_row;
#[path = "translation_cancel.rs"]
mod translation_cancel;
#[path = "translation_flow.rs"]
mod translation_flow;
#[path = "untitled_numbers.rs"]
mod untitled_numbers;
#[path = "untitled_recovery.rs"]
mod untitled_recovery;
#[path = "view_pane.rs"]
mod view_pane;
#[path = "virtual_lists.rs"]
mod virtual_lists;
#[path = "welcome.rs"]
mod welcome;
#[path = "window_minimum.rs"]
mod window_minimum;
