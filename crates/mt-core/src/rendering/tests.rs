use std::sync::Arc;

use super::*;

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
