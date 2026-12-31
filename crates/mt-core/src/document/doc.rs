//! The central document model.
//!
//! A `Document` owns the authoritative source text and a parsed view of it. The
//! source is never rewritten by parsing: everything derived carries byte spans
//! back into the original, so "open and preview" is guaranteed lossless and
//! saving writes back exactly what the editor holds.

use std::path::{Path, PathBuf};

use markdown::{ParseOptions, mdast};

use super::block::{Block, BlockKind, DiagramKind, MdxKind};
use super::doctype::DocType;
use super::frontmatter;
use super::outline::{Heading, Outline};
use crate::diagnostic::Diagnostic;

/// A parsed document: source of truth plus derived structure.
#[derive(Debug, Clone)]
pub struct Document {
    path: Option<PathBuf>,
    doc_type: DocType,
    source: String,
    /// Raw frontmatter YAML, if the document opens with one.
    frontmatter_raw: Option<String>,
    /// Parsed frontmatter. `None` when absent or malformed.
    frontmatter: Option<serde_yaml::Value>,
    blocks: Vec<Block>,
    outline: Outline,
    diagnostics: Vec<Diagnostic>,
}

impl Document {
    /// Parse `source` as the document at `path`.
    ///
    /// Never fails: parse problems become diagnostics so a broken file still
    /// opens and can be repaired in the editor.
    pub fn new(path: Option<PathBuf>, source: String) -> Self {
        let doc_type = path
            .as_deref()
            .map(DocType::of)
            .unwrap_or(DocType::Markdown);
        let mut doc = Self {
            path,
            doc_type,
            source,
            frontmatter_raw: None,
            frontmatter: None,
            blocks: Vec::new(),
            outline: Outline::default(),
            diagnostics: Vec::new(),
        };
        doc.reparse();
        doc
    }

    /// Parse an in-memory document with an explicit type (no path).
    pub fn with_type(doc_type: DocType, source: String) -> Self {
        let mut doc = Self {
            path: None,
            doc_type,
            source,
            frontmatter_raw: None,
            frontmatter: None,
            blocks: Vec::new(),
            outline: Outline::default(),
            diagnostics: Vec::new(),
        };
        doc.reparse();
        doc
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn doc_type(&self) -> DocType {
        self.doc_type
    }

    /// The authoritative source text.
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn outline(&self) -> &Outline {
        &self.outline
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn frontmatter(&self) -> Option<&serde_yaml::Value> {
        self.frontmatter.as_ref()
    }

    pub fn frontmatter_raw(&self) -> Option<&str> {
        self.frontmatter_raw.as_deref()
    }

    /// Replace the source and reparse. This is the only mutation path, so the
    /// derived state can never drift from the text.
    pub fn set_source(&mut self, source: String) {
        if self.source == source {
            return;
        }
        self.source = source;
        self.reparse();
    }

    /// Blocks that need an out-of-band renderer (diagram or math).
    pub fn renderable_blocks(&self) -> impl Iterator<Item = &Block> {
        self.blocks.iter().filter(|b| b.needs_renderer())
    }

    /// The block containing `offset`, for block-scoped operations such as
    /// translating "the block the cursor is in".
    pub fn block_at(&self, offset: usize) -> Option<&Block> {
        self.blocks
            .iter()
            .find(|b| b.range.start <= offset && offset < b.range.end)
    }

    fn reparse(&mut self) {
        self.diagnostics.clear();
        self.blocks.clear();
        self.outline = Outline::default();

        let (fm, _) = frontmatter::split(&self.source);
        self.frontmatter_raw = fm.as_ref().map(|f| f.raw.clone());
        self.frontmatter = match fm.as_ref() {
            Some(f) => match frontmatter::parse_yaml(&f.raw) {
                Ok(value) => Some(value),
                Err(diag) => {
                    self.diagnostics.push(diag);
                    None
                }
            },
            None => None,
        };
        if frontmatter::has_unterminated_fence(&self.source) {
            self.diagnostics.push(
                Diagnostic::warning(
                    "frontmatter",
                    "unterminated `---` block; treated as content",
                )
                .at_line(1),
            );
        }

        let options = parse_options(self.doc_type);
        // markdown-rs parses the whole document including frontmatter, so
        // offsets are already document-absolute.
        let tree = match markdown::to_mdast(&self.source, &options) {
            Ok(tree) => tree,
            Err(message) => {
                let mut diag = Diagnostic::error(
                    if self.doc_type.is_mdx() {
                        "mdx"
                    } else {
                        "markdown"
                    },
                    message.reason.clone(),
                );
                if let Some(place) = message.place.as_ref() {
                    diag = diag.at_line(place_line(place));
                }
                self.diagnostics.push(diag);
                // A document that fails to parse still opens as source-only:
                // one block covering everything, so nothing is lost.
                self.blocks.push(Block {
                    kind: BlockKind::Markdown,
                    range: 0..self.source.len(),
                    line: 1,
                    content: self.source.clone(),
                });
                return;
            }
        };

        let mdast::Node::Root(root) = tree else {
            return;
        };
        for node in &root.children {
            if let Some(block) = self.to_block(node) {
                self.blocks.push(block);
            }
            if let mdast::Node::Heading(h) = node {
                self.outline.headings.push(Heading {
                    depth: h.depth,
                    text: node_text(node),
                    offset: node.position().map(|p| p.start.offset).unwrap_or(0),
                    line: node.position().map(|p| p.start.line).unwrap_or(1),
                });
            }
        }
        self.outline.structural = Outline::collect_structural(&self.blocks);

        for block in &self.blocks {
            if let BlockKind::Diagram(DiagramKind::Other(name)) = &block.kind {
                self.diagnostics.push(
                    Diagnostic::info(
                        name.clone(),
                        format!("no renderer registered for `{name}`; showing source"),
                    )
                    .at_line(block.line),
                );
            }
        }
    }

    fn to_block(&self, node: &mdast::Node) -> Option<Block> {
        let position = node.position()?;
        let range = position.start.offset..position.end.offset;
        let line = position.start.line;
        let source_slice = self.source.get(range.clone()).unwrap_or_default();

        let (kind, content) = match node {
            mdast::Node::Code(code) => {
                let lang = code.lang.as_deref().unwrap_or("").trim();
                // The fence body, not the fence: renderers want the diagram
                // source verbatim.
                let content = code.value.clone();
                match DiagramKind::from_lang(lang) {
                    Some(diagram) => (BlockKind::Diagram(diagram), content),
                    None if lang.eq_ignore_ascii_case("math")
                        || lang.eq_ignore_ascii_case("latex")
                        || lang.eq_ignore_ascii_case("tex") =>
                    {
                        (BlockKind::Math, content)
                    }
                    None => (
                        BlockKind::Code {
                            lang: (!lang.is_empty()).then(|| lang.to_string()),
                        },
                        content,
                    ),
                }
            }
            mdast::Node::Math(math) => (BlockKind::Math, math.value.clone()),
            mdast::Node::Html(_) => (BlockKind::Html, source_slice.to_string()),
            mdast::Node::MdxjsEsm(_) => (
                BlockKind::Mdx(MdxKind::EsmStatement),
                source_slice.to_string(),
            ),
            mdast::Node::MdxJsxFlowElement(_) => (
                BlockKind::Mdx(MdxKind::JsxElement),
                source_slice.to_string(),
            ),
            mdast::Node::MdxFlowExpression(_) => (
                BlockKind::Mdx(MdxKind::Expression),
                source_slice.to_string(),
            ),
            // Frontmatter is modeled separately; skip the AST node so it does
            // not show up as a content block.
            mdast::Node::Yaml(_) | mdast::Node::Toml(_) => return None,
            _ => (BlockKind::Markdown, source_slice.to_string()),
        };

        Some(Block {
            kind,
            range,
            line,
            content,
        })
    }
}

/// Parse options for a document type.
///
/// MDX and raw HTML are mutually exclusive in markdown-rs (HTML wins when both
/// are on), which is exactly why the document type — not a global setting —
/// selects them.
pub fn parse_options(doc_type: DocType) -> ParseOptions {
    let mut options = ParseOptions::gfm();
    options.constructs.frontmatter = true;
    options.constructs.math_flow = true;
    options.constructs.math_text = true;

    if doc_type.is_mdx() {
        options.constructs.html_flow = false;
        options.constructs.html_text = false;
        options.constructs.autolink = false;
        options.constructs.code_indented = false;
        options.constructs.mdx_esm = true;
        options.constructs.mdx_expression_flow = true;
        options.constructs.mdx_expression_text = true;
        options.constructs.mdx_jsx_flow = true;
        options.constructs.mdx_jsx_text = true;
        // markdown-rs only enables ESM when given a parse callback. We have no
        // JS engine, and we don't need one: the structural boundary is a blank
        // line, which markdown-rs already finds. Accepting every statement means
        // native mode sees the block (for the outline and for not corrupting the
        // file), while the WebView path — which runs a real MDX compiler —
        // remains the authority on JS validity.
        options.mdx_esm_parse = Some(Box::new(|_: &str| markdown::MdxSignal::Ok));
    }
    options
}

fn place_line(place: &markdown::message::Place) -> usize {
    match place {
        markdown::message::Place::Point(p) => p.line,
        markdown::message::Place::Position(p) => p.start.line,
    }
}

/// Concatenate the text content of a node, for headings and outline labels.
fn node_text(node: &mdast::Node) -> String {
    match node {
        mdast::Node::Text(t) => t.value.clone(),
        mdast::Node::InlineCode(c) => c.value.clone(),
        mdast::Node::InlineMath(m) => m.value.clone(),
        _ => node
            .children()
            .map(|children| children.iter().map(node_text).collect::<String>())
            .unwrap_or_default(),
    }
}
