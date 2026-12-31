use std::sync::OnceLock;

/// Points the app's config and data directories at this process's own
/// temporary directory, once.
pub(crate) fn hermetic() {
    static ROOT: OnceLock<tempfile::TempDir> = OnceLock::new();
    ROOT.get_or_init(|| {
        let root = tempfile::tempdir().expect("the test binary's config dir");
        // SAFETY: set once under the `OnceLock`, before any state reads the
        // variables; on Windows `set_var` is thread-safe.
        unsafe {
            std::env::set_var("MARKTURBO_CONFIG_DIR", root.path());
            std::env::set_var("MARKTURBO_DATA_DIR", root.path().join("data"));
            std::env::set_var(
                "MARKTURBO_TEST_LOCK_NAMESPACE",
                std::process::id().to_string(),
            );
        }
        root
    });
}
