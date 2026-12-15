//! The instruction and skill files the app edits: every safe-save rule holds
//! for each of them, not only for a plain `plan.md`.

use super::*;

/// The artifact spellings Goal 27 covers, including a file under a skill's
/// `references/` directory.
const ARTIFACTS: &[&str] = &[
    ".cursorrules",
    "AGENTS.md",
    "CLAUDE.md",
    "SKILL.md",
    "references/notes.md",
];

fn artifact_path(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&path, b"placeholder\n").unwrap();
    path
}

/// Whether the platform allowed this test's file symlink to be created. On
/// Windows a non-elevated account may not be allowed to make one.
fn file_symlink(original: &Path, link: &Path) -> bool {
    #[cfg(windows)]
    {
        match std::os::windows::fs::symlink_file(original, link) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("skipping file-symlink test: {error}");
                false
            }
        }
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(original, link).unwrap();
        true
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (original, link);
        false
    }
}

#[test]
fn artifact_names_round_trip_uniform_line_endings() {
    for name in ARTIFACTS {
        let dir = tempfile::tempdir().unwrap();
        let path = artifact_path(dir.path(), name);

        let lf = b"# Rule\n\nKeep one line.\n";
        std::fs::write(&path, lf).unwrap();
        let file = load(&path).unwrap();
        assert_eq!(file.newline, Newline::Lf, "{name}: LF detected");
        save(&file, &file.text, false).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), lf, "{name}: LF exact");

        let crlf = b"# Rule\r\n\r\nKeep one line.\r\n";
        std::fs::write(&path, crlf).unwrap();
        let file = load(&path).unwrap();
        assert_eq!(file.newline, Newline::Crlf, "{name}: CRLF detected");
        assert_eq!(
            file.text, "# Rule\n\nKeep one line.\n",
            "{name}: normalized"
        );
        save(&file, &file.text, false).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), crlf, "{name}: CRLF exact");
    }
}

#[test]
fn artifact_names_keep_a_bom_and_a_legacy_encoding() {
    for name in ARTIFACTS {
        let dir = tempfile::tempdir().unwrap();
        let path = artifact_path(dir.path(), name);

        let bom = b"\xEF\xBB\xBF# Rule\n";
        std::fs::write(&path, bom).unwrap();
        let file = load(&path).unwrap();
        assert!(file.had_bom, "{name}: the BOM is seen");
        save(&file, &file.text, false).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bom, "{name}: BOM kept");

        // "中文" in GBK is not valid UTF-8, so the detector reads it.
        let legacy = b"\xD6\xD0\xCE\xC4\r\n";
        std::fs::write(&path, legacy).unwrap();
        let file = load(&path).unwrap();
        assert_eq!(file.encoding.name(), "GBK", "{name}: legacy encoding");
        assert_eq!(file.text, "中文\n");
        save(&file, &file.text, false).unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            legacy,
            "{name}: an untouched save stays byte-identical"
        );
    }
}

#[test]
fn artifact_names_refuse_an_external_change() {
    for name in ARTIFACTS {
        let dir = tempfile::tempdir().unwrap();
        let path = artifact_path(dir.path(), name);
        std::fs::write(&path, b"original\n").unwrap();
        let file = load(&path).unwrap();
        std::fs::write(&path, b"an outside agent rewrote this file\n").unwrap();

        assert!(
            matches!(save(&file, "my edit\n", false), Err(SaveError::Conflict)),
            "{name}: the outside edit is a conflict"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"an outside agent rewrote this file\n",
            "{name}: the outside bytes survive"
        );
    }
}

#[test]
fn artifact_names_refuse_a_rename_over_baseline_change() {
    for name in ARTIFACTS {
        let dir = tempfile::tempdir().unwrap();
        let path = artifact_path(dir.path(), name);
        std::fs::write(&path, b"original\n").unwrap();
        let file = load(&path).unwrap();
        // A same-length replacement keeps a stamp's size check quiet; the
        // identity/digest check must still refuse it on every platform.
        let aside = dir.path().join("original-aside");
        std::fs::rename(&path, &aside).unwrap();
        std::fs::write(&path, b"changed!\n").unwrap();

        let outcome = save(&file, "my edit\n", false);
        if file.skill_origin().is_some() {
            // A bound skill entrypoint refuses the replacement by identity
            // before it reaches the destination stamp.
            assert!(
                matches!(outcome, Err(SaveError::SourceIdentityChanged)),
                "{name}: a replaced skill entrypoint is refused: {outcome:?}"
            );
        } else {
            assert!(
                matches!(outcome, Err(SaveError::Conflict)),
                "{name}: a path replacement is a conflict: {outcome:?}"
            );
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"changed!\n");
        assert_eq!(std::fs::read(&aside).unwrap(), b"original\n");
    }
}

#[test]
fn artifact_names_preserve_the_symlink_and_write_its_target() {
    for name in ARTIFACTS {
        let dir = tempfile::tempdir().unwrap();
        let target = artifact_path(dir.path(), name);
        std::fs::write(&target, b"original\n").unwrap();
        let link = dir.path().join("link");
        if !file_symlink(&target, &link) {
            continue;
        }

        let file = load(&link).unwrap();
        assert_eq!(
            file.resolved_target(),
            Some(std::fs::canonicalize(&target).unwrap().as_path()),
            "{name}: the link resolves its target"
        );
        save(&file, "edited\n", false).unwrap();

        assert_eq!(
            std::fs::read(&link).unwrap(),
            b"edited\n",
            "{name}: the link reads the edited bytes"
        );
        assert_eq!(
            std::fs::read(&target).unwrap(),
            b"edited\n",
            "{name}: the save wrote the target, not over the link"
        );
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "{name}: the entry is still a symbolic link"
        );
    }
}

#[test]
fn save_as_writes_each_artifact_name_atomically() {
    for name in ARTIFACTS {
        let dir = tempfile::tempdir().unwrap();
        let source = artifact_path(dir.path(), "plan.md");
        std::fs::write(&source, b"# Plan\n").unwrap();
        let file = load(&source).unwrap();
        let destination = dir.path().join("saved").join(name);
        std::fs::create_dir_all(destination.parent().unwrap()).unwrap();

        let saved = save_as(&destination, &file.text, Newline::Crlf, true).unwrap();
        assert_eq!(saved.text, "# Plan\n", "{name}: the buffer is kept");
        assert_eq!(
            std::fs::read(&destination).unwrap(),
            b"\xEF\xBB\xBF# Plan\r\n",
            "{name}: the newline and BOM choices are written"
        );
        assert_eq!(
            std::fs::read(&source).unwrap(),
            b"# Plan\n",
            "{name}: the source is untouched"
        );
    }
}
