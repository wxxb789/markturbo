//! Instruction and skill artifact surfaces: the sidebar section and the
//! command palette's quick switcher rows.

mod copy;
mod sidebar;
#[cfg(test)]
mod tests;

pub(crate) use copy::origin_label;
pub(crate) use sidebar::{artifact_caption, sidebar_section};
