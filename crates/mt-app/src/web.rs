//! Sandboxed WebView preview host builder.
//!
//! Wraps rendered Markdown/MDX/HTML inside a single `sandbox="allow-scripts"`
//! `srcdoc` iframe with strict CSP, WebRTC/navigation lockdown, inert `<link>`
//! neutralization, and a host-side message relay to `window.nsh.postMessage`.

use mt_core::rendering::RendererRegistry;
use mt_core::settings::Language;
use mt_core::{DocType, Document};

mod html_scan;
mod render;
mod sanitize;
mod scripts;

const CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:";
const HOST_FRAME_SRC: &str = "; frame-src 'self'";
// WebView2 NavigateToString limits the UTF-16 htmlContent to 2 * 1024 * 1024 bytes.
const MAX_HOST_UTF16_UNITS: usize = 1024 * 1024;
const FRAME_PRELUDE: &str = r#"<meta http-equiv="x-dns-prefetch-control" content="off"><script>(() => {
    for (const name of [
        "RTCPeerConnection", "webkitRTCPeerConnection", "RTCDataChannel",
        "RTCIceTransport", "RTCIceCandidate", "RTCRtpSender", "RTCRtpReceiver",
        "RTCRtpTransceiver", "RTCSctpTransport", "RTCDtlsTransport", "RTCSessionDescription"
    ]) {
        const disabled = {value: undefined, configurable: false, writable: false};
        for (let proto = Object.getPrototypeOf(window); proto; proto = Object.getPrototypeOf(proto)) {
            if (Object.getOwnPropertyDescriptor(proto, name)) Object.defineProperty(proto, name, disabled);
        }
        Object.defineProperty(window, name, disabled);
    }
    const linkUrl = event => {
        const link = event.composedPath().find(node =>
            (node.localName === "a" || node.localName === "area") &&
            (node.hasAttribute("href") || node.hasAttribute("xlink:href")));
        if (!link) return null;
        event.preventDefault();
        const href = link.getAttribute("href") ?? link.getAttribute("xlink:href") ?? "";
        const scheme = /^([A-Za-z][A-Za-z0-9+.-]*):/.exec(href);
        return scheme && ["http", "https", "mailto"].includes(scheme[1].toLowerCase()) ? href : null;
    };
    const followLink = event => {
        const url = linkUrl(event);
        if (url !== null) parent.postMessage(url, "*");
    };
    addEventListener("click", followLink, true);
    addEventListener("auxclick", followLink, true);
    addEventListener("submit", event => event.preventDefault(), true);
})();</script>"#;

/// The document frame cannot reach the session bridge on every backend
/// (`nsh-platform-linux` and `nsh-platform-macos` inject it into the top
/// frame only), so the host carries the frame's URL message to the bridge.
const HOST_RELAY: &str = "<script>(() => {
    const frame = document.querySelector(\"iframe\");
    addEventListener(\"message\", event => {
        if (event.source !== frame.contentWindow || typeof event.data !== \"string\") return;
        if (window.nsh && typeof window.nsh.postMessage === \"function\") window.nsh.postMessage(event.data);
    });
})();</script>";

pub fn build_html(doc: &Document, registry: &RendererRegistry, dark: bool) -> String {
    build_html_localized(doc, registry, dark, Language::default())
}

pub(crate) fn build_html_localized(
    doc: &Document,
    registry: &RendererRegistry,
    dark: bool,
    language: Language,
) -> String {
    let head_prefix = format!("{}{FRAME_PRELUDE}", csp_meta(""));
    let page = match doc.doc_type() {
        DocType::Html => sanitize::build_html_raw(doc.source(), &head_prefix),
        _ => render::render_markdown_document(doc, registry, dark, language, &head_prefix),
    };
    let host_prefix = format!(
        "<!doctype html><html><head>{host_csp}<meta charset=\"utf-8\">\
         <style>iframe{{position:fixed;inset:0;width:100%;height:100%;border:0}}</style>\
         </head><body><iframe sandbox=\"allow-scripts\" srcdoc=\"",
        host_csp = csp_meta(HOST_FRAME_SRC),
    );
    let host_suffix = format!("\"></iframe>{HOST_RELAY}</body></html>");
    let page = sanitize::neutralize_document_links(&page);
    let host = format!("{host_prefix}{}{host_suffix}", escape_srcdoc(&page));
    if host.encode_utf16().count() > MAX_HOST_UTF16_UNITS {
        let too_large = crate::i18n::t(language, crate::i18n::Key::PreviewTooLarge);
        return format!(
            "<!doctype html><html><head>{csp}<meta charset=\"utf-8\"></head>\
             <body><p role=\"alert\">{too_large}</p></body></html>",
            csp = csp_meta(""),
        );
    }
    host
}

fn escape_srcdoc(page: &str) -> String {
    let mut out = String::with_capacity(page.len());
    for c in page.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

fn csp_meta(extra: &str) -> String {
    format!("<meta http-equiv=\"Content-Security-Policy\" content=\"{CSP}{extra}\">")
}

#[cfg(test)]
mod tests;
