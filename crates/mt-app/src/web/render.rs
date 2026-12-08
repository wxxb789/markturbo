//! Markdown/MDX HTML rendering, preview theme CSS variables, and diagnostics.

use mt_core::rendering::{RenderOutcome, RendererRegistry};
use mt_core::settings::Language;
use mt_core::{Block, BlockKind, DocType, Document};
use nsh_core::Color;

use super::scripts::{collect_mdx_scripts, render_markdown_scripts};

pub(super) fn render_markdown_document(
    doc: &Document,
    registry: &RendererRegistry,
    dark: bool,
    language: Language,
    head_prefix: &str,
) -> String {
    let body = if doc.doc_type() == DocType::Mdx {
        render_mdx_body(doc, registry, language)
    } else {
        render_markdown_body(doc, registry, language)
    };
    format!(
        "<!doctype html><html><head>{head_prefix}<meta charset=\"utf-8\">\
         <style>{vars}\n:root {{\n  --danger-color: {danger};\n}}\n{STYLE}</style>\
         </head><body>{body}</body></html>",
        vars = css_variables(dark),
        danger = css_hex_color(if dark {
            crate::ui::tokens::DARK.danger
        } else {
            crate::ui::tokens::LIGHT.danger
        }),
    )
}

fn css_variables(dark: bool) -> &'static str {
    if dark {
        r#":root {
  color-scheme: dark;
  --bg-color: #0d1117;
  --text-color: #e6edf3;
  --text-secondary: #aab3bd;
  --text-muted: #8b949e;
  --border-color: #30363d;
  --link-color: #58a6ff;
  --code-bg: #2c333c;
  --code-block-bg: #161b22;
  --blockquote-border: #30363d;
  --table-header-bg: #161b22;
  --selection-bg: #1f3f66;
  --highlight-bg: #4a3a12;
  --accent-color: #58a6ff;
  --body-font: -apple-system, "Segoe UI", system-ui, "PingFang SC", "Noto Sans SC", sans-serif;
  --body-line-height: 1.6;
}"#
    } else {
        r#":root {
  color-scheme: light;
  --bg-color: #ffffff;
  --text-color: #24292f;
  --text-secondary: #656d76;
  --text-muted: #656d76;
  --border-color: #d0d7de;
  --link-color: #0969da;
  --code-bg: #eef1f4;
  --code-block-bg: #f6f8fa;
  --blockquote-border: #d0d7de;
  --table-header-bg: #f6f8fa;
  --selection-bg: #cfe3fb;
  --highlight-bg: #fff3bf;
  --accent-color: #0969da;
  --body-font: -apple-system, "Segoe UI", system-ui, "PingFang SC", "Noto Sans SC", sans-serif;
  --body-line-height: 1.6;
}"#
    }
}

fn css_hex_color(color: Color) -> String {
    let (red, green, blue, _) = color.to_f64();
    format!(
        "#{:02X}{:02X}{:02X}",
        (red * 255.0).round() as u8,
        (green * 255.0).round() as u8,
        (blue * 255.0).round() as u8
    )
}

fn render_markdown_body(doc: &Document, registry: &RendererRegistry, language: Language) -> String {
    let mut out = String::new();
    let mut markdown_run = String::new();

    for block in doc.blocks() {
        match block.renderer_id() {
            Some(id) => {
                // Flush accumulated prose before the out-of-band block so ordering is preserved.
                flush_markdown(&mut out, &mut markdown_run, doc);
                out.push_str(&render_out_of_band(block, id, registry, language));
            }
            None => {
                markdown_run.push_str(&doc.source()[block.range.clone()]);
                markdown_run.push_str("\n\n");
            }
        }
    }
    flush_markdown(&mut out, &mut markdown_run, doc);
    out
}

fn flush_markdown(out: &mut String, run: &mut String, doc: &Document) {
    if run.trim().is_empty() {
        run.clear();
        return;
    }
    let mut options = markdown::Options {
        parse: mt_core::document::doc::parse_options(doc.doc_type()),
        compile: markdown::CompileOptions {
            allow_dangerous_html: true,
            allow_dangerous_protocol: false,
            gfm_tagfilter: true,
            ..markdown::CompileOptions::default()
        },
    };
    let rendered = render_markdown_scripts(run, &mut options, |source, options| {
        markdown::to_html_with_options(source, options).map_err(|message| message.reason)
    });
    match rendered {
        Ok(html) => out.push_str(&html),
        Err(message) => out.push_str(&diagnostic_html("markdown rendering failed", &message, run)),
    }
    run.clear();
}

fn render_out_of_band(
    block: &Block,
    id: &str,
    registry: &RendererRegistry,
    language: Language,
) -> String {
    match registry.render(id, &block.content) {
        RenderOutcome::Svg(markup) => {
            format!("<figure class=\"mt-render mt-{id}\">{markup}</figure>")
        }
        RenderOutcome::Failed(diag) => {
            let title = match &block.kind {
                BlockKind::Diagram(kind) => {
                    crate::i18n::diagram_failure_label(language, &kind.to_string())
                }
                _ => format!("{} rendering failed", diag.source),
            };
            diagnostic_html(&title, &diag.message, &block.content)
        }
    }
}

fn render_mdx_body(doc: &Document, registry: &RendererRegistry, language: Language) -> String {
    if let Some(diag) = doc.diagnostics().iter().find(|diag| diag.source == "mdx") {
        return diagnostic_html(
            &format!("{} rendering failed", diag.source),
            &diag.message,
            doc.source(),
        );
    }

    let mut out = String::new();
    let mut markdown_run = String::new();

    for block in doc.blocks() {
        if let Some(id) = block.renderer_id() {
            flush_markdown(&mut out, &mut markdown_run, doc);
            out.push_str(&render_out_of_band(block, id, registry, language));
            continue;
        }
        match block.kind {
            BlockKind::Mdx(kind) => {
                flush_markdown(&mut out, &mut markdown_run, doc);
                if kind == mt_core::document::block::MdxKind::JsxElement
                    && mt_core::document::outline::jsx_tag_name(&block.content).as_deref()
                        == Some("script")
                    && !block.content.ends_with("/>")
                {
                    out.push_str(&block.content);
                } else {
                    out.push_str(&mdx_placeholder(kind, &block.content));
                    if kind == mt_core::document::block::MdxKind::JsxElement {
                        let parse = mt_core::document::doc::parse_options(DocType::Mdx);
                        for script in collect_mdx_scripts(&block.content, &parse) {
                            out.push_str(&script);
                        }
                    }
                }
            }
            _ => {
                markdown_run.push_str(&doc.source()[block.range.clone()]);
                markdown_run.push_str("\n\n");
            }
        }
    }
    flush_markdown(&mut out, &mut markdown_run, doc);

    out
}

fn mdx_placeholder(kind: mt_core::document::block::MdxKind, source: &str) -> String {
    let label = match kind {
        mt_core::document::block::MdxKind::JsxElement => {
            mt_core::document::outline::jsx_tag_name(source)
                .map(|n| format!("&lt;{n} /&gt;"))
                .unwrap_or_else(|| "JSX".into())
        }
        other => other.label().to_string(),
    };
    format!(
        "<div class=\"mt-mdx\"><span class=\"mt-mdx-label\">{label}</span><pre>{}</pre></div>",
        escape(source)
    )
}

fn diagnostic_html(title: &str, message: &str, original: &str) -> String {
    let original = if original.trim().is_empty() {
        String::new()
    } else {
        format!("<pre>{}</pre>", escape(original))
    };
    format!(
        "<div class=\"mt-error\"><div class=\"mt-error-title\">{}</div><div class=\"mt-error-msg\">{}</div>{original}</div>",
        escape(title),
        escape(message)
    )
}

#[cfg(test)]
pub(super) fn diagnostic_html_for_test(title: &str, message: &str, original: &str) -> String {
    diagnostic_html(title, message, original)
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

const STYLE: &str = r#"
body { font-family: var(--body-font, -apple-system, "Segoe UI", system-ui, sans-serif);
       line-height: var(--body-line-height, 1.6);
       color: var(--text-color, inherit); background: var(--bg-color, transparent);
       margin: 0; padding: 32px 40px; max-width: 62rem; }
::selection { background: var(--selection-bg, rgba(127,127,127,.3)); }
a { color: var(--link-color, inherit); }
h1, h2, h3, h4, h5, h6 { line-height: 1.3; margin: 1.6em 0 .6em; }
h1 { font-size: 1.9em; letter-spacing: -0.01em; }
h1, h2 { border-bottom: 1px solid var(--border-color, rgba(127,127,127,.35));
         padding-bottom: .3em; }
strong { color: var(--accent-color, inherit); }
hr { border: none; border-top: 1px solid var(--border-color, rgba(127,127,127,.35));
     margin: 2em 0; }
pre  { background: var(--code-block-bg, rgba(127,127,127,.12)); padding: 14px 16px;
       border-radius: 8px; overflow-x: auto; line-height: 1.5; }
code { font-family: ui-monospace, "Cascadia Code", Consolas, monospace; font-size: .9em;
       background: var(--code-bg, rgba(127,127,127,.15)); border-radius: 4px;
       padding: .15em .35em; }
pre code { background: none; padding: 0; }
table { border-collapse: collapse; margin: 1.2em 0; }
th, td { border: 1px solid var(--border-color, rgba(127,127,127,.35)); padding: 7px 12px; }
th { background: var(--table-header-bg, rgba(127,127,127,.12)); color: var(--text-secondary, inherit); }
mark { background: var(--highlight-bg, rgba(240,200,60,.35)); color: inherit; }
blockquote { border-left: 3px solid var(--blockquote-border, rgba(127,127,127,.4));
             color: var(--text-secondary, inherit); margin-left: 0; padding-left: 1.1em; }
img, svg { max-width: 100%; }
.mt-render { margin: 1.4em 0; text-align: center; }
.mt-error { border: 1px solid #d9534f; border-left-width: 4px; border-radius: 8px;
            padding: 10px 14px; margin: 1.2em 0; }
.mt-error-title { font-weight: 600; color: var(--danger-color); }
.mt-error-msg   { white-space: pre-wrap; margin: .4em 0; font-size: .92em; }
.mt-mdx { border: 1px dashed var(--border-color, rgba(127,127,127,.6)); border-radius: 8px;
          padding: 8px 12px; margin: 1.2em 0; }
.mt-mdx-label { font-family: ui-monospace, monospace; font-size: .85em;
                color: var(--text-muted, inherit); }
"#;
