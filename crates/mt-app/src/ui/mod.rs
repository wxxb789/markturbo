//! The Afterglow UI.
//!
//! Owner lane: `foundation` owns this tree, [`shell`], [`tokens`], [`fonts`],
//! [`prims`] and [`motion`]. Every other file names its owner lane in its own
//! header and only that lane edits it.
//!
//! One window, one room. The shell composes the title row, the Shoji sidebar,
//! and the two-screen stage, plus the overlay layer for consent and notices.
//! The source editor stays mounted on one screen; the other holds one docked
//! surface at a time:
//!
//! ```text
//! agent edit  >  revision  >  review  >  context  >  preview  >  nothing
//! ```
//!
//! State chooses which surface is on screen (`AppState::surface`) and each
//! surface draws itself with `field(state, language)`; [`settings`] replaces
//! the whole room with its page; [`notices`] contributes banners to the
//! column, the bottom status line and the overlay's guard. The room's own
//! shortcuts are one table behind one consent gate (`room`); its Escape
//! layers are one top-first stack (`AppState::escape_top_layer`).
//!
//! Only model output and outbound data emit light (see [`motion::Heat`] and
//! the emitters in [`prims`]); everything else is ambient ink. Local actions
//! never glow.

pub mod agent_edit;
pub mod artifacts;
pub mod bilingual;
pub mod cjk_optics;
pub mod consent;
pub mod context;
pub mod document;
pub mod drop_screen;
pub mod fonts;
pub mod glow;
pub mod motion;
pub mod notices;
pub mod preview;
pub mod prims;
pub mod rail;
pub mod reading;
pub mod review;
pub mod revision;
mod room;
pub mod settings;
pub mod shell;
pub mod titlebar;
pub mod tokens;
pub mod welcome;

pub use shell::shell;
