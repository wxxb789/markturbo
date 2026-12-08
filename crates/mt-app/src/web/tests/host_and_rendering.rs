use super::*;
use crate::web::render::diagnostic_html_for_test as diagnostic_html;
use html5ever::tree_builder::QuirksMode;

#[test]
fn renders_ordinary_markdown() {
    let html = page(&md("# Title\n\nSome *text*.\n"), &registry(), false);
    assert!(html.contains("<h1>Title</h1>"), "got {html}");
    assert!(html.contains("<em>text</em>"));
}

#[test]
fn math_renders_to_svg() {
    let html = page(&md("$$\n\\frac{a}{b}\n$$\n"), &registry(), false);
    let svg = parse_svg(body(&html));
    assert_eq!(svg.root_element().tag_name().name(), "svg");
}

#[test]
fn failed_render_shows_a_diagnostic_and_keeps_the_source() {
    let src = "```d2\nthis is the original source\n```\n";
    let html = page(&md(src), &RendererRegistry::new(), false);
    assert!(body(&html).contains("mt-error"));
    assert!(html.contains("this is the original source"));
    assert!(html.contains("no renderer registered"));
}

#[test]
fn escapes_html_in_diagnostics() {
    let out = diagnostic_html("test", "<script>alert(1)</script>", "<img onerror=x>");
    assert!(!out.contains("<script>"), "got {out}");
    assert!(out.contains("&lt;script&gt;"));
    assert!(out.contains("&lt;img onerror=x&gt;"));
}

#[test]
fn cjk_and_tables_survive() {
    let src = "# 标题\n\n| 列一 | 列二 |\n|---|---|\n| 值 | 值 |\n";
    let html = page(&md(src), &registry(), false);
    assert!(html.contains("标题"));
    assert!(html.contains("<table>"), "got {html}");
    assert!(
        html.contains(
            "th { background: var(--table-header-bg, rgba(127,127,127,.12)); color: var(--text-secondary, inherit); }"
        ),
        "Web table headers must consume the same secondary foreground token as Native"
    );
}

#[test]
fn the_color_scheme_and_palette_follow_the_app_mode() {
    let doc = md("# x\n");
    for (dark, scheme, background, foreground) in [
        (false, "light", "#ffffff", "#24292f"),
        (true, "dark", "#0d1117", "#e6edf3"),
    ] {
        let html = page(&doc, &registry(), dark);
        assert!(html.contains(&format!("color-scheme: {scheme};")));
        assert!(!html.contains("color-scheme: light dark"));
        assert!(html.contains(&format!("--bg-color: {background};")));
        assert!(html.contains(&format!("--text-color: {foreground};")));
        assert!(html.contains("var(--bg-color"));
        assert!(html.contains("var(--text-color"));
        assert!(html.contains("default-src 'none'"));
    }
}

#[test]
fn failed_diagram_titles_use_theme_danger_with_aa_contrast() {
    let doc = md("```mermaid\nnot a diagram\n```\n");
    for dark in [false, true] {
        let html = page(&doc, &registry(), dark);
        assert!(body(&html).contains("class=\"mt-error-title\""));
        let danger = css_rule_color(&html, ".mt-error-title", "color");
        let background = css_color(&html, "--bg-color");
        let contrast = contrast_ratio(danger, background);
        assert!(contrast >= 4.5, "theme danger contrast was {contrast:.2}:1");
        let token = if dark {
            crate::ui::tokens::DARK.danger
        } else {
            crate::ui::tokens::LIGHT.danger
        };
        assert_eq!(danger, token);
    }
}

#[test]
fn block_order_is_preserved_around_diagrams() {
    let src = "First.\n\n$$\nx\n$$\n\nLast.\n";
    let html = page(&md(src), &registry(), false);
    let body = body(&html);
    let first = body.find("First.").expect("first paragraph");
    let math = body.find("mt-render").expect("rendered math");
    let last = body.find("Last.").expect("last paragraph");
    assert!(
        first < math && math < last,
        "blocks out of order in:\n{body}"
    );
}

#[test]
fn the_host_carries_exactly_one_frame_and_the_frame_relay() {
    let author = r#"<script>const text = '"</iframe>&lt;&quot;';</script>"#;
    let doc = Document::with_type(DocType::Html, author.into());
    let host = build_html(&doc, &registry(), false);
    let dom = parse(&host);
    let frame = only(&dom, "iframe");
    assert_eq!(
        attribute(&frame, "sandbox").as_deref(),
        Some("allow-scripts")
    );
    assert_eq!(
        elements(&dom.document, "script").len(),
        1,
        "the host page runs only the relay"
    );
    let policy = first_element_child(&only(&dom, "head"));
    assert!(
        is_csp_meta(&policy),
        "the host policy is the head's first element"
    );
    assert_eq!(
        attribute(&policy, "content").as_deref(),
        Some(HOST_POLICY_CONTENT),
        "the host carries exactly the frame policy"
    );
    assert_eq!(
        dom.quirks_mode,
        QuirksMode::NoQuirks,
        "the host page is standards mode"
    );
    let order = element_order(&dom.document);
    let frame_at = order
        .iter()
        .position(|name| name == "iframe")
        .expect("the frame");
    let script_at = order
        .iter()
        .position(|name| name == "script")
        .expect("the relay");
    assert!(
        frame_at < script_at,
        "the host runs no script before the frame"
    );
    assert!(
        host.contains(r#"<script>const text = '&quot;</iframe>&amp;lt;&amp;quot;';</script>"#),
        "{host}"
    );
    assert!(
        host.ends_with(&format!("{HOST_RELAY}</body></html>")),
        "the relay is the host's last script"
    );
    let document = frame_document(&host);
    assert_eq!(
        document,
        format!("<!doctype html>{DOCUMENT_POLICY}{FRAME_PRELUDE}{author}")
    );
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
fn the_frame_prelude_cancels_navigation_and_forwards_only_openable_links() {
    let document = page(&md("[link](https://example.com/)\n"), &registry(), false);
    assert!(
        document.contains(r#"if (!link) return null;"#),
        "{document}"
    );
    assert!(document.contains(r#"event.preventDefault();"#));
    assert!(document.contains(
        r#"return scheme && ["http", "https", "mailto"].includes(scheme[1].toLowerCase()) ? href : null;"#
    ));
    assert!(document.contains(r#"if (url !== null) parent.postMessage(url, "*");"#));
    assert!(
        document.contains(r#"addEventListener("submit", event => event.preventDefault(), true)"#)
    );
}

#[test]
fn the_host_relays_only_strings_sent_by_the_document_frame() {
    let host = build_html(&md("# x\n"), &registry(), false);
    let dom = parse(&host);
    assert_eq!(
        elements(&dom.document, "script").len(),
        1,
        "the host page must run only the relay"
    );

    let (_, relay) = host.split_once("\"></iframe>").unwrap();
    assert!(relay.starts_with(HOST_RELAY), "{relay}");
    assert!(relay.contains(r#"const frame = document.querySelector("iframe");"#));
    let guard =
        r#"if (event.source !== frame.contentWindow || typeof event.data !== "string") return;"#;
    let guard_at = relay.find(guard).expect("relay checks source and type");
    let forward_at = relay
        .find(r#"window.nsh.postMessage(event.data)"#)
        .expect("relay forwards to the bridge");
    assert!(guard_at < forward_at, "{relay}");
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

#[test]
fn rejects_host_pages_over_the_windows_string_load_limit() {
    let registry = registry();
    let build = |text| {
        let doc = Document::with_type(DocType::Html, text);
        build_html(&doc, &registry, false)
    };
    let prefix = "<p>&\"";
    let suffix = "\u{1f642}</p>";
    let overhead = build(format!("{prefix}{suffix}")).encode_utf16().count();
    let capacity = 1024 * 1024 - overhead;
    for size in [capacity - 1, capacity] {
        let host = build(format!("{prefix}{}{suffix}", "a".repeat(size)));
        assert_eq!(host.encode_utf16().count(), overhead + size);
        assert!(host.contains("srcdoc=\""));
    }
    let above = build(format!("{prefix}{}{suffix}", "a".repeat(capacity + 1)));
    assert!(above.contains("This preview is too large to display."));
    assert!(!above.contains("<iframe"));
}

#[test]
fn checks_host_size_after_making_document_links_inert() {
    let registry = registry();
    let build = |source| {
        build_html(
            &Document::with_type(DocType::Html, source),
            &registry,
            false,
        )
    };
    let hint = r#"<link rel="preload" href="fixture.css" as="style">"#;
    let inert = r#"<template data-mt-link rel="preload" href="fixture.css" as="style"></template>"#;
    let overhead = build(format!("<p>{inert}</p>")).encode_utf16().count();
    let text = "a".repeat(MAX_HOST_UTF16_UNITS - overhead);
    let exact = build(format!("<p>{hint}{text}</p>"));
    assert!(exact.contains("srcdoc=\""));
    assert_eq!(exact.encode_utf16().count(), MAX_HOST_UTF16_UNITS);
    assert_eq!(exact, build(format!("<p>{inert}{text}</p>")));
    let above = build(format!("<p>{hint}{text}a</p>"));
    assert!(above.contains("This preview is too large to display."));
}

#[test]
fn diagram_and_math_use_the_registry_inside_the_frame() {
    let doc = md("```d2\na -> b\n```\n\n$$\nx^2\n$$\n");
    let page = page(&doc, &registry(), true);
    let body = body(&page);
    let diagram = body
        .find("<figure class=\"mt-render mt-d2\">")
        .expect("diagram");
    let math = body
        .find("<figure class=\"mt-render mt-math\">")
        .expect("math");
    assert!(diagram < math, "blocks out of order: {body}");
    for (name, region) in [("diagram", &body[diagram..math]), ("math", &body[math..])] {
        let svg = parse_svg(region);
        assert_eq!(svg.root_element().tag_name().name(), "svg", "{name}");
    }
}
