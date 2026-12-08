use super::*;
use crate::web::sanitize::neutralize_document_links;

#[test]
fn html_preserves_doctype_variants_and_inserts_csp_into_attributed_heads() {
    let doctypes = [
        "<!DOCTYPE html>",
        "<!DOCTYPE  html>",
        "<!DoCtYpE\tHTML>",
        "<!doctype\nhtml>",
        "<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.01//EN\">",
        "<!doctype html PUBLIC  \"-//W3C//DTD HTML 4.01//EN\"  \"http://www.w3.org/TR/html4/strict.dtd\">",
        "<!DOCTYPE html SYSTEM \"about:legacy-compat\">",
    ];
    let heads = [
        "<head id=\"author\" data-mode='one' style='color: red'>",
        "<HEAD lang=en data-label=\"the head\">",
        r#"<head id=a onclick="x()">"#,
        "<head onload='run()'>",
        "<head onclick=x() data-path=a/b hidden>",
        r#"<head onclick='x("a>b")' data-label=">">"#,
    ];
    let author = "<title>Author</title><script>run()</script>";

    for doctype in doctypes {
        for head in heads {
            let html = r#"<html lang=en class='page' style="color: red" onclick="run()">"#;
            let source = format!("{doctype}{html}{head}{author}</head></html>");
            let doc = Document::with_type(DocType::Html, source);
            let expected = format!(
                "{doctype}{html}{head}{DOCUMENT_POLICY}{FRAME_PRELUDE}{author}</head></html>"
            );
            assert_eq!(
                page(&doc, &registry(), false),
                expected,
                "doctype: {doctype}, head: {head}"
            );
        }
    }
}

#[test]
fn html_trivia_accepts_legal_comments_before_doctype_html_and_head() {
    let registry = registry();
    let head = r#"<head id="author" data-mode='one'>"#;
    let author = "<title>Author</title></head>";
    let policy = format!("{DOCUMENT_POLICY}{FRAME_PRELUDE}");

    let mut failures = Vec::new();
    for comment in ["<!---->", "<!-- -- -->"] {
        for (placement, source, expected) in [
            (
                "before doctype",
                format!("{comment}<!doctype html><html>{head}{author}"),
                format!("{comment}<!doctype html><html>{head}{policy}{author}"),
            ),
            (
                "before html",
                format!("<!doctype html>{comment}<html>{head}{author}"),
                format!("<!doctype html>{comment}<html>{head}{policy}{author}"),
            ),
            (
                "before head",
                format!("<!doctype html><html>{comment}{head}{author}"),
                format!("<!doctype html><html>{comment}{head}{policy}{author}"),
            ),
        ] {
            let doc = Document::with_type(DocType::Html, source);
            let actual = page(&doc, &registry, false);
            if actual != expected {
                failures.push(format!("{placement} with {comment:?}: got {actual:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "head was not preserved: {failures:#?}");
}

#[test]
fn document_link_templates_keep_head_and_body_siblings() {
    let source = concat!(
        "<!doctype html><html><head><link rel=stylesheet data-label='a>b'>",
        "<title>Preview</title></head><body><main>Body</main>",
        "<link rel=stylesheet data-label=\"c>d\" /></body></html>",
    );
    let html = page(
        &Document::with_type(DocType::Html, source.into()),
        &registry(),
        false,
    );
    assert!(
        html.ends_with(concat!(
            "<template data-mt-link rel=stylesheet data-label='a>b'></template>",
            "<title>Preview</title></head><body><main>Body</main>",
            "<template data-mt-link rel=stylesheet data-label=\"c>d\" ></template></body></html>",
        )),
        "{html}"
    );
    assert_eq!(
        neutralize_document_links("<link rel=stylesheet data-label='a>b"),
        "<template data-mt-link rel=stylesheet data-label='a>b'></template>"
    );
}

#[test]
fn document_links_are_made_inert_in_every_context() {
    let source = concat!(
        "<link rel=preconnect><LINK rel=dns-prefetch><link/rel=preload>",
        "<svg><title><link rel=preload></title></svg>",
        "<linker><link-data><link\u{e9}>",
    );
    let expected = concat!(
        "<template data-mt-link rel=preconnect></template>",
        "<template data-mt-link rel=dns-prefetch></template>",
        "<template data-mt-link/rel=preload></template>",
        "<svg><title><template data-mt-link rel=preload></template></title></svg>",
        "<linker><link-data><link\u{e9}>",
    );
    let html = page(
        &Document::with_type(DocType::Html, source.into()),
        &registry(),
        false,
    );
    assert!(html.ends_with(expected), "{html}");
}

#[test]
fn document_link_with_many_attributes_is_made_inert() {
    use std::fmt::Write as _;

    let mut attributes = String::new();
    for index in 0..50_000 {
        write!(attributes, " a{index}").unwrap();
    }
    let source = format!("<link rel=preload{attributes}>");
    let started = std::time::Instant::now();
    let html = page(
        &Document::with_type(DocType::Html, source),
        &registry(),
        false,
    );
    let elapsed = started.elapsed();
    assert!(html.ends_with(&format!(
        "<template data-mt-link rel=preload{attributes}></template>"
    )));
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "50,000 attributes took {elapsed:?}"
    );
}

#[test]
fn makes_document_links_inert_without_editing_other_markup() {
    let cases = [
        (
            "<LiNk ReL=PrEcOnNeCt href='about:blank'>",
            "<template data-mt-link ReL=PrEcOnNeCt href='about:blank'></template>",
        ),
        (
            "<link href='about:blank' rel='alternate\tDNS-prefetch'>",
            "<template data-mt-link href='about:blank' rel='alternate\tDNS-prefetch'></template>",
        ),
        (
            "<link disabled rel=prefetch href='about:blank'>",
            "<template data-mt-link disabled rel=prefetch href='about:blank'></template>",
        ),
        (
            "<link rel='preload' href='about:blank' />",
            "<template data-mt-link rel='preload' href='about:blank' ></template>",
        ),
        (
            "<link href='about:blank' rel=modulepreload>",
            "<template data-mt-link href='about:blank' rel=modulepreload></template>",
        ),
        (
            "<link rel=prerender>",
            "<template data-mt-link rel=prerender></template>",
        ),
        (
            "<link rel=preload data-label='<link rel=preload>'><link rel=prefetch>",
            concat!(
                "<template data-mt-link rel=preload data-label='&lt;link rel=preload>'></template>",
                "<template data-mt-link rel=prefetch></template>",
            ),
        ),
        (
            "<link rel=stylesheet href='theme.css'>",
            "<template data-mt-link rel=stylesheet href='theme.css'></template>",
        ),
        ("<!-- <link rel=preload> -->", "<!-- <link rel=preload> -->"),
    ];
    let registry = registry();
    let mut failures = Vec::new();
    for kind in [DocType::Html, DocType::Markdown] {
        for (markup, expected) in cases {
            let doc = Document::with_type(kind, format!("<div>{markup}end</div>"));
            let rendered = page(&doc, &registry, false);
            if !rendered.contains(&format!("<div>{expected}end</div>")) {
                failures.push((kind, markup));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn preserves_links_in_raw_text_and_resumes_after_the_end_tag() {
    let source = concat!(
        "<script>const tag = /<link>/;</SCRIPT ignored=\">\">",
        "<style>p::before{content:'<link rel=preload>'}</style>",
        "<textarea><link rel=preload></textarea>",
        "<title><link></title><xmp><link></xmp><iframe><link></iframe>",
        "<noembed><link></noembed><noframes><link></noframes>",
        "<noscript><link></noscript><!-- <link><script> -->",
        "<script>const tag = /<link>/;</script ><link rel=preload>",
        "<plaintext><link></plaintext><link>",
    );
    assert_eq!(
        neutralize_document_links(source),
        source.replace(
            "</script ><link rel=preload>",
            "</script ><template data-mt-link rel=preload></template>"
        )
    );
}

#[test]
fn deeply_nested_markup_neutralizes_links_within_a_bounded_time() {
    let opening = "<div>".repeat(50_000);
    let closing = "</div>".repeat(50_000);
    let source = format!("{opening}<link rel=preload>{closing}");
    let started = std::time::Instant::now();
    let filtered = neutralize_document_links(&source);
    let elapsed = started.elapsed();

    assert_eq!(
        filtered,
        format!("{opening}<template data-mt-link rel=preload></template>{closing}")
    );
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "filter took {elapsed:?} for {} UTF-16 units",
        source.encode_utf16().count()
    );
}

#[test]
fn misnested_tables_near_the_host_limit_neutralize_links_within_a_bounded_time() {
    let trailing = "</table><link rel=preload>";
    let target_len = MAX_HOST_UTF16_UNITS - 1;
    let mut source = String::with_capacity(target_len);
    source.push_str("<table>");
    while source.len() + "<p></p>".len() + trailing.len() <= target_len {
        source.push_str("<p></p>");
    }
    let fill = target_len - source.len() - trailing.len();
    source.push_str(&"x".repeat(fill));
    source.push_str(trailing);
    assert_eq!(source.len(), target_len);

    let started = std::time::Instant::now();
    let filtered = neutralize_document_links(&source);
    let elapsed = started.elapsed();

    assert_eq!(
        filtered.strip_suffix("<template data-mt-link rel=preload></template>"),
        source.strip_suffix("<link rel=preload>")
    );
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "filter took {elapsed:?} for {} UTF-16 units",
        source.encode_utf16().count()
    );
}

#[test]
fn foreign_object_keeps_script_raw_text_and_neutralizes_real_links() {
    let script = "<script>const tag = /<link>/;</script>";
    let source = format!(
        "<svg><foreignObject>{script}</foreignObject></svg>\
         <svg><foreignObject><link rel=preload></foreignObject></svg>\
         <svg><foreignObject></foreignObject><script>const b = /<link>/;</script></svg>"
    );
    let filtered = neutralize_document_links(&source);
    assert!(
        filtered.contains(script),
        "foreignObject script changed: {filtered}"
    );
    assert!(
        filtered.contains(
            "<svg><foreignObject><template data-mt-link rel=preload></template></foreignObject></svg>"
        ),
        "foreignObject link survived: {filtered}"
    );
    assert!(
        filtered.contains(
            "<svg><foreignObject></foreignObject><script>const b = /<template data-mt-link></template>/;</script></svg>"
        ),
        "SVG content after foreignObject was not scanned: {filtered}"
    );

    let document = page(
        &Document::with_type(DocType::Html, source),
        &registry(),
        false,
    );
    assert!(
        document.contains(script),
        "page changed the script: {document}"
    );
    assert!(!document.contains("<link rel=preload>"), "{document}");
}

#[test]
fn nested_foreign_object_keeps_the_html_context_for_its_script() {
    let source = "<svg><foreignObject><foreignObject></foreignObject>\
                  <script>const tag = /<link>/;</script></foreignObject></svg>";
    assert_eq!(neutralize_document_links(source).as_ref(), source);
}

#[test]
fn html_inserts_csp_at_the_start_of_the_real_or_implied_head() {
    let registry = registry();
    let author = r#"<link rel="stylesheet" href="relative.css"><script>run()</script>"#;
    let inert = r#"<template data-mt-link rel="stylesheet" href="relative.css"></template><script>run()</script>"#;
    let policy = format!("{DOCUMENT_POLICY}{FRAME_PRELUDE}");
    for (prefix, expected_prefix) in [
        ("<!doctype html><html><head>", "<!doctype html><html><head>"),
        (
            "<!DOCTYPE HTML><HTML lang=en><HEAD data-x='>'>",
            "<!DOCTYPE HTML><HTML lang=en><HEAD data-x='>'>",
        ),
        (
            "<!-- <head> --><head>",
            "<!doctype html><!-- <head> --><head>",
        ),
        (
            "<html style=\"background:url(relative.png)\"><head>",
            "<!doctype html><html style=\"background:url(relative.png)\"><head>",
        ),
        ("<!DOCTYPE HTML><html>", "<!DOCTYPE HTML><html>"),
        ("\u{feff}<head>", "<!doctype html><head>"),
        ("", "<!doctype html>"),
    ] {
        let doc = Document::with_type(DocType::Html, format!("{prefix}{author}"));
        assert_eq!(
            page(&doc, &registry, true),
            format!("{expected_prefix}{policy}{inert}")
        );
    }
    for unsafe_prefix in [
        "<head data-x='",
        "<head",
        "<!--><script>early()</script>--><head>",
        "<!-- --!><script>early()</script>--><head>",
        "<!doctype x \"><script>early()</script>\"><head>",
        "<!DOCTYPE html PUBLIC \"><script>early()</script>\"><head>",
        "<!DOCTYPE html SYSTEM \"><script>early()</script>\"><head>",
    ] {
        let doc = Document::with_type(DocType::Html, format!("{unsafe_prefix}{author}"));
        assert_eq!(
            page(&doc, &registry, false),
            format!("<!doctype html>{policy}{unsafe_prefix}{inert}")
        );
    }
}

#[test]
fn html_keeps_author_shell_styles_and_additional_policy() {
    let before = "<!doctype html><html><head>";
    let author = r#"<meta http-equiv="Content-Security-Policy" content="script-src 'none'"><style>p{color:red}</style></head><body><p>Hi</p></body></html>"#;
    let doc = Document::with_type(DocType::Html, format!("{before}{author}"));
    assert_eq!(
        page(&doc, &registry(), true),
        format!("{before}{DOCUMENT_POLICY}{FRAME_PRELUDE}{author}")
    );
}
