use super::*;

#[test]
fn round_trips_lf_files_byte_identically() {
    let dir = tempfile::tempdir().unwrap();
    let original = "# Title\n\nBody with trailing spaces  \n\n\n";
    let path = write_file(dir.path(), "a.md", original.as_bytes());

    let file = load(&path).unwrap();
    assert_eq!(file.text, original);
    assert_eq!(file.newline, Newline::Lf);

    save(&file, &file.text, false).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original.as_bytes());
}

#[cfg(unix)]
#[test]
fn a_document_save_does_not_widen_the_group_read_access() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "plan.md", b"old\n");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    let owner = std::fs::metadata(&path).unwrap().uid();
    let named_user = if owner == 65534 { 65533 } else { 65534 };
    // With POSIX ACLs the group read bit is the ACL mask; a named user
    // can be readable while the owning group itself is denied.
    let acl = format!("u:{named_user}:r");
    let _ = std::process::Command::new("setfacl")
        .args(["-m", acl.as_str()])
        .arg(&path)
        .status();

    let file = load(&path).unwrap();
    save(&file, "new\n", false).unwrap();

    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600,
        "the saved document must not become group-readable"
    );
}

#[test]
fn round_trips_crlf_files_byte_identically() {
    let dir = tempfile::tempdir().unwrap();
    let original = b"# Title\r\n\r\nBody\r\n";
    let path = write_file(dir.path(), "a.md", original);

    let file = load(&path).unwrap();
    assert_eq!(file.newline, Newline::Crlf);
    assert_eq!(file.text, "# Title\n\nBody\n", "normalized in memory");

    save(&file, &file.text, false).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original, "CRLF restored");
}

#[test]
fn preserves_a_bom() {
    let dir = tempfile::tempdir().unwrap();
    let original = b"\xEF\xBB\xBF# Title\n";
    let path = write_file(dir.path(), "a.md", original);

    let file = load(&path).unwrap();
    assert!(file.had_bom);
    assert_eq!(file.text, "# Title\n", "BOM stripped in memory");

    save(&file, &file.text, false).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[test]
fn detects_the_majority_newline_in_mixed_files() {
    assert_eq!(Newline::detect("a\r\nb\r\nc\n"), Newline::Crlf);
    assert_eq!(Newline::detect("a\nb\nc\r\n"), Newline::Lf);
    assert_eq!(Newline::detect("no newlines"), Newline::Lf);
    // An exact tie has no majority; the convention stays LF.
    assert_eq!(Newline::detect("a\r\nb\n"), Newline::Lf);
    assert_eq!(Newline::detect("a\nb\r\n"), Newline::Lf);
    assert_eq!(Newline::detect("\r\nonly"), Newline::Crlf);
}

#[test]
fn invalid_utf8_still_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", b"valid \xFF\xFE invalid\n");
    let file = load(&path).unwrap();
    assert!(file.text.contains("valid"), "must not fail to open");
}

#[test]
fn bom_declared_invalid_utf8_cannot_be_saved_lossily() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "invalid.md", b"\xEF\xBB\xBFvalid \xFF byte\n");
    let file = load(&path).unwrap();

    assert!(
        file.text.contains('\u{FFFD}'),
        "the editor exposes the decode problem"
    );
    assert!(
        save(&file, &file.text, false).is_err(),
        "saving must require an explicit conversion decision"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"\xEF\xBB\xBFvalid \xFF byte\n",
        "the original bytes must remain untouched"
    );
}

#[test]
fn explicit_utf8_conversion_preserves_the_exact_editor_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "invalid.md", b"\xEF\xBB\xBFvalid \xFF byte\n");
    let file = load(&path).unwrap();
    let editor_text = file.text.clone();

    let saved = save_with(
        &file,
        &editor_text,
        &SaveAuthorization::normal().enable_utf8_conversion(),
    )
    .unwrap();

    assert_eq!(saved.encoding, UTF_8);
    assert!(!saved.had_bom);
    assert_eq!(std::fs::read_to_string(path).unwrap(), editor_text);
}

#[test]
fn overwrite_then_utf8_conversion_preserves_the_exact_editor_text_after_a_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "invalid.md", b"\xEF\xBB\xBFvalid \xFF byte\n");
    let file = load(&path).unwrap();
    let editor_text = "exact editor text \u{4e2d}\u{6587} \u{1f680}\n";
    std::fs::write(&path, b"external version\n").unwrap();

    assert!(matches!(
        save(&file, editor_text, false),
        Err(SaveError::Conflict)
    ));
    let overwrite = SaveAuthorization::normal()
        .authorize_current_overwrite(&file)
        .unwrap();
    assert!(matches!(
        save_with(&file, editor_text, &overwrite),
        Err(SaveError::DecodeLoss)
    ));

    save_with(&file, editor_text, &overwrite.enable_utf8_conversion()).unwrap();

    assert_eq!(std::fs::read_to_string(path).unwrap(), editor_text);
}

#[test]
fn recreate_then_utf8_conversion_preserves_the_exact_editor_text_after_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "invalid.md", b"\xEF\xBB\xBFvalid \xFF byte\n");
    let file = load(&path).unwrap();
    let editor_text = "exact recreated text \u{4e2d}\u{6587} \u{1f680}\n";
    std::fs::remove_file(&path).unwrap();

    assert!(matches!(
        save(&file, editor_text, false),
        Err(SaveError::Missing)
    ));
    let recreate = SaveAuthorization::normal()
        .authorize_missing_recreation(&file)
        .unwrap();
    assert!(matches!(
        save_with(&file, editor_text, &recreate),
        Err(SaveError::DecodeLoss)
    ));

    save_with(&file, editor_text, &recreate.enable_utf8_conversion()).unwrap();

    assert_eq!(std::fs::read_to_string(path).unwrap(), editor_text);
}

#[test]
fn overwrite_then_utf8_conversion_preserves_unrepresentable_gbk_text_after_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "legacy.txt", b"\xD6\xD0\xCE\xC4\r\n");
    let file = load(&path).unwrap();
    let editor_text = "\u{4e2d}\u{6587} with emoji \u{1f680}\n";
    std::fs::write(&path, b"external legacy version\r\n").unwrap();

    assert!(matches!(
        save(&file, editor_text, false),
        Err(SaveError::Conflict)
    ));
    let overwrite = SaveAuthorization::normal()
        .authorize_current_overwrite(&file)
        .unwrap();
    assert!(matches!(
        save_with(&file, editor_text, &overwrite),
        Err(SaveError::Unrepresentable { encoding: "GBK" })
    ));

    save_with(&file, editor_text, &overwrite.enable_utf8_conversion()).unwrap();

    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        "\u{4e2d}\u{6587} with emoji \u{1f680}\r\n"
    );
}

#[test]
fn conversion_cannot_reuse_an_overwrite_authorization_after_another_external_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "invalid.md", b"\xEF\xBB\xBFvalid \xFF byte\n");
    let file = load(&path).unwrap();
    let editor_text = "editor text \u{4e2d}\u{6587} \u{1f680}\n";
    std::fs::write(&path, b"first external version\n").unwrap();
    let overwrite = SaveAuthorization::normal()
        .authorize_current_overwrite(&file)
        .unwrap();
    assert!(matches!(
        save_with(&file, editor_text, &overwrite),
        Err(SaveError::DecodeLoss)
    ));

    let external = b"newer external version\n";
    std::fs::write(&path, external).unwrap();
    assert!(matches!(
        save_with(&file, editor_text, &overwrite.enable_utf8_conversion()),
        Err(SaveError::Conflict)
    ));
    assert_eq!(std::fs::read(&path).unwrap(), external);
}

#[test]
fn conversion_cannot_recreate_a_path_that_reappeared_after_recreate_authorization() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "invalid.md", b"\xEF\xBB\xBFvalid \xFF byte\n");
    let file = load(&path).unwrap();
    let editor_text = "editor text \u{4e2d}\u{6587} \u{1f680}\n";
    std::fs::remove_file(&path).unwrap();
    let recreate = SaveAuthorization::normal()
        .authorize_missing_recreation(&file)
        .unwrap();
    assert!(matches!(
        save_with(&file, editor_text, &recreate),
        Err(SaveError::DecodeLoss)
    ));

    let external = b"reappeared external version\n";
    std::fs::write(&path, external).unwrap();
    assert!(matches!(
        save_with(&file, editor_text, &recreate.enable_utf8_conversion()),
        Err(SaveError::Conflict)
    ));
    assert_eq!(std::fs::read(&path).unwrap(), external);
}

#[test]
fn a_gbk_document_survives_an_open_and_save() {
    // The data-loss path this closes: decoding through `from_utf8_lossy`
    // turned every GBK byte into U+FFFD, and `save` wrote that back — so
    // opening a legacy Chinese document and pressing Ctrl+S destroyed it.
    let dir = tempfile::tempdir().unwrap();
    // "中文" in GBK. Not valid UTF-8, which is what routes it to the detector.
    let original = b"\xD6\xD0\xCE\xC4\r\n";
    let path = write_file(dir.path(), "legacy.txt", original);

    let file = load(&path).unwrap();
    assert_eq!(file.encoding.name(), "GBK", "detected as GBK, not UTF-8");
    assert_eq!(file.text, "中文\n", "decoded, not replaced");
    assert!(
        !file.text.contains('\u{FFFD}'),
        "no replacement characters: {:?}",
        file.text
    );

    save(&file, &file.text, false).unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        original,
        "an untouched save is byte-identical, still GBK"
    );
}

#[test]
fn unrepresentable_text_cannot_be_rewritten_as_character_references() {
    let dir = tempfile::tempdir().unwrap();
    let original = b"\xD6\xD0\xCE\xC4\r\n";
    let path = write_file(dir.path(), "legacy.txt", original);
    let file = load(&path).unwrap();

    assert!(
        save(&file, "\u{4e2d}\u{6587} \u{1f680}\n", false).is_err(),
        "the user must choose conversion or Save As"
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[test]
fn explicit_conversion_of_legacy_text_writes_exact_utf8() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "legacy.txt", b"\xD6\xD0\xCE\xC4\r\n");
    let file = load(&path).unwrap();
    let editor_text = "\u{4e2d}\u{6587} \u{1f680}\n";

    save_with(
        &file,
        editor_text,
        &SaveAuthorization::normal().enable_utf8_conversion(),
    )
    .unwrap();

    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        "\u{4e2d}\u{6587} \u{1f680}\r\n"
    );
}

#[test]
fn a_utf16_document_keeps_its_encoding_and_its_bom() {
    // `encoding_rs` has no UTF-16 encoder — `Encoding::encode` silently
    // emits UTF-8 for it. Writing a UTF-8 body under a UTF-16 BOM produces
    // a file nothing can read, so `write` encodes the code units itself.
    let dir = tempfile::tempdir().unwrap();
    let original = b"\xFF\xFEh\x00i\x00\n\x00";
    let path = write_file(dir.path(), "a.txt", original);

    let file = load(&path).unwrap();
    assert_eq!(file.encoding.name(), "UTF-16LE");
    assert!(file.had_bom);
    assert_eq!(file.text, "hi\n");

    save(&file, &file.text, false).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[test]
fn a_utf8_file_is_never_handed_to_the_detector() {
    // Valid UTF-8 is taken at face value. A detector run over it can only
    // introduce error, and on a developer's machine nearly every file is
    // UTF-8 — including ones whose bytes a detector would happily read as
    // some legacy single-byte encoding.
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.md", "café ünicode ①②③\n".as_bytes());
    let file = load(&path).unwrap();
    assert_eq!(file.encoding.name(), "UTF-8");
    assert_eq!(file.text, "café ünicode ①②③\n");
}

#[test]
fn save_without_extension_preserves_document() {
    let dir = tempfile::tempdir().unwrap();
    let plain = write_file(dir.path(), "README", b"x\n");
    let plain_file = load(&plain).unwrap();
    save(&plain_file, "y\n", false).unwrap();
    assert_eq!(std::fs::read_to_string(&plain).unwrap(), "y\n");
}

#[test]
fn cjk_content_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let original = "# 中文标题\n\n段落 🎉\n";
    let path = write_file(dir.path(), "a.md", original.as_bytes());
    let file = load(&path).unwrap();
    save(&file, &file.text, false).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}
