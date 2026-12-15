//! Agent Skills, harness conventions, and instruction-file discovery.

use std::path::PathBuf;

pub mod context;
pub mod harness;
pub mod instruction;
pub mod inventory;
pub mod package;
pub mod skill;

/// One injected discovery root: where to search, which harness owns it, and
/// the path prefix its labels carry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RootSpec {
    pub path: PathBuf,
    pub harness: String,
    pub harness_dir: String,
}
