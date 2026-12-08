//! Block renderer registry.
//!
//! Diagram and math blocks are rendered out-of-band into SVG, which any
//! presentation layer can display. A renderer is looked up by the block's
//! `renderer_id()`, so adding one is a registration — the Markdown parser does
//! not change.
//!
//! Mermaid and D2 render in pure Rust with no external dependency, so they are
//! always available. Math renders in pure Rust too, with its KaTeX glyph faces
//! embedded in the executable. PlantUML has no usable pure-Rust implementation
//! and falls back to a locally installed binary. When either dependency is
//! absent the block gets an install hint, never a crash.
//!
//! Every renderer is fallible by design. A missing tool or a syntax error
//! produces a [`RenderOutcome::Failed`] carrying a diagnostic; nothing panics,
//! and the original source is always preserved for display.

mod diagrams;
mod math;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};

use crate::Diagnostic;

use self::diagrams::{D2Renderer, MermaidRenderer, PlantUmlRenderer};
use self::math::MathRenderer;

/// What a renderer produced.
#[derive(Debug, Clone)]
pub enum RenderOutcome {
    /// SVG markup, displayable by both the native and WebView paths.
    Svg(String),
    /// The renderer could not run or the source was invalid. The block falls
    /// back to showing its source with this diagnostic attached.
    Failed(Diagnostic),
}

impl RenderOutcome {
    pub fn svg(&self) -> Option<&str> {
        match self {
            RenderOutcome::Svg(s) => Some(s),
            RenderOutcome::Failed(_) => None,
        }
    }

    pub fn diagnostic(&self) -> Option<&Diagnostic> {
        match self {
            RenderOutcome::Failed(d) => Some(d),
            RenderOutcome::Svg(_) => None,
        }
    }
}

/// Renders one kind of fenced block to SVG.
///
/// Implementations run on a background task — they must not touch the UI.
pub trait BlockRenderer: Send + Sync {
    /// Registry key; matches [`crate::Block::renderer_id`].
    fn id(&self) -> &'static str;

    /// Human-facing name, used in diagnostics.
    fn display_name(&self) -> &'static str;

    /// Whether this renderer can run right now. A renderer backed by an
    /// external binary reports the absence, which becomes an actionable
    /// diagnostic instead of a confusing failure.
    fn availability(&self) -> Availability;

    /// Render `source` to SVG. Must never panic: invalid input becomes
    /// [`RenderOutcome::Failed`].
    fn render(&self, source: &str) -> RenderOutcome;
}

/// Whether a renderer's dependencies are satisfied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    /// Pure Rust, no external dependency: always works.
    Builtin,
    /// An external tool was found at this path.
    External(PathBuf),
    /// Not usable; the string explains what to install.
    Missing(String),
}

impl Availability {
    pub fn is_available(&self) -> bool {
        !matches!(self, Availability::Missing(_))
    }

    pub fn summary(&self) -> String {
        match self {
            Availability::Builtin => "built in".to_string(),
            Availability::External(p) => format!("using {}", p.display()),
            Availability::Missing(hint) => format!("unavailable — {hint}"),
        }
    }
}

/// Registry of block renderers, keyed by `renderer_id`.
#[derive(Default)]
pub struct RendererRegistry {
    renderers: HashMap<&'static str, Arc<dyn BlockRenderer>>,
}

impl RendererRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// The registry with every renderer this build ships.
    pub fn with_defaults() -> Self {
        let mut registry = Self::new();
        registry.register(Arc::new(MathRenderer));
        registry.register(Arc::new(MermaidRenderer));
        registry.register(Arc::new(D2Renderer));
        registry.register(Arc::new(PlantUmlRenderer));
        registry
    }

    pub fn register(&mut self, renderer: Arc<dyn BlockRenderer>) {
        self.renderers.insert(renderer.id(), renderer);
    }

    pub fn get(&self, id: &str) -> Option<&Arc<dyn BlockRenderer>> {
        self.renderers.get(id)
    }

    /// Render a block, or produce a diagnostic explaining why not.
    ///
    /// Results are cached by `(id, source)`. Scrolling a document must not
    /// re-render every frame, and a large document may hold many repeated
    /// diagrams. D2 costs ~7ms a diagram, so this cache is load-bearing rather
    /// than an optimization.
    pub fn render(&self, id: &str, source: &str) -> RenderOutcome {
        let Some(renderer) = self.get(id) else {
            return RenderOutcome::Failed(Diagnostic::warning(
                id.to_string(),
                format!("no renderer registered for `{id}`"),
            ));
        };

        let key = format!("{id}\0{source}");
        if let Some(hit) = CACHE.lock().ok().and_then(|c| c.get(&key).cloned()) {
            return hit;
        }

        let outcome = match renderer.availability() {
            Availability::Missing(hint) => RenderOutcome::Failed(Diagnostic::warning(
                renderer.id().to_string(),
                format!("{} renderer unavailable: {hint}", renderer.display_name()),
            )),
            // A third-party renderer that panics must degrade to a diagnostic,
            // not take the application down with it.
            _ => match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                renderer.render(source)
            })) {
                Ok(outcome) => outcome,
                Err(_) => RenderOutcome::Failed(Diagnostic::error(
                    renderer.id().to_string(),
                    format!(
                        "{} renderer panicked on this input",
                        renderer.display_name()
                    ),
                )),
            },
        };

        if let Ok(mut cache) = CACHE.lock() {
            // Bound the cache: a long editing session on a diagram-heavy file
            // would otherwise grow it without limit.
            // ponytail: clear-on-full instead of LRU; revisit if diagram-heavy
            // editing shows repeated re-renders.
            if cache.len() >= CACHE_CAPACITY {
                cache.clear();
            }
            cache.insert(key, outcome.clone());
        }
        outcome
    }

    /// Availability of every registered renderer, for a diagnostics view.
    pub fn availability_report(&self) -> Vec<(&'static str, Availability)> {
        let mut report: Vec<_> = self
            .renderers
            .values()
            .map(|r| (r.display_name(), r.availability()))
            .collect();
        report.sort_by_key(|(name, _)| *name);
        report
    }
}

const CACHE_CAPACITY: usize = 512;

static CACHE: LazyLock<Mutex<HashMap<String, RenderOutcome>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Turn a renderer's error text into a diagnostic, anchored to a line when one
/// is reported.
pub(super) fn diagnose(id: &str, display_name: &str, error: &str) -> Diagnostic {
    let message = error
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("rendering failed")
        .trim();
    let diag = Diagnostic::error(
        id.to_string(),
        format!("{display_name} rendering failed\n\n{message}"),
    );
    match extract_line(error) {
        Some(line) => diag.at_line(line),
        None => diag,
    }
}

/// Find a `line N` or `N:M:` style line number in renderer output.
pub(super) fn extract_line(text: &str) -> Option<usize> {
    // `12:3: message` — the shape d2-little uses.
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some((head, _)) = trimmed.split_once(':')
            && let Ok(n) = head.trim().parse::<usize>()
            && n > 0
        {
            return Some(n);
        }
    }
    // `line 7` / `line: 7`
    let lower = text.to_ascii_lowercase();
    let idx = lower.find("line")?;
    lower[idx + 4..]
        .trim_start_matches([' ', ':', '#'])
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
        .filter(|&n: &usize| n > 0)
}
