//! Built-in diagram renderers (Mermaid, D2) and external PlantUML subprocess
//! adapter.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};

use crate::Diagnostic;

use super::{Availability, BlockRenderer, RenderOutcome, diagnose};

/// Mermaid, rendered by a pure-Rust implementation.
pub(super) struct MermaidRenderer;

impl BlockRenderer for MermaidRenderer {
    fn id(&self) -> &'static str {
        "mermaid"
    }
    fn display_name(&self) -> &'static str {
        "Mermaid"
    }
    fn availability(&self) -> Availability {
        Availability::Builtin
    }
    fn render(&self, source: &str) -> RenderOutcome {
        match mermaid_svg::render(source) {
            Ok(svg) => RenderOutcome::Svg(svg),
            Err(err) => RenderOutcome::Failed(diagnose("mermaid", "Mermaid", &err.to_string())),
        }
    }
}

/// D2, rendered by a pure-Rust port including its own layout engine.
pub(super) struct D2Renderer;

impl BlockRenderer for D2Renderer {
    fn id(&self) -> &'static str {
        "d2"
    }
    fn display_name(&self) -> &'static str {
        "D2"
    }
    fn availability(&self) -> Availability {
        Availability::Builtin
    }
    fn render(&self, source: &str) -> RenderOutcome {
        match d2_little::d2_to_svg(source) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(svg) => RenderOutcome::Svg(svg),
                Err(err) => RenderOutcome::Failed(Diagnostic::error("d2", err.to_string())),
            },
            Err(err) => RenderOutcome::Failed(diagnose("d2", "D2", &err)),
        }
    }
}

/// PlantUML, via a locally installed CLI.
///
/// The one technology here with no usable pure-Rust implementation: the
/// available crate needs a native Graphviz library and fails at build time.
/// Isolating that behind this renderer is exactly the point — the document
/// architecture is unaffected, and an absent binary produces an install hint.
pub(super) struct PlantUmlRenderer;

const PLANTUML_HINT: &str =
    "install PlantUML (requires Java) from https://plantuml.com, or put `plantuml` on PATH";

impl PlantUmlRenderer {
    fn resolve(&self) -> Option<PathBuf> {
        which("plantuml")
    }
}

pub(super) fn plantuml_command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .args(["-tsvg", "-pipe"])
        .env("PLANTUML_SECURITY_PROFILE", "SANDBOX");
    command
}

impl BlockRenderer for PlantUmlRenderer {
    fn id(&self) -> &'static str {
        "plantuml"
    }
    fn display_name(&self) -> &'static str {
        "PlantUML"
    }

    fn availability(&self) -> Availability {
        match self.resolve() {
            Some(path) => Availability::External(path),
            None => Availability::Missing(PLANTUML_HINT.to_string()),
        }
    }

    fn render(&self, source: &str) -> RenderOutcome {
        let Some(program) = self.resolve() else {
            return RenderOutcome::Failed(Diagnostic::warning(
                "plantuml",
                format!("PlantUML not found: {PLANTUML_HINT}"),
            ));
        };

        match run_piped(&mut plantuml_command(&program), &wrap_plantuml(source)) {
            Ok(svg) => interpret_plantuml(&svg),
            Err(err) => RenderOutcome::Failed(diagnose("plantuml", "PlantUML", &err)),
        }
    }
}

/// Wrap a fence body in `@startuml`/`@enduml` when it lacks them.
///
/// A fence usually omits them, and PlantUML then renders nothing useful. Adding
/// them makes the common case work without the user thinking about it.
pub(super) fn wrap_plantuml(source: &str) -> String {
    if source.contains("@start") {
        source.to_string()
    } else {
        format!("@startuml\n{}\n@enduml\n", source.trim())
    }
}

/// Decide what PlantUML's output means.
///
/// Separated from the subprocess call so it is testable on a machine without
/// Java — which is most CI machines, and this one.
pub(super) fn interpret_plantuml(svg: &str) -> RenderOutcome {
    if !svg.contains("<svg") {
        return RenderOutcome::Failed(Diagnostic::error(
            "plantuml",
            "PlantUML produced no SVG output",
        ));
    }
    // PlantUML exits 0 on syntax errors and draws the message into the image.
    // Surface it as a diagnostic rather than showing a picture of an error.
    match plantuml_error(svg) {
        Some(message) => RenderOutcome::Failed(diagnose("plantuml", "PlantUML", &message)),
        None => RenderOutcome::Svg(svg.to_string()),
    }
}

/// Detect PlantUML's in-image error report and extract its text.
pub(super) fn plantuml_error(svg: &str) -> Option<String> {
    if !svg.contains("Syntax Error") {
        return None;
    }
    let mut parts = Vec::new();
    let mut rest = svg;
    while let Some(start) = rest.find("<text") {
        let after = &rest[start..];
        let Some(open) = after.find('>') else { break };
        let Some(close) = after.find("</text>") else {
            break;
        };
        if close > open {
            let text = after[open + 1..close].trim();
            if !text.is_empty() {
                parts.push(text);
            }
        }
        rest = &after[close + 7..];
    }
    let joined = parts.join(" ");
    Some(if joined.is_empty() {
        "Syntax Error".to_string()
    } else {
        joined
    })
}

fn run_piped(command: &mut Command, source: &str) -> Result<String, String> {
    use std::io::Write;

    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;

    child
        .stdin
        .as_mut()
        .ok_or("cannot write to renderer stdin")?
        .write_all(source.as_bytes())
        .map_err(|e| e.to_string())?;
    // Close stdin so the tool knows input ended; otherwise `-pipe` hangs.
    drop(child.stdin.take());

    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() || stdout.trim().is_empty() {
        return Err(format!(
            "{}{stdout}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(stdout)
}

/// Locate `program` on PATH.
///
/// Cached: `availability()` runs on every render pass, and probing the
/// filesystem per frame is the kind of cost that erases the native performance
/// advantage.
pub(super) fn which(program: &str) -> Option<PathBuf> {
    static CACHE: LazyLock<Mutex<HashMap<String, Option<PathBuf>>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    if let Ok(cache) = CACHE.lock()
        && let Some(hit) = cache.get(program)
    {
        return hit.clone();
    }

    let found = search_path(program);
    if let Ok(mut cache) = CACHE.lock() {
        cache.insert(program.to_string(), found.clone());
    }
    found
}

fn search_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    // On Windows a CLI is usually a `.cmd`/`.exe` shim, so an extensionless
    // probe finds nothing even when the tool is installed.
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into())
            .split(';')
            .map(|e| e.to_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };

    for dir in std::env::split_paths(&path) {
        for ext in &extensions {
            let candidate = dir.join(format!("{program}{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
