use std::path::PathBuf;
use std::sync::Arc;

use super::diagrams::{interpret_plantuml, plantuml_command, plantuml_error, which, wrap_plantuml};
use super::math::{
    MATH_FONT_FILES, MAX_MATH_BYTES, MathFonts, embedded_math_font, load_math_font_override,
    load_math_fonts_from,
};
use super::*;

fn registry() -> RendererRegistry {
    RendererRegistry::with_defaults()
}

// --- Availability -----------------------------------------------------

#[test]
fn every_required_renderer_is_registered() {
    // The goal requires Mermaid, D2, PlantUML and LaTeX. All four must be
    // registered so a block gets a real diagnostic rather than "unknown
    // renderer", even where the dependency is absent.
    let registry = registry();
    for id in ["mermaid", "d2", "plantuml", "math"] {
        assert!(registry.get(id).is_some(), "{id} must be registered");
    }
}

/// Native diagram and math rendering must not depend on companion files.
#[test]
fn the_diagram_backends_need_nothing_installed() {
    let report = registry().availability_report();
    for name in ["Mermaid", "D2", "LaTeX"] {
        let entry = report.iter().find(|(n, _)| *n == name).unwrap();
        assert_eq!(
            entry.1,
            Availability::Builtin,
            "{name} must need no external dependency"
        );
    }
}

#[test]
fn embeds_every_katex_face_used_by_the_renderer() {
    let embedded: Vec<_> = MathFonts::iter()
        .filter(|path| path.ends_with(".ttf"))
        .collect();
    assert_eq!(embedded.len(), MATH_FONT_FILES.len());
    for (_, path) in MATH_FONT_FILES {
        let data = embedded_math_font(path).unwrap_or_else(|| panic!("{path} is missing"));
        assert!(data.len() > 7_000, "{path} looks truncated");
        assert_eq!(&data[..4], &[0x00, 0x01, 0x00, 0x00], "{path} is not a TTF");
    }
}

#[test]
fn a_complete_math_font_override_is_preserved() {
    let directory = tempfile::tempdir().unwrap();
    for (_, name) in MATH_FONT_FILES {
        let bytes = embedded_math_font(name).expect("font must be embedded");
        std::fs::write(directory.path().join(name), bytes).unwrap();
    }
    let fonts = load_math_font_override(directory.path()).expect("complete override");
    assert_eq!(fonts.faces.len(), MATH_FONT_FILES.len());
}

#[test]
fn an_incomplete_or_corrupt_math_font_override_uses_the_embedded_set() {
    let directory = tempfile::tempdir().unwrap();
    assert!(load_math_font_override(directory.path()).is_none());
    assert!(load_math_fonts_from(Some(directory.path())).is_some());

    for (_, name) in MATH_FONT_FILES {
        let bytes = embedded_math_font(name).expect("font must be embedded");
        std::fs::write(directory.path().join(name), bytes).unwrap();
    }
    let corrupt = directory.path().join("KaTeX_Main-Regular.ttf");
    std::fs::write(&corrupt, b"corrupt").unwrap();
    assert!(load_math_font_override(directory.path()).is_none());
    assert!(load_math_fonts_from(Some(directory.path())).is_some());

    let regular = embedded_math_font("KaTeX_Main-Regular.ttf").expect("font must be embedded");
    std::fs::write(&corrupt, regular).unwrap();
    std::fs::remove_file(&corrupt).unwrap();
    std::fs::create_dir(&corrupt).unwrap();
    assert!(load_math_font_override(directory.path()).is_none());
    assert!(load_math_fonts_from(Some(directory.path())).is_some());
}

// --- Valid input ------------------------------------------------------

#[test]
fn mermaid_renders_a_valid_diagram() {
    let out = registry().render("mermaid", "pie\n\"A\" : 1\n\"B\" : 2\n");
    let svg = out
        .svg()
        .unwrap_or_else(|| panic!("expected SVG, got {:?}", out.diagnostic()));
    assert!(svg.contains("<svg"), "got {}", &svg[..svg.len().min(120)]);
}

#[test]
fn mermaid_renders_a_flowchart() {
    let out = registry().render("mermaid", "graph TD;\nA[Start]-->B[End];\n");
    assert!(out.svg().is_some(), "got {:?}", out.diagnostic());
}

#[test]
fn d2_renders_a_valid_diagram() {
    let out = registry().render("d2", "a -> b\n");
    let svg = out
        .svg()
        .unwrap_or_else(|| panic!("expected SVG, got {:?}", out.diagnostic()));
    assert!(svg.contains("<svg"));
}

#[test]
fn math_renders_a_valid_formula() {
    let out = registry().render("math", r"\frac{a}{b}");
    let svg = out
        .svg()
        .unwrap_or_else(|| panic!("expected SVG, got {:?}", out.diagnostic()));
    assert!(svg.contains("<svg"));
    // Glyph outlines, not <text>: this is what makes it render under resvg
    // without system fonts.
    assert!(
        svg.contains("<path") || svg.contains("<use"),
        "expected glyph outlines"
    );
}

// --- Invalid input: must diagnose, never crash ------------------------

#[test]
fn invalid_mermaid_produces_a_diagnostic() {
    let out = registry().render("mermaid", "!!! definitely not a diagram !!!");
    let diag = out.diagnostic().expect("expected a diagnostic");
    assert_eq!(diag.source, "mermaid");
    assert!(diag.message.contains("Mermaid rendering failed"));
}

#[test]
fn invalid_d2_produces_a_diagnostic() {
    let out = registry().render("d2", "a ->");
    let diag = out.diagnostic().expect("expected a diagnostic");
    assert_eq!(diag.source, "d2");
}

#[test]
fn invalid_math_produces_a_diagnostic() {
    let out = registry().render("math", r"\frac{");
    let diag = out.diagnostic().expect("expected a diagnostic");
    assert_eq!(diag.source, "math");
}

#[test]
fn invalid_plantuml_never_crashes() {
    // PlantUML may or may not be installed; either way this must return.
    let out = registry().render("plantuml", "!!! not plantuml !!!");
    assert!(
        out.svg().is_some() || out.diagnostic().is_some(),
        "must always produce something"
    );
}

#[test]
fn pathological_input_does_not_hang_or_panic() {
    let registry = registry();
    let long = "x".repeat(10_000);
    for id in ["mermaid", "d2", "math"] {
        for source in ["", "\0\0\0", long.as_str(), "中文 🎉 \\("] {
            let out = registry.render(id, source);
            assert!(
                out.svg().is_some() || out.diagnostic().is_some(),
                "{id} produced nothing for {:?}",
                &source[..source.len().min(20)]
            );
        }
    }
}

// --- Registry behavior ------------------------------------------------

#[test]
fn unknown_renderer_id_is_a_diagnostic() {
    let out = registry().render("nonexistent", "x");
    assert!(out.diagnostic().unwrap().message.contains("no renderer"));
}

#[test]
fn missing_external_tool_yields_an_actionable_diagnostic() {
    struct AlwaysMissing;
    impl BlockRenderer for AlwaysMissing {
        fn id(&self) -> &'static str {
            "fake"
        }
        fn display_name(&self) -> &'static str {
            "Fake"
        }
        fn availability(&self) -> Availability {
            Availability::Missing("install fake-tool".into())
        }
        fn render(&self, _: &str) -> RenderOutcome {
            panic!("must not be called when unavailable");
        }
    }
    let mut registry = RendererRegistry::new();
    registry.register(Arc::new(AlwaysMissing));
    let diag = registry.render("fake", "x").diagnostic().unwrap().clone();
    assert!(
        diag.message.contains("install fake-tool"),
        "{}",
        diag.message
    );
}

#[test]
fn a_panicking_renderer_becomes_a_diagnostic() {
    struct Exploding;
    impl BlockRenderer for Exploding {
        fn id(&self) -> &'static str {
            "boom"
        }
        fn display_name(&self) -> &'static str {
            "Boom"
        }
        fn availability(&self) -> Availability {
            Availability::Builtin
        }
        fn render(&self, _: &str) -> RenderOutcome {
            panic!("third-party renderer bug");
        }
    }
    let mut registry = RendererRegistry::new();
    registry.register(Arc::new(Exploding));
    // Silence the panic hook's stderr noise for this one call.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let out = registry.render("boom", "unique-panic-input");
    std::panic::set_hook(previous);
    assert!(out.diagnostic().unwrap().message.contains("panicked"));
}

#[test]
fn results_are_cached_per_source() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    struct Counting;
    impl BlockRenderer for Counting {
        fn id(&self) -> &'static str {
            "counting"
        }
        fn display_name(&self) -> &'static str {
            "Counting"
        }
        fn availability(&self) -> Availability {
            Availability::Builtin
        }
        fn render(&self, _: &str) -> RenderOutcome {
            CALLS.fetch_add(1, Ordering::SeqCst);
            RenderOutcome::Svg("<svg/>".into())
        }
    }
    let mut registry = RendererRegistry::new();
    registry.register(Arc::new(Counting));
    registry.render("counting", "unique-source-abc");
    registry.render("counting", "unique-source-abc");
    assert_eq!(
        CALLS.load(Ordering::SeqCst),
        1,
        "second call must hit cache"
    );
    registry.render("counting", "unique-source-xyz");
    assert_eq!(CALLS.load(Ordering::SeqCst), 2, "new source must re-render");
}

#[test]
fn registered_renderer_handles_a_recognized_fence() {
    struct Graphviz;
    impl BlockRenderer for Graphviz {
        fn id(&self) -> &'static str {
            "graphviz"
        }
        fn display_name(&self) -> &'static str {
            "Graphviz"
        }
        fn availability(&self) -> Availability {
            Availability::Builtin
        }
        fn render(&self, _: &str) -> RenderOutcome {
            RenderOutcome::Svg("<svg id=\"gv\"/>".into())
        }
    }
    let mut registry = RendererRegistry::with_defaults();
    registry.register(Arc::new(Graphviz));
    // The document recognizes this fence; dispatch chooses the registered
    // renderer without changing document parsing.
    assert_eq!(
        crate::DiagramKind::from_lang("graphviz").unwrap().id(),
        "graphviz"
    );
    assert_eq!(
        registry.render("graphviz", "digraph{}").svg(),
        Some("<svg id=\"gv\"/>")
    );
}

// --- Helpers ----------------------------------------------------------

#[test]
fn line_numbers_are_extracted_from_renderer_output() {
    assert_eq!(extract_line("Parse error on line 7:"), Some(7));
    assert_eq!(
        extract_line("12:3: connection missing destination"),
        Some(12)
    );
    assert_eq!(extract_line("no numbers here"), None);
    assert_eq!(extract_line("line 0"), None, "0 is not a valid line");
}

#[test]
fn diagnose_keeps_the_first_meaningful_error_line() {
    let d = diagnose(
        "mermaid",
        "Mermaid",
        "\n\nUnexpected token at line 7\ntrace…\n",
    );
    assert!(d.message.contains("Unexpected token at line 7"));
    assert_eq!(d.line, Some(7));
}

#[test]
fn plantuml_error_is_detected_in_the_svg() {
    let svg = "<svg><text>Syntax Error?</text><text>at line 3</text></svg>";
    assert_eq!(
        plantuml_error(svg).as_deref(),
        Some("Syntax Error? at line 3")
    );
    assert_eq!(plantuml_error("<svg><rect/></svg>"), None);
}

// PlantUML needs Java, which is not present on every machine (including
// this one). These cover the decisions the renderer makes about its output,
// which is the part that can actually be wrong.

#[test]
fn plantuml_source_is_wrapped_only_when_needed() {
    assert_eq!(
        wrap_plantuml("Alice -> Bob: hi"),
        "@startuml\nAlice -> Bob: hi\n@enduml\n"
    );
    let already = "@startuml\nAlice -> Bob: hi\n@enduml\n";
    assert_eq!(wrap_plantuml(already), already, "must not double-wrap");
    // Other diagram families use their own @start directive.
    let mindmap = "@startmindmap\n* root\n@endmindmap";
    assert_eq!(wrap_plantuml(mindmap), mindmap);
}

#[test]
fn plantuml_command_uses_the_sandbox_security_profile() {
    let command = plantuml_command(&PathBuf::from("plantuml"));
    let profile = command
        .get_envs()
        .find(|(key, _)| *key == std::ffi::OsStr::new("PLANTUML_SECURITY_PROFILE"))
        .map(|(_, value)| value);

    assert_eq!(profile, Some(Some(std::ffi::OsStr::new("SANDBOX"))));
}

#[test]
fn plantuml_output_is_interpreted_correctly() {
    // A real diagram passes through.
    let good = "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect/></svg>";
    assert_eq!(interpret_plantuml(good).svg(), Some(good));

    // A syntax error drawn into the image becomes a diagnostic, so the user
    // does not get a picture of an error message.
    let bad = "<svg><text>Syntax Error?</text><text>at line 2</text></svg>";
    let diag = interpret_plantuml(bad).diagnostic().unwrap().clone();
    assert_eq!(diag.source, "plantuml");
    assert!(diag.message.contains("Syntax Error"));
    assert_eq!(diag.line, Some(2), "the reported line is extracted");

    // Non-SVG output is a failure, not silently accepted.
    assert!(
        interpret_plantuml("Exception in thread \"main\"")
            .diagnostic()
            .is_some()
    );
    assert!(interpret_plantuml("").diagnostic().is_some());
}

#[test]
fn plantuml_reports_its_absence_without_running_anything() {
    // On a machine with PlantUML installed this renders; without it, the
    // diagnostic must name the install step. Either is correct — what must
    // never happen is a panic or an empty result.
    let out = registry().render("plantuml", "Alice -> Bob: hi");
    match (out.svg(), out.diagnostic()) {
        (Some(svg), _) => assert!(svg.contains("<svg")),
        (_, Some(d)) => assert!(
            d.message.contains("plantuml.com") || d.message.contains("PlantUML"),
            "unhelpful diagnostic: {}",
            d.message
        ),
        _ => panic!("produced neither output nor a diagnostic"),
    }
}

#[test]
fn which_finds_a_program_that_certainly_exists() {
    // cargo is running this test, so it is on PATH by definition.
    assert!(which("cargo").is_some());
    assert!(which("definitely-not-a-real-program-xyz").is_none());
}

#[test]
fn availability_summary_is_human_readable() {
    assert_eq!(Availability::Builtin.summary(), "built in");
    assert!(
        Availability::Missing("install x".into())
            .summary()
            .contains("install x")
    );
}

/// Availability checks must stay cheap; parsing embedded faces is deferred
/// until the first math block is rendered.
#[test]
fn constructing_the_registry_does_not_load_a_font() {
    let registry = RendererRegistry::with_defaults();

    assert_eq!(
        registry
            .availability_report()
            .iter()
            .find(|(n, _)| *n == "LaTeX")
            .map(|(_, availability)| availability),
        Some(&Availability::Builtin)
    );

    let start = std::time::Instant::now();
    for _ in 0..1_000 {
        let _ = registry.availability_report();
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed < std::time::Duration::from_millis(200),
        "1000 availability reports took {elapsed:?}; they must not parse fonts"
    );
}

/// The column-count bombs, which abort rather than panic.
///
/// `\begin{alignat}{N}` allocates `N * 2` 64-byte values with no bound, so
/// an unclamped `N` is an allocation failure — and that aborts, which the
/// `catch_unwind` in [`RendererRegistry::render`] cannot contain. The clamp
/// lives in `vendor/ratex-parser`; this is what proves the patch is applied.
///
/// Every shape here defeats a guard written over the source text, which is
/// why the clamp is in the parser instead: it sees the argument after macro
/// expansion.
#[test]
fn column_count_bombs_are_rejected_rather_than_aborting() {
    let bombs = [
        r"\begin{alignat}{1000000000} a &= b \end{alignat}".to_string(),
        format!(
            "{B}begin {{alignat}}{{1000000000}} a &= b {B}end{{alignat}}",
            B = "\\"
        ),
        format!(
            "{B}begin\n{{alignat}}{{1000000000}} a &= b {B}end{{alignat}}",
            B = "\\"
        ),
        r"\begin{alignedat}{ 999999999 } a &= b \end{alignedat}".to_string(),
        r"\def\N{1000000000}\begin{alignat}{\N} a &= b \end{alignat}".to_string(),
        r"\def\EE{alignat}\begin{\EE}{300000000} a &= b \end{\EE}".to_string(),
    ];
    for bomb in &bombs {
        assert!(
            ratex_parser::parse(bomb).is_err(),
            "must be rejected before allocating: {bomb}"
        );
    }
    // Ordinary LaTeX a source-text guard would have false-positived on: the
    // brace after `\begin{cases}` is a cell, not a column count.
    for ok in [
        r"\begin{alignat}{2} a &= b & c &= d \end{alignat}",
        r"\begin{alignat}{256} a &= b \end{alignat}",
        r"\begin{cases}{-1} & x<0 \\ {1} & x\ge 0\end{cases}",
        r"\begin{pmatrix}{1000} & 0 \\ 0 & 1\end{pmatrix}",
    ] {
        assert!(ratex_parser::parse(ok).is_ok(), "must still parse: {ok}");
    }
}

/// An oversized source is capped before the parser sees it.
///
/// A 200,000-cell matrix costs 424ms to parse, 794ms to lay out and yields
/// a ~289MB string. The largest math block in this repository is 171 bytes.
#[test]
fn an_oversized_formula_is_capped() {
    let out = registry().render("math", &"x+".repeat(MAX_MATH_BYTES));
    assert!(
        out.diagnostic().is_some(),
        "an oversized source must diagnose rather than run"
    );
}

/// Math colour must follow the theme, and an explicit colour must survive.
///
/// One rendered SVG serves twelve themes and the OS light/dark switch, so a
/// baked-in black would make every formula invisible on a dark background.
#[test]
fn glyph_colour_defaults_to_currentcolor_and_textcolor_survives() {
    let registry = registry();
    let plain = registry
        .render("math", "x+y")
        .svg()
        .expect("embedded fonts must render math")
        .to_string();
    assert!(
        plain.contains("currentColor"),
        "an uncoloured formula must inherit the theme"
    );
    assert!(!plain.contains("#000"), "no hardcoded black");
    let red = registry
        .render("math", r"\textcolor{red}{x}+y")
        .svg()
        .expect("fonts were present a moment ago")
        .to_string();
    assert!(red.contains("#ff0000"), "an explicit colour must survive");
    assert!(
        red.contains("currentColor"),
        "the uncoloured half must still follow the theme"
    );
}
