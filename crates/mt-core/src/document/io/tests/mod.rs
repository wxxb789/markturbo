use std::path::{Path, PathBuf};

use super::*;

fn write_file(dir: &Path, name: &str, content: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    path
}

mod artifacts;
mod encoding;
mod save_as;
mod save_races;
mod skill_origin;
mod snapshot;
