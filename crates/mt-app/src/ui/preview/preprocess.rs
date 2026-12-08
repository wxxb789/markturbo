//! View-independent diagram and Markdown preprocessing for the native and Web
//! preview surfaces.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::LazyLock;

use mt_core::{
    BlockKind, Document,
    rendering::{RenderOutcome, RendererRegistry},
    settings::Language,
};
use nsh_core::{element::ImageSrc, prelude::*};

use crate::{
    i18n,
    ui::{prims, tokens},
};

pub(super) fn renderer() -> &'static RendererRegistry {
    static REGISTRY: LazyLock<RendererRegistry> = LazyLock::new(RendererRegistry::with_defaults);
    &REGISTRY
}

pub(super) fn preprocess_markdown(source: &str, path: &Path, language: Language) -> String {
    let document = Document::new(Some(path.to_path_buf()), source.to_owned());
    let mut out = source.to_owned();
    for block in document.blocks().iter().rev() {
        let BlockKind::Diagram(kind) = &block.kind else {
            continue;
        };
        let replacement = match renderer().render(kind.id(), &block.content) {
            RenderOutcome::Svg(markup) => format!(
                "\n<img src=\"{}\" alt=\"{}\">\n",
                svg_data_uri(&markup),
                kind
            ),
            RenderOutcome::Failed(_) => format!(
                "\n> **{}**\n\n{}",
                i18n::diagram_failure_label(language, &kind.to_string()),
                &source[block.range.clone()]
            ),
        };
        out.replace_range(block.range.clone(), &replacement);
    }
    out
}

/// An SVG data URL the preview's image can load.
fn svg_data_uri(markup: &str) -> String {
    let mut uri = String::with_capacity(markup.len() + 32);
    uri.push_str("data:image/svg+xml,");
    for byte in markup.bytes() {
        if byte.is_ascii_alphanumeric() || b" -._~!$'()*+,;=:@/?".contains(&byte) {
            uri.push(byte as char);
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    uri
}

pub(super) fn render_diagram(
    kind: &str,
    label: &str,
    source: &str,
    language: Language,
) -> AnyElement {
    match renderer().render(kind, source) {
        RenderOutcome::Svg(markup) => svg(ImageSrc::svg_markup(&markup)).into_element(),
        RenderOutcome::Failed(_) => view()
            .test_id("diagram-failure")
            .flex_col()
            .gap(px(tokens::SPACE_2))
            .child(prims::faint(i18n::diagram_failure_label(language, label)))
            .child(prims::source_ink(source.to_owned(), move || {
                tokens::palette().ink_rest
            }))
            .into_element(),
    }
}
