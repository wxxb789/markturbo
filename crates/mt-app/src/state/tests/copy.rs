use super::*;

/// The Save As guard's Chinese copy embeds the app's own refusal reason in
/// Chinese; only an OS I/O error keeps the OS's wording (contract
/// amendment 10).
#[test]
fn a_chinese_save_as_refusal_does_not_show_the_apps_english_reason() {
    let refusal = crate::state::copy::save_as_write_failed(Language::Chinese, &SaveError::Conflict);
    assert!(
        !refusal.contains("the file changed on disk"),
        "the app's English reason leaks into the Chinese guard: {refusal}"
    );
    assert!(
        refusal.contains("磁盘"),
        "the Chinese guard does not name the conflict in Chinese: {refusal}"
    );

    let os = SaveError::Io(std::io::Error::from_raw_os_error(5));
    let refusal = crate::state::copy::save_as_write_failed(Language::Chinese, &os);
    assert!(
        refusal.contains("os error 5"),
        "the OS's own error text must be kept: {refusal}"
    );

    let custom = SaveError::Io(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "Access is denied. (os error 5)",
    ));
    let refusal = crate::state::copy::save_as_write_failed(Language::Chinese, &custom);
    assert!(
        !refusal.contains("Access is denied"),
        "a library message wrapped in an io::Error leaks: {refusal}"
    );
    assert!(
        refusal.contains("写入失败"),
        "a wrapped error falls back to the localized reason: {refusal}"
    );

    let missing = tempfile::tempdir()
        .expect("temp dir")
        .path()
        .join("missing");
    let staged = tempfile::Builder::new()
        .prefix(".markturbo-")
        .tempfile_in(&missing)
        .expect_err("staging into a missing directory fails");
    let refusal =
        crate::state::copy::save_as_write_failed(Language::Chinese, &SaveError::Io(staged));
    assert!(
        refusal.contains("写入失败"),
        "the staged write falls back to the localized reason: {refusal}"
    );
    assert!(
        !refusal.contains("at path") && !refusal.contains(&missing.display().to_string()),
        "the staged write leaks the library's path wording: {refusal}"
    );
}
