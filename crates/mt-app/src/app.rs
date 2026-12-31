//! The Rust composition of the root: what a TSX root does with
//! [`crate::host`]'s components, for builds without a UI bundle and for the
//! headless tests.
//!
//! Components run once; every changing value is a signal. The shell mounts
//! once: its copy-bearing regions follow the language, and crossing 1040 or
//! 1280 points re-lays the room out, both without replacing the mounted
//! editor (Goal 21's owner decisions, 2026-11-24 and 2026-12-08).

use nsh_core::{element::desktop::window, prelude::*};

use crate::host;

/// The application's root component.
#[component]
pub fn App() -> impl IntoElement {
    host::state();
    window()
        .id("main")
        .title("MarkTurbo")
        .default_size(size(px(1280.0), px(800.0)))
        .attributes(host::main_window_attributes())
        .content(|| vec![host::host().into_element(), host::shell().into_element()])
}
