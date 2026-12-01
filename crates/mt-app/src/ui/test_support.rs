//! The inline UI tests' shared probes: the press that does not settle, and the
//! fixture files the probes open.
//!
//! `Headless::press` settles (it runs frames until the app is idle). A test
//! that owns the manual clock dispatches one raw `Press` on a control's press
//! target and flushes the engine instead, so it chooses exactly when the next
//! frame runs. The helpers live here so every UI module presses the same way.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{LazyLock, Mutex, mpsc},
    time::Duration,
};

use nsh_core::{EventKind, EventPayload};
use nsh_testing::Headless;

/// One `Press` on the control `selector` names, flushed to the engine but not
/// settled: no frame runs. The event goes to the view a press reaches (its
/// press target, not merely the matched view), as `Headless::press` picks it.
pub(crate) fn press_without_settling(app: &Headless, selector: &str) {
    let target = app
        .screen()
        .press_target(selector)
        .unwrap_or_else(|why| panic!("press `{selector}`: {why}"))
        .unwrap_or_else(|| panic!("`{selector}` is not a control a press reaches"));
    let engine = app.engine().control();
    engine.dispatch_event(
        target,
        EventKind::Press,
        EventPayload::Press(Default::default()),
    );
    let (sent, received) = mpsc::channel();
    engine.flush(move |_| {
        let _ = sent.send(());
    });
    received
        .recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|why| panic!("the press on `{selector}` did not flush: {why}"));
}

/// [`press_without_settling`], then the batches that arrived: the screen shows
/// what the press did, without a frame running. A test whose next assertion
/// reads the layout the press produced uses this one.
pub(crate) fn press_and_catch_up(app: &mut Headless, selector: &str) {
    press_without_settling(app, selector);
    app.catch_up();
}

/// The fixture file `file` holds `text`, once per process: it outlives every
/// app that opens it, and its directory with it.
///
/// `key` identifies the fixture (two fixtures must not share one); `file` is
/// the name the app shows in its title and its notices.
pub(crate) fn probe_file(
    key: &'static str,
    file: &'static str,
    text: impl FnOnce() -> String,
) -> PathBuf {
    static FILES: LazyLock<Mutex<HashMap<&'static str, (tempfile::TempDir, PathBuf)>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    // One fixture's failed setup must not take the others down with it, so a
    // poisoned map is taken back rather than panicked on.
    let mut files = FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    files
        .entry(key)
        .or_insert_with(|| {
            let dir = tempfile::tempdir().expect("temp dir");
            let path = dir.path().join(file);
            std::fs::write(&path, text()).expect("write the fixture");
            (dir, path)
        })
        .1
        .clone()
}

/// A `ui` source file's production lines: the parser locates the inline test
/// items, so a comment or a string that reads like one cannot decide the
/// count.
fn production_lines(source: &str) -> usize {
    use syn::spanned::Spanned;

    fn tested(meta: &syn::Meta) -> bool {
        match meta {
            syn::Meta::Path(path) => path.is_ident("test"),
            syn::Meta::List(list) => {
                let Ok(nested) = list.parse_args_with(
                    syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
                ) else {
                    return false;
                };
                if list.path.is_ident("all") {
                    nested.iter().any(tested)
                } else if list.path.is_ident("any") {
                    !nested.is_empty() && nested.iter().all(tested)
                } else {
                    false
                }
            }
            syn::Meta::NameValue(_) => false,
        }
    }

    fn gated_by_test(attrs: &[syn::Attribute]) -> bool {
        attrs.iter().any(|attr| {
            attr.path().is_ident("cfg")
                && attr
                    .parse_args::<syn::Meta>()
                    .is_ok_and(|meta| tested(&meta))
        })
    }

    fn attrs(item: &syn::Item) -> &[syn::Attribute] {
        match item {
            syn::Item::Const(item) => &item.attrs,
            syn::Item::Enum(item) => &item.attrs,
            syn::Item::ExternCrate(item) => &item.attrs,
            syn::Item::Fn(item) => &item.attrs,
            syn::Item::ForeignMod(item) => &item.attrs,
            syn::Item::Impl(item) => &item.attrs,
            syn::Item::Macro(item) => &item.attrs,
            syn::Item::Mod(item) => &item.attrs,
            syn::Item::Static(item) => &item.attrs,
            syn::Item::Struct(item) => &item.attrs,
            syn::Item::Trait(item) => &item.attrs,
            syn::Item::TraitAlias(item) => &item.attrs,
            syn::Item::Type(item) => &item.attrs,
            syn::Item::Union(item) => &item.attrs,
            syn::Item::Use(item) => &item.attrs,
            _ => &[],
        }
    }

    let file = syn::parse_file(source).expect("a ui source file parses");
    let tests: usize = file
        .items
        .iter()
        .filter(|item| gated_by_test(attrs(item)))
        .map(|item| {
            let span = item.span();
            span.end().line + 1 - span.start().line
        })
        .sum();
    source.lines().count() - tests
}

/// No `ui` source file carries more than 1500 production lines. A file past the
/// ceiling is a slice to split; the table below is the measurement.
#[test]
fn ui_files_stay_within_the_production_line_limit() {
    fn walk(dir: &std::path::Path, rows: &mut Vec<(usize, String)>) {
        for entry in std::fs::read_dir(dir).expect("a ui directory lists") {
            let path = entry.expect("a ui directory entry").path();
            if path.is_dir() {
                walk(&path, rows);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let source = std::fs::read_to_string(&path).expect("a ui source file reads");
                rows.push((production_lines(&source), path.display().to_string()));
            }
        }
    }

    let mut rows = Vec::new();
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui"),
        &mut rows,
    );
    rows.sort_by(|one, other| other.0.cmp(&one.0).then_with(|| one.1.cmp(&other.1)));
    for (lines, path) in &rows {
        println!("{lines:>5}  {path}");
    }
    let over: Vec<&(usize, String)> = rows.iter().filter(|(lines, _)| *lines > 1500).collect();
    assert!(over.is_empty(), "split these ui files: {over:#?}");
}

#[test]
fn only_an_item_a_test_build_can_build_alone_is_test_code() {
    let item = "fn probe() {}\n";
    for gate in [
        "any(test, windows)",
        "any(test, feature = \"probe\")",
        "not(test)",
        "any(test, not(test))",
        "all(not(test), unix)",
    ] {
        let source = format!("#[cfg({gate})]\n{item}");
        assert_eq!(
            production_lines(&source),
            source.lines().count(),
            "#[cfg({gate})] compiles without test"
        );
    }
    for gate in [
        "test",
        "any(test)",
        "all(test, windows)",
        "any(all(test, unix), test)",
    ] {
        let source = format!("#[cfg({gate})]\n{item}");
        assert!(
            production_lines(&source) < 2,
            "#[cfg({gate})] is built under test only"
        );
    }
}
