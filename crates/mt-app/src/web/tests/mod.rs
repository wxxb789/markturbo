use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use mt_core::rendering::RendererRegistry;
use mt_core::{DocType, Document};
use nsh_core::{Color, prelude::*};

use super::*;

mod host_and_rendering;
mod links_and_html;
mod scripts;

const DOCUMENT_POLICY: &str = r#"<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:">"#;
const HOST_POLICY_CONTENT: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; frame-src 'self'";

fn registry() -> RendererRegistry {
    RendererRegistry::with_defaults()
}

fn parse(html: &str) -> RcDom {
    html5ever::parse_document(RcDom::default(), Default::default())
        .from_utf8()
        .read_from(&mut html.as_bytes())
        .expect("parse the page")
}

fn elements(handle: &Handle, name: &str) -> Vec<Handle> {
    fn walk(handle: &Handle, name: &str, found: &mut Vec<Handle>) {
        if let NodeData::Element { name: tag, .. } = &handle.data
            && &*tag.local == name
        {
            found.push(handle.clone());
        }
        for child in handle.children.borrow().iter() {
            walk(child, name, found);
        }
    }
    let mut found = Vec::new();
    walk(handle, name, &mut found);
    found
}

fn only(dom: &RcDom, name: &str) -> Handle {
    let found = elements(&dom.document, name);
    assert_eq!(found.len(), 1, "exactly one <{name}>");
    found[0].clone()
}

fn attribute(handle: &Handle, name: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &handle.data else {
        return None;
    };
    attrs
        .borrow()
        .iter()
        .find(|attr| &*attr.name.local == name)
        .map(|attr| attr.value.to_string())
}

fn first_element_child(handle: &Handle) -> Handle {
    handle
        .children
        .borrow()
        .iter()
        .find(|child| matches!(child.data, NodeData::Element { .. }))
        .cloned()
        .expect("an element child")
}

fn is_csp_meta(handle: &Handle) -> bool {
    matches!(&handle.data, NodeData::Element { name, .. } if &*name.local == "meta")
        && attribute(handle, "http-equiv")
            .is_some_and(|value| value.eq_ignore_ascii_case("content-security-policy"))
}

fn element_order(handle: &Handle) -> Vec<String> {
    fn walk(handle: &Handle, order: &mut Vec<String>) {
        if let NodeData::Element { name, .. } = &handle.data {
            order.push(name.local.to_string());
        }
        for child in handle.children.borrow().iter() {
            walk(child, order);
        }
    }
    let mut order = Vec::new();
    walk(handle, &mut order);
    order
}

fn parse_svg(html: &str) -> roxmltree::Document<'_> {
    let start = html.find("<svg").expect("an svg element");
    let end = html.rfind("</svg>").expect("the svg's end") + "</svg>".len();
    roxmltree::Document::parse(&html[start..end]).expect("well-formed svg")
}

fn body(html: &str) -> &str {
    let start = html.find("<body>").expect("body") + "<body>".len();
    let end = html.rfind("</body>").expect("/body");
    &html[start..end]
}

fn css_color(html: &str, name: &str) -> Color {
    let prefix = format!("{name}: ");
    let value = html
        .lines()
        .find_map(|line| line.trim().strip_prefix(&prefix))
        .expect("CSS color variable");
    css_hex(value)
}

fn css_rule_color(html: &str, selector: &str, property: &str) -> Color {
    let selector = format!("{selector} {{");
    let rule = html
        .split_once(&selector)
        .expect("CSS rule")
        .1
        .split_once('}')
        .expect("CSS rule end")
        .0;
    let property = format!("{property}: ");
    let value = rule
        .split(';')
        .find_map(|declaration| declaration.trim().strip_prefix(&property))
        .expect("CSS rule color");
    value
        .strip_prefix("var(")
        .and_then(|variable| variable.strip_suffix(')'))
        .map(|variable| css_color(html, variable))
        .unwrap_or_else(|| css_hex(value))
}

fn css_hex(value: &str) -> Color {
    let value = value
        .trim()
        .trim_end_matches(';')
        .strip_prefix('#')
        .expect("hex color");
    let [red, green, blue] = std::array::from_fn(|index| {
        u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).expect("hex channel")
    });
    Color::rgba(red, green, blue, 0xff)
}

fn contrast_ratio(foreground: Color, background: Color) -> f32 {
    let background = Hsla::from(background);
    background
        .blend(Hsla::from(foreground))
        .contrast_ratio(background)
}

fn md(src: &str) -> Document {
    Document::with_type(DocType::Markdown, src.to_string())
}

fn page(doc: &Document, registry: &RendererRegistry, dark: bool) -> String {
    frame_document(&build_html(doc, registry, dark))
}

fn frame_document(host: &str) -> String {
    let (_, iframe) = host
        .split_once("<iframe sandbox=\"allow-scripts\" srcdoc=\"")
        .unwrap();
    let (encoded, tail) = iframe.split_once("\"></iframe>").unwrap();
    assert_eq!(tail, format!("{HOST_RELAY}</body></html>"));
    encoded.replace("&quot;", "\"").replace("&amp;", "&")
}
