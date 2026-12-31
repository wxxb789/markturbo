//! markturbo: a native workspace for Markdown as the interface between humans
//! and AI agents.
//!
//! The desktop depends on `mt-core`; headless workflows never depend on the
//! presentation layer.
//!
//! ```text
//! mt-core    document, workspace, Agent Skills, Review/Translation,
//!            file safety, recovery, settings, credentials, rendering
//!     ↑
//! mt-app     nsh application: shell, document, review, recovery, settings,
//!            web presentation, i18n, embedded UI/sample assets
//! ```

pub mod app;
pub mod app_paths;
pub mod assets;
mod bridge;
pub mod companion;
mod frame_probe;
pub mod host;
pub mod i18n;
pub(crate) mod keys;
pub mod launch;
mod links;
pub mod logging;
#[cfg(not(any(test, feature = "test-vault")))]
mod memory_vault;
pub mod state;
#[cfg(test)]
mod test_env;
#[cfg(any(test, feature = "test-vault"))]
mod test_vault;
pub mod ui;
pub mod web;

pub use app::App;

/// The crate's UI set: what a TSX entry imports from `app/native`.
#[nsh_core::prelude::native_module("app/native")]
fn native(registry: &mut nsh_core::prelude::Registry) {
    // A bundle root carries no fonts: registering them as the engine takes
    // the set has the first frame measured with them.
    registry.setup(|| {
        for face in ui::fonts::faces() {
            drop(nsh_core::element::register_font(face));
        }
    });
    host::register(registry);
    bridge::register(registry);
}
