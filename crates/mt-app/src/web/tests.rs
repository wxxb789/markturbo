use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use mt_core::rendering::RendererRegistry;
use mt_core::{DocType, Document};

use html5ever::tree_builder::QuirksMode;

use super::*;

const DOCUMENT_POLICY: &str = r#"<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:">"#;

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

#[test]
fn generated_pages_install_csp_before_scripts_or_components_on_first_build() {
    let diagram = r#"<svg><text id="node"></text></svg>"#;
    let script =
        r#"<script>document.getElementById("node").textContent = "Diagram label";</script>"#;
    let registry = registry();
    let markdown = page(&md(&format!("{diagram}\n\n{script}")), &registry, false);
    let mdx = page(
        &Document::with_type(DocType::Mdx, "# Title\n\n<Chart data={rows} />\n".into()),
        &registry,
        false,
    );
    for (page, author) in [(&markdown, script), (&mdx, "<div class=\"mt-mdx\">")] {
        let dom = parse(page);
        assert_eq!(
            dom.quirks_mode,
            QuirksMode::NoQuirks,
            "the generated page is standards mode: {page}"
        );
        assert!(
            is_csp_meta(&first_element_child(&only(&dom, "head"))),
            "the policy is the head's first element: {page}"
        );
        let policies = elements(&dom.document, "meta")
            .iter()
            .filter(|meta| is_csp_meta(meta))
            .count();
        assert_eq!(policies, 1, "one policy per page: {page}");
        assert!(page.contains(author), "{page}");
    }
    assert!(markdown.find(diagram).unwrap() < markdown.find(script).unwrap());
    assert!(mdx.contains("&lt;Chart /&gt;"));
    assert!(mdx.contains("<h1>Title</h1>"));
}

#[test]
fn installs_the_frame_prelude_after_csp_and_before_authored_scripts() {
    let author = "<script>author()</script>";
    let registry = registry();
    let dns_off = r#"<meta http-equiv="x-dns-prefetch-control" content="off">"#;
    for kind in [DocType::Html, DocType::Markdown, DocType::Mdx] {
        let doc = Document::with_type(kind, author.into());
        let document = page(&doc, &registry, false);
        let (_, after_policy) = document.split_once(DOCUMENT_POLICY).unwrap();
        let (before_author, _) = after_policy.split_once(author).unwrap();
        assert!(!before_author.contains("window.navigation"), "{kind:?}");
        assert!(
            before_author
                .strip_prefix(dns_off)
                .is_some_and(|tail| tail.starts_with("<script>")),
            "{kind:?}"
        );
        for name in [
            "RTCPeerConnection",
            "webkitRTCPeerConnection",
            "RTCDataChannel",
            "RTCIceTransport",
            "RTCIceCandidate",
            "RTCRtpSender",
            "RTCRtpReceiver",
            "RTCRtpTransceiver",
            "RTCSctpTransport",
            "RTCDtlsTransport",
            "RTCSessionDescription",
        ] {
            assert!(
                before_author.contains(&format!("\"{name}\"")),
                "{kind:?}: {name}"
            );
        }
        assert!(before_author.contains(r#"addEventListener("click", followLink, true)"#));
        assert!(before_author.contains(r#"addEventListener("auxclick", followLink, true)"#));
        assert!(
            before_author
                .contains(r#"addEventListener("submit", event => event.preventDefault(), true)"#)
        );
    }
}

#[test]
fn the_frame_sandbox_admits_scripts_and_no_escape_token() {
    let host = build_html(&md("# x\n"), &registry(), false);
    let dom = parse(&host);
    let frame = only(&dom, "iframe");
    let sandbox = attribute(&frame, "sandbox").expect("the sandbox attribute");
    let tokens: Vec<&str> = sandbox.split_whitespace().collect();
    assert_eq!(tokens, ["allow-scripts"]);
    for forbidden in [
        "allow-popups",
        "allow-top-navigation",
        "allow-forms",
        "allow-same-origin",
        "allow-modals",
        "allow-downloads",
    ] {
        assert!(!tokens.contains(&forbidden), "{forbidden} in {sandbox}");
    }
}
