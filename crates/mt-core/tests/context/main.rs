//! Deterministic offline Codex discovery against the frozen evidence snapshot.
//! Windows directory aliases use junctions, which require no symlink privilege.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;

use mt_core::agent_artifacts::context::{
    CODEX_PROFILE_ID, CODEX_SOURCE_REVISION, ContextInput, ContextProfile, InclusionRule,
    ProjectTrust, ResolutionStatus, ResolvedContext, resolve,
};
use mt_core::agent_artifacts::skill::{Origin, Skill, SkillMeta};
use mt_core::diagnostic::Severity;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

#[derive(Deserialize)]
struct FixtureSpec {
    cwd: String,
    target: String,
    #[serde(default)]
    fallbacks: Vec<String>,
    files: BTreeMap<String, String>,
}

struct Fixture {
    temp: tempfile::TempDir,
    input: ContextInput,
}

impl Fixture {
    fn load(name: &str) -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/effective-context")
            .join(format!("{name}.json"));
        let spec: FixtureSpec = serde_json::from_slice(&fs::read(path).expect("fixture bytes"))
            .expect("machine-readable fixture");
        let temp = tempfile::tempdir().expect("isolated filesystem fixture");
        let workspace = temp.path().join("workspace");
        let home = temp.path().join("home");
        fs::create_dir_all(&workspace).expect("workspace");
        fs::create_dir_all(&home).expect("Codex home");
        for (path, text) in spec.files {
            write(&temp.path().join(path), text);
        }
        let cwd = if spec.cwd == "." {
            workspace.clone()
        } else {
            workspace.join(spec.cwd)
        };
        fs::create_dir_all(&cwd).expect("execution cwd");
        let input = ContextInput {
            target: workspace.join(spec.target),
            cwd,
            workspace,
            profile_id: CODEX_PROFILE_ID.to_string(),
            codex_home: home,
            codex_home_override: true,
            fallback_filenames: spec.fallbacks,
            project_doc_max_bytes: 32_768,
            project_root_markers: vec![".git".to_string()],
            project_trust: ProjectTrust::Trusted,
        };
        Self { temp, input }
    }

    fn resolve(&self) -> ResolvedContext {
        resolve(&self.input, &[])
    }
}

fn write(path: &Path, text: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().expect("fixture parent")).expect("fixture directories");
    fs::write(path, text).expect("fixture file");
}

fn has_diagnostic(context: &ResolvedContext, source: &str) -> bool {
    context
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.source == source)
}

fn directory_alias(target: &Path, link: &Path) {
    #[cfg(windows)]
    {
        // CMD's mklink parser needs native separators even though Windows
        // filesystem APIs accept the mixed spelling used by JSON fixtures.
        let target: PathBuf = target.components().collect();
        let link: PathBuf = link.components().collect();
        let output = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .output()
            .expect("Windows junction command");
        assert!(
            output.status.success(),
            "junction creation failed: {:?}",
            output.status
        );
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("directory symlink");
}

fn remove_directory_alias(link: &Path) {
    #[cfg(windows)]
    fs::remove_dir(link).expect("remove junction without its target");
    #[cfg(unix)]
    fs::remove_file(link).expect("remove symlink without its target");
}

mod discovery;
mod links;
