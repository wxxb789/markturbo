use std::{
    env, fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

const REBUILD: &str = "run `uv run --locked --project .harness .harness/mt.py ui-bundle` first";

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if env::var_os("CARGO_FEATURE_EMBEDDED_UI").is_none() {
        return;
    }
    let app = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let bundle = app.join(".nsh/out/bundle.nshc");
    println!("cargo::rerun-if-changed={}", bundle.display());
    let built = modified(&bundle)
        .unwrap_or_else(|| panic!("missing UI bundle {}: {REBUILD}", bundle.display()));
    let mut sources = vec![
        app.join("App.tsx"),
        app.join("nsh.json"),
        app.join("theme.json"),
    ];
    typescript_sources(&app.join("app"), &mut sources);
    for source in sources {
        println!("cargo::rerun-if-changed={}", source.display());
        if modified(&source).is_some_and(|changed| changed > built) {
            panic!("stale UI bundle: {} is newer; {REBUILD}", source.display());
        }
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets it"));
    fs::copy(&bundle, out.join("bundle.nshc")).expect("copy the UI bundle");
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

fn typescript_sources(dir: &Path, into: &mut Vec<PathBuf>) {
    if !dir.is_dir() {
        return;
    }
    println!("cargo::rerun-if-changed={}", dir.display());
    for entry in fs::read_dir(dir).expect("read the UI sources").flatten() {
        let path = entry.path();
        if path.is_dir() {
            typescript_sources(&path, into);
        } else if path.extension().is_some_and(|e| e == "ts" || e == "tsx") {
            into.push(path);
        }
    }
}
