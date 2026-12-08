//! Pure-Rust LaTeX math rendering via RaTeX with embedded KaTeX glyph faces.
//!
//! **`ratex-svg` is deliberately not a dependency.** The only way to get
//! `<path>` rather than `<text>` out of it is its `standalone` feature, and
//! `standalone` reaches `ratex-unicode-font` through two independent edges. That
//! crate prints past the `log` crate, hardcodes five distro font paths, and
//! reads a system CJK font it never frees — measured at 4.5MB to 52.0MB
//! resident on the first CJK glyph. Emitting the SVG here costs ~250 lines and
//! removes all three.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::Diagnostic;

use super::{Availability, BlockRenderer, RenderOutcome};

/// KaTeX faces used by the math renderer, embedded from the repository fonts.
///
/// These are loaded only when the first math block is rendered, not registered
/// with or copied into any presentation-layer font database.
#[derive(rust_embed::RustEmbed)]
#[folder = "../../fonts/katex"]
#[include = "KaTeX_*.ttf"]
#[exclude = "KaTeX_Caligraphic-Bold.ttf"]
pub(super) struct MathFonts;

/// KaTeX faces RaTeX's layout can ask for, and the embedded file each uses.
///
/// Mirrors `ratex-font-loader`'s own `FONT_MAP`.
pub(super) const MATH_FONT_FILES: &[(ratex_font::FontId, &str)] = {
    use ratex_font::FontId as F;
    &[
        (F::MainRegular, "KaTeX_Main-Regular.ttf"),
        (F::MainBold, "KaTeX_Main-Bold.ttf"),
        (F::MainItalic, "KaTeX_Main-Italic.ttf"),
        (F::MainBoldItalic, "KaTeX_Main-BoldItalic.ttf"),
        (F::MathItalic, "KaTeX_Math-Italic.ttf"),
        (F::MathBoldItalic, "KaTeX_Math-BoldItalic.ttf"),
        (F::AmsRegular, "KaTeX_AMS-Regular.ttf"),
        (F::CaligraphicRegular, "KaTeX_Caligraphic-Regular.ttf"),
        (F::FrakturRegular, "KaTeX_Fraktur-Regular.ttf"),
        (F::FrakturBold, "KaTeX_Fraktur-Bold.ttf"),
        (F::SansSerifRegular, "KaTeX_SansSerif-Regular.ttf"),
        (F::SansSerifBold, "KaTeX_SansSerif-Bold.ttf"),
        (F::SansSerifItalic, "KaTeX_SansSerif-Italic.ttf"),
        (F::ScriptRegular, "KaTeX_Script-Regular.ttf"),
        (F::TypewriterRegular, "KaTeX_Typewriter-Regular.ttf"),
        (F::Size1Regular, "KaTeX_Size1-Regular.ttf"),
        (F::Size2Regular, "KaTeX_Size2-Regular.ttf"),
        (F::Size3Regular, "KaTeX_Size3-Regular.ttf"),
        (F::Size4Regular, "KaTeX_Size4-Regular.ttf"),
    ]
};

pub(super) fn embedded_math_font(name: &str) -> Option<Cow<'static, [u8]>> {
    MathFonts::get(name).map(|file| file.data)
}

/// The KaTeX faces, read and parsed once.
///
/// Nothing here runs until the first math block is rendered — there is no
/// warm-up and an empty workspace pays nothing. Measured: 4.34MB at startup,
/// 4.55MB after a thousand formulas.
pub(super) struct Fonts {
    pub(super) faces: HashMap<ratex_font::FontId, ab_glyph::FontArc>,
}

fn fonts() -> Option<&'static Fonts> {
    static FONTS: LazyLock<Option<Fonts>> = LazyLock::new(|| {
        let override_dir = std::env::var_os("MT_MATH_FONT_DIR").map(PathBuf::from);
        load_math_fonts_from(override_dir.as_deref())
    });
    FONTS.as_ref()
}

pub(super) fn load_math_fonts_from(override_dir: Option<&Path>) -> Option<Fonts> {
    override_dir
        .and_then(load_math_font_override)
        .or_else(load_embedded_math_fonts)
}

pub(super) fn load_math_font_override(directory: &Path) -> Option<Fonts> {
    load_math_fonts(|name| {
        let bytes = std::fs::read(directory.join(name)).ok()?;
        ab_glyph::FontArc::try_from_vec(bytes).ok()
    })
}

fn load_embedded_math_fonts() -> Option<Fonts> {
    load_math_fonts(|name| {
        let bytes = embedded_math_font(name)?;
        match bytes {
            Cow::Borrowed(bytes) => ab_glyph::FontArc::try_from_slice(bytes).ok(),
            Cow::Owned(bytes) => ab_glyph::FontArc::try_from_vec(bytes).ok(),
        }
    })
}

fn load_math_fonts(mut load: impl FnMut(&str) -> Option<ab_glyph::FontArc>) -> Option<Fonts> {
    let mut faces = HashMap::with_capacity(MATH_FONT_FILES.len());
    for (id, name) in MATH_FONT_FILES {
        faces.insert(*id, load(name)?);
    }
    Some(Fonts { faces })
}

/// The largest math source this will parse.
///
/// Every formula in the 90-case KaTeX corpus is under 1KB, and the largest math
/// block in this repository is 171 bytes. The inputs that make the parser and
/// the emitter do unbounded work — a 200,000-cell matrix is 424ms to parse,
/// 794ms to lay out, and a ~289MB SVG string — start around 300KB. The cap is
/// one comparison and turns "the background parse never returns" into a
/// diagnostic.
pub(super) const MAX_MATH_BYTES: usize = 16 * 1024;

/// Type size for rendered math, and the padding around it.
const FONT_SIZE: f64 = 20.0;
const PADDING: f64 = 2.0;
/// Stroke width for unfilled paths, matching RaTeX's own default.
const STROKE_WIDTH: f64 = 1.5;

/// LaTeX math via RaTeX: parse, lay out, then emit the SVG here.
///
/// A ZST. RaTeX keeps what state it has behind its own `OnceLock`s, so the
/// renderer holds none and needs no initialization — which is why there is no
/// warm-up to spawn.
pub(super) struct MathRenderer;

impl BlockRenderer for MathRenderer {
    fn id(&self) -> &'static str {
        "math"
    }
    fn display_name(&self) -> &'static str {
        "LaTeX"
    }
    fn availability(&self) -> Availability {
        Availability::Builtin
    }
    fn render(&self, source: &str) -> RenderOutcome {
        let source = source.trim();
        if source.len() > MAX_MATH_BYTES {
            return RenderOutcome::Failed(Diagnostic::error(
                "math",
                format!(
                    "LaTeX rendering failed\n\nformula is {} bytes; the limit is \
                     {MAX_MATH_BYTES}",
                    source.len()
                ),
            ));
        }
        let Some(fonts) = fonts() else {
            return RenderOutcome::Failed(Diagnostic::error(
                "math",
                "LaTeX fonts embedded in this build could not be loaded".to_string(),
            ));
        };
        let nodes = match ratex_parser::parse(source) {
            Ok(nodes) => nodes,
            Err(err) => return RenderOutcome::Failed(diagnose_math(source, &err)),
        };
        let list = ratex_layout::to_display_list(&ratex_layout::layout(
            &nodes,
            &ratex_layout::LayoutOptions::default(),
        ));
        RenderOutcome::Svg(emit_svg(&list, fonts, FONT_SIZE, PADDING))
    }
}

/// A RaTeX `ParseError` carries a byte range; turn it into a 1-based line.
///
/// Separate from [`super::diagnose`], which reads a line number out of a
/// renderer's error *text* — RaTeX reports position structurally, so guessing
/// is not needed here.
fn diagnose_math(source: &str, err: &ratex_parser::ParseError) -> Diagnostic {
    let diag = Diagnostic::error("math", format!("LaTeX rendering failed\n\n{}", err.message));
    match &err.loc {
        Some(loc) => diag.at_line(source[..loc.start.min(source.len())].lines().count().max(1)),
        None => diag,
    }
}

/// The paint for one display item.
///
/// Black — RaTeX's default, and the overwhelming majority — becomes
/// `currentColor` so a formula inherits the surrounding text colour. That is
/// what lets one rendered SVG serve twelve themes and follow the OS light/dark
/// switch: the web pane sets `color` on the body and the native path sets it on
/// the root `<svg>`. Anything else came from `\textcolor` or `\color` and is
/// emitted literally.
fn paint(c: &ratex_types::color::Color) -> Cow<'static, str> {
    if *c == ratex_types::color::Color::BLACK {
        Cow::Borrowed("currentColor")
    } else {
        Cow::Owned(c.to_string())
    }
}

/// Display list to SVG.
///
/// `<path>` for every glyph a KaTeX face covers, which is all of maths;
/// `<text>` for the rest — CJK inside `\text`, emoji — which resvg resolves
/// against the host's initialized font database.
fn emit_svg(
    list: &ratex_types::display_item::DisplayList,
    fonts: &Fonts,
    em: f64,
    pad: f64,
) -> String {
    use ratex_types::display_item::DisplayItem;

    let mut body = String::new();
    let tx = |v: f64| num(v * em + pad);

    for item in &list.items {
        let (x, y, scale, font, char_code, color) = match item {
            DisplayItem::GlyphPath {
                x,
                y,
                scale,
                font,
                char_code,
                color,
            } => (x, y, scale, font, char_code, color),
            // Fraction bars, `\overline`, `\hline`. A zero-thickness rect draws
            // nothing at all, so the floor is load-bearing rather than tidy.
            DisplayItem::Line {
                x,
                y,
                width,
                thickness,
                dashed,
                color,
            } => {
                let t = (thickness * em).max(1e-6);
                let _ = if *dashed {
                    write!(
                        body,
                        r#"<line x1="{}" y1="{y1}" x2="{}" y2="{y1}" stroke="{c}" stroke-width="{}" stroke-dasharray="{d} {d}"/>"#,
                        tx(*x),
                        tx(x + width),
                        num(t),
                        c = paint(color),
                        y1 = tx(*y),
                        d = num(t * 3.0)
                    )
                } else {
                    write!(
                        body,
                        r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
                        tx(*x),
                        num(y * em + pad - t / 2.0),
                        num(width * em),
                        num(t),
                        paint(color)
                    )
                };
                continue;
            }
            // `\colorbox` and `\fbox` backgrounds.
            DisplayItem::Rect {
                x,
                y,
                width,
                height,
                color,
            } => {
                let _ = write!(
                    body,
                    r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
                    tx(*x),
                    tx(*y),
                    num(width * em),
                    num(height * em),
                    paint(color)
                );
                continue;
            }
            // Radical signs and large delimiters, which arrive already in path
            // form rather than as glyphs.
            DisplayItem::Path {
                x,
                y,
                commands,
                fill,
                color,
            } => {
                let d = path_d(x * em + pad, y * em + pad, em, commands);
                if !d.is_empty() {
                    let _ = if *fill {
                        write!(
                            body,
                            r#"<path d="{d}" fill="{}" fill-rule="nonzero" stroke="none"/>"#,
                            paint(color)
                        )
                    } else {
                        write!(
                            body,
                            r#"<path d="{d}" fill="none" stroke="{}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"/>"#,
                            paint(color),
                            num(STROKE_WIDTH)
                        )
                    };
                }
                continue;
            }
        };

        let id = ratex_font::FontId::parse(font).unwrap_or(ratex_font::FontId::MainRegular);
        let ch = ratex_font::katex_ttf_glyph_char(id, *char_code);
        let outline = fonts
            .faces
            .get(&id)
            .or_else(|| fonts.faces.get(&ratex_font::FontId::MainRegular))
            .and_then(|f| {
                use ab_glyph::Font as _;
                let g = f.glyph_id(ch);
                // Glyph 0 is `.notdef` — a box, which is worse than falling
                // through to the SVG renderer's own font stack.
                (g.0 != 0).then(|| {
                    outline_d(
                        (*x * em + pad) as f32,
                        (*y * em + pad) as f32,
                        (*scale * em) as f32,
                        f,
                        g,
                    )
                })?
            });

        let _ = match outline {
            Some(d) => write!(
                body,
                r#"<path d="{d}" fill="{}" stroke="none"/>"#,
                paint(color)
            ),
            None => write!(
                body,
                r#"<text x="{}" y="{}" font-family="sans-serif" font-size="{}" fill="{}">{}</text>"#,
                tx(*x),
                tx(*y),
                num(*scale * em),
                paint(color),
                escape_xml(ch)
            ),
        };
    }

    let w = list.width * em + 2.0 * pad;
    let h = (list.height + list.depth) * em + 2.0 * pad;
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}pt" height="{h}pt" fill="currentColor">{body}</svg>"#,
        w = num(w),
        h = num(h),
    )
}

/// A `DisplayItem::Path`'s commands as an SVG path `d`.
///
/// Geometry ported from `ratex-svg` 0.1.14 (MIT), which this crate deliberately
/// does not depend on — see [`MathRenderer`].
fn path_d(
    ox: f64,
    oy: f64,
    em: f64,
    commands: &[ratex_types::path_command::PathCommand],
) -> String {
    use ratex_types::path_command::PathCommand as P;

    let mut d = String::new();
    for cmd in commands {
        let _ = match cmd {
            P::MoveTo { x, y } => write!(d, "M{} {} ", num(ox + x * em), num(oy + y * em)),
            P::LineTo { x, y } => write!(d, "L{} {} ", num(ox + x * em), num(oy + y * em)),
            P::QuadTo { x1, y1, x, y } => write!(
                d,
                "Q{} {} {} {} ",
                num(ox + x1 * em),
                num(oy + y1 * em),
                num(ox + x * em),
                num(oy + y * em)
            ),
            P::CubicTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => write!(
                d,
                "C{} {} {} {} {} {} ",
                num(ox + x1 * em),
                num(oy + y1 * em),
                num(ox + x2 * em),
                num(oy + y2 * em),
                num(ox + x * em),
                num(oy + y * em)
            ),
            P::Close => write!(d, "Z "),
        };
    }
    d.truncate(d.trim_end().len());
    d
}

/// One glyph's outline as an SVG path `d`, y-flipped and scaled to `em`.
///
/// Geometry ported from `ratex-svg` 0.1.14 (MIT). The 0.01 tolerance is theirs:
/// `ab_glyph` hands back a flat list of curves, and a start point that does not
/// continue the previous end point begins a new closed subpath.
fn outline_d(
    px: f32,
    py: f32,
    em: f32,
    font: &ab_glyph::FontArc,
    gid: ab_glyph::GlyphId,
) -> Option<String> {
    use ab_glyph::{Font as _, OutlineCurve};

    let outline = font.outline(gid)?;
    let s = em / font.units_per_em().unwrap_or(1000.0);
    let at = |p: &ab_glyph::Point| (px + p.x * s, py - p.y * s);
    let push_pt = |buf: &mut String, q: &ab_glyph::Point| {
        let (x, y) = at(q);
        let _ = write!(buf, "{} {}", num(x as f64), num(y as f64));
    };

    let mut d = String::new();
    let mut last: Option<(f32, f32)> = None;
    for curve in &outline.curves {
        let (start, end) = match curve {
            OutlineCurve::Line(a, b) => (at(a), at(b)),
            OutlineCurve::Quad(a, _, b) => (at(a), at(b)),
            OutlineCurve::Cubic(a, _, _, b) => (at(a), at(b)),
        };
        if last.is_none_or(|(lx, ly)| (lx - start.0).abs() > 0.01 || (ly - start.1).abs() > 0.01) {
            if last.is_some() {
                d.push_str("Z ");
            }
            let _ = write!(d, "M{} {} ", num(start.0 as f64), num(start.1 as f64));
        }
        match curve {
            OutlineCurve::Line(_, b) => {
                d.push('L');
                push_pt(&mut d, b);
                d.push(' ');
            }
            OutlineCurve::Quad(_, c, b) => {
                d.push('Q');
                push_pt(&mut d, c);
                d.push(' ');
                push_pt(&mut d, b);
                d.push(' ');
            }
            OutlineCurve::Cubic(_, c1, c2, b) => {
                d.push('C');
                push_pt(&mut d, c1);
                d.push(' ');
                push_pt(&mut d, c2);
                d.push(' ');
                push_pt(&mut d, b);
                d.push(' ');
            }
        }
        last = Some(end);
    }
    if last.is_some() {
        d.push('Z');
    }
    if d.is_empty() {
        None
    } else {
        d.truncate(d.trim_end().len());
        Some(d)
    }
}

/// Shortest decimal that still places a glyph correctly at display sizes.
fn num(n: f64) -> String {
    let mut s = format!("{n:.4}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-" {
        "0".into()
    } else {
        let len = trimmed.len();
        s.truncate(len);
        s
    }
}

/// Escape a character for XML text content.
///
/// Only reached for the `<text>` fallback, and only for one character at a
/// time — but a document is untrusted input on both render paths, so a `<` that
/// survives is markup injection.
fn escape_xml(c: char) -> Cow<'static, str> {
    match c {
        '&' => Cow::Borrowed("&amp;"),
        '<' => Cow::Borrowed("&lt;"),
        '>' => Cow::Borrowed("&gt;"),
        other => Cow::Owned(other.to_string()),
    }
}
