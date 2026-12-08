use super::*;
use crate::web::render::diagnostic_html_for_test as diagnostic_html;
use crate::web::scripts::{collect_mdx_scripts, render_markdown_scripts, test_hooks};

#[test]
fn markdown_inline_script_keeps_its_raw_text() {
    let source = r#"A paragraph with <script>document.body.dataset.x="1"</script> and MTMARKDOWNRAWSCRIP&#84;0END."#;
    let html = page(&md(source), &registry(), false);
    let script = r#"<script>document.body.dataset.x="1"</script>"#;

    assert!(
        html.contains(&format!(
            "<p>A paragraph with {script} and MTMARKDOWNRAWSCRIPT0END.</p>"
        )),
        "inline script was changed during Markdown compilation: {html}"
    );
    assert_eq!(html.matches(script).count(), 1, "{html}");
}

#[test]
fn markdown_inline_scripts_drop_blockquote_and_list_container_prefixes() {
    let expected = "<script>\nvoid 0;\n</script>";
    let mut failures = Vec::new();
    for source in [
        "> Note <script>\n> void 0;\n> </script>",
        "- Note <script>\n  void 0;\n  </script>",
    ] {
        let html = page(&md(source), &registry(), false);
        let count = html.matches(expected).count();
        if count != 1 {
            failures.push((source, count));
        }
    }
    assert!(
        failures.is_empty(),
        "script restoration failed: {failures:?}"
    );
}

#[test]
fn markdown_inline_script_in_a_later_nested_list_paragraph_keeps_its_text() {
    let source = "- outer\n  - inner\n\n    Note <script>\n    void 0;\n    </script>";
    let html = page(&md(source), &registry(), false);
    assert!(body(&html).contains("<p>Note <script>\nvoid 0;\n</script></p>"));
}

#[test]
fn mdx_inline_script_in_a_blockquote_keeps_its_text() {
    let source = "> Note <script>\n> void 0;</script>";
    let doc = Document::with_type(DocType::Mdx, source.into());
    let html = page(&doc, &registry(), false);
    assert!(body(&html).contains("<p>Note <script>\nvoid 0;</script></p>"));
}

#[test]
fn markdown_heading_and_table_scripts_keep_their_raw_text() {
    let script = r#"<script>document.body.dataset.x="A & B"</script>"#;
    let registry = registry();
    let heading = page(&md(&format!("# Title {script}")), &registry, false);
    assert!(body(&heading).contains(&format!("<h1>Title {script}</h1>")));
    let table = page(
        &md(&format!("| Column |\n| --- |\n| {script} |")),
        &registry,
        false,
    );
    assert!(body(&table).contains(&format!("<td>{script}</td>")));
}

#[test]
fn markdown_multiline_script_in_setext_heading_keeps_its_text() {
    let expected = "<h1>Title <script>\nvoid 0;</script></h1>";
    let registry = registry();
    for source in [
        "Title <script>\nvoid 0;</script>\n=====",
        "- Title <script>\n  void 0;</script>\n  =====",
    ] {
        let html = page(&md(source), &registry, false);
        assert!(body(&html).contains(expected), "{source}\n{}", body(&html));
    }
}

#[test]
fn mdx_nested_flow_scripts_survive_rendering() {
    let script = "<script>\nvoid 0;\n</script>";
    let registry = registry();
    let failures: Vec<_> = [
        ("> <script>\n> void 0;\n> </script>", script),
        ("- <script>\n  void 0;\n  </script>", script),
        (
            "<Widget>\n  <script>\n  void 0;\n  </script>\n</Widget>",
            "<script>\n  void 0;\n  </script>",
        ),
        (
            "<Widget>\n    <script>\n    void 0;\n    </script>\n</Widget>",
            "<script>\n    void 0;\n    </script>",
        ),
    ]
    .into_iter()
    .filter(|&(source, expected)| {
        let doc = Document::with_type(DocType::Mdx, source.into());
        let html = page(&doc, &registry, false);
        body(&html).matches(expected).count() != 1
    })
    .collect();
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn mdx_script_elements_keep_their_raw_text() {
    let script = r#"<script>document.body.dataset.x="A & B"</script>"#;
    let registry = registry();
    let doc = Document::with_type(DocType::Mdx, script.into());
    assert!(body(&page(&doc, &registry, false)).contains(script));
    let doc = Document::with_type(DocType::Mdx, format!("# Title {script}"));
    assert!(body(&page(&doc, &registry, false)).contains(&format!("<h1>Title {script}</h1>")));
    let flow = "<script>\ndocument.body.dataset.x=\"A & B\"\n</script>";
    let doc = Document::with_type(DocType::Mdx, flow.into());
    assert_eq!(body(&page(&doc, &registry, false)), flow);
}

#[test]
fn mdx_inline_script_after_code_span_is_not_merged_into_a_delimiter() {
    let script = r#"<script>document.body.dataset.x="ran"</script>"#;
    let doc = Document::with_type(DocType::Mdx, format!("`code`{script}"));
    let rendered_page = page(&doc, &registry(), false);
    let rendered = body(&rendered_page);

    assert_eq!(
        rendered.trim_end(),
        format!("<p><code>code</code>{script}</p>")
    );
}

#[test]
fn mdx_inline_script_preserves_adjacent_emphasis_and_appears_once() {
    let script = "<script>void 0</script>";
    let doc = Document::with_type(DocType::Mdx, format!("_label_{script}"));
    let rendered_page = page(&doc, &registry(), false);
    assert_eq!(
        body(&rendered_page).trim_end(),
        format!("<p><em>label</em>{script}</p>")
    );
}

#[test]
fn mdx_inline_script_does_not_activate_other_inline_jsx() {
    let script = "<script>void 0</script>";
    let doc = Document::with_type(
        DocType::Mdx,
        format!("before <link rel=\"stylesheet\" /> <Widget>label</Widget> {script}"),
    );
    let rendered_page = page(&doc, &registry(), false);
    assert_eq!(
        body(&rendered_page).trim_end(),
        format!("<p>before  label {script}</p>")
    );
}

#[test]
fn markdown_html_blocks_keep_all_scripts_in_order() {
    let consecutive = "<script>void 0;</script><script>void 1;</script>";
    let three = "<script>void 0;</script><script>void 1;</script><SCRIPT>void 2;</SCRIPT>";
    let separated = "<script>void 0;</script><em>kept</em><script>void 1;</script>";
    for (source, expected) in [
        (consecutive, consecutive),
        (three, three),
        (separated, separated),
        (
            "> <script>\r\n> void 0;\r\n> </script><em>kept</em><script>void 1;</script>",
            "<script>\r\nvoid 0;\r\n</script><em>kept</em><script>void 1;</script>",
        ),
    ] {
        let html = page(&md(source), &registry(), false);
        assert!(body(&html).contains(expected), "{:?}", body(&html));
    }
}

#[test]
fn markdown_indented_script_in_type_one_block_keeps_later_blocks() {
    let source = "<script>void 0;</script >\n    <script>void 1;</script>\n\n# After";
    let html = page(&md(source), &registry(), false);
    let rendered = body(&html);
    assert!(rendered.contains("<h1>After</h1>"), "{rendered}");
    for script in ["<script>void 0;</script >", "<script>void 1;</script>"] {
        assert!(rendered.contains(script), "{rendered}");
    }
}

#[test]
fn markdown_script_in_lazy_blockquote_continuation_keeps_later_blocks() {
    let source =
        "> Note <script>\n> const value = \"&quot;\";\nvoid value;\n> </script>\n\n# After";
    let html = page(&md(source), &registry(), false);
    let rendered = body(&html);
    assert!(rendered.contains("<h1>After</h1>"), "{rendered}");
    assert!(
        rendered.contains("<script>\nconst value = \"&quot;\";\nvoid value;\n</script>"),
        "{rendered}"
    );
}

#[test]
fn markdown_flow_scripts_accept_html_end_tag_syntax() {
    let space = "<script>void 0;</script >";
    let tab = "<script>void 1;</SCRIPT\t>";
    let attributes = "<script>void 2;</script ignored=\">\">";
    for scripts in [vec![space], vec![tab], vec![space, tab, attributes]] {
        let source = scripts.concat();
        let extracted: Vec<_> =
            collect_mdx_scripts(&source, &markdown::ParseOptions::default()).collect();
        assert_eq!(extracted, scripts);
    }
}

#[test]
fn mdx_script_marker_cannot_be_forged_with_character_references() {
    let script = r#"<script>document.body.dataset.x="ran"</script>"#;
    let source = format!("`code`{script} and MTMARKDOWNRAWSCRIP&#84;0END.");
    let doc = Document::with_type(DocType::Mdx, source);
    let html = page(&doc, &registry(), false);
    let rendered = body(&html);

    assert_eq!(rendered.matches(script).count(), 1, "{rendered}");
    assert!(
        rendered.contains("and MTMARKDOWNRAWSCRIPT0END."),
        "{rendered}"
    );
}

#[test]
fn missing_inline_script_marker_leaves_the_other_script_and_content() {
    let source =
        "before <script>void 0;</script> between <script>void 1;</script> after\n\n# After";
    let mut options = markdown::Options::gfm();
    options.compile.allow_dangerous_html = true;
    let mut calls = 0;
    let rendered = render_markdown_scripts(source, &mut options, |source, options| {
        let mut html = markdown::to_html_with_options(source, options).unwrap();
        calls += 1;
        if calls == 1 {
            let start = html.rfind("<!--mt-script:").unwrap();
            html.replace_range(start..start + 1, "&lt;");
        }
        Ok(html)
    })
    .unwrap();
    assert_eq!(calls, 2);
    assert_eq!(
        rendered,
        "<p>before <script>void 0;</script> between &lt;script>void 1;&lt;/script> after</p>\n<h1>After</h1>"
    );
}

#[test]
fn inline_script_restoration_rejects_missing_or_duplicate_markers() {
    let marker = "<!--mt-script:0123456789abcdef0123456789abcdef:0-->".to_string();
    let script = "<script>author()</script>";

    assert_eq!(
        test_hooks::restore_prepared(
            String::new(),
            test_hooks::inline_placeholders(vec![(marker.clone(), script)]),
        ),
        Err(vec![true])
    );
    assert_eq!(
        test_hooks::restore_prepared(
            format!("{marker}{marker}"),
            test_hooks::inline_placeholders(vec![(marker, script)]),
        ),
        Err(vec![true])
    );
}

#[test]
fn inline_script_restoration_leaves_an_unclaimed_marker_inert() {
    let prefix = "<!--mt-script:0123456789abcdef0123456789abcdef";
    assert_eq!(
        test_hooks::restore_prepared(
            format!("{prefix}:0-->{prefix}:1-->"),
            test_hooks::inline_placeholders(vec![(
                format!("{prefix}:0-->"),
                "<script>void 0</script>",
            )]),
        ),
        Ok(format!("<script>void 0</script>{prefix}:1-->"))
    );
}

#[test]
fn inline_script_restoration_near_the_host_limit_is_bounded() {
    let prefix = "<!--mt-script:0123456789abcdef0123456789abcdef";
    let mut html = String::new();
    let mut scripts = Vec::new();
    let script = "<script>void 0</script>";
    for id in 0.. {
        let marker = format!("{prefix}:{id}-->");
        if html.len() + marker.len() >= MAX_HOST_UTF16_UNITS {
            break;
        }
        html.push_str(&marker);
        scripts.push((marker, script));
    }
    let expected = script.repeat(scripts.len());
    let placeholders = test_hooks::inline_placeholders(scripts);
    let started = std::time::Instant::now();
    let restored = test_hooks::restore_prepared(html, placeholders).unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_millis(500),
        "restoration took {elapsed:?}"
    );
    assert!(restored == expected, "restoration changed the scripts");
}

#[test]
fn inline_script_placeholder_generation_on_one_long_line_is_bounded() {
    let script = "<script>void 0</script>";
    let source = script.repeat(100_000);
    let ranges = test_hooks::repeated_inline_ranges(&source, script);
    let started = std::time::Instant::now();
    std::hint::black_box(test_hooks::protect_prepared(&source, &ranges, true).unwrap());
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_millis(500),
        "placeholder generation took {elapsed:?}"
    );
}

#[test]
fn multiline_scripts_in_a_list_with_a_long_first_line_are_bounded() {
    let script = "<script>\nvoid 0;\n</script>";
    let count = 10_000;
    let source = format!(
        "- {}\n\n{}",
        "a".repeat(300_000),
        "  Note <script>\n  void 0;\n  </script>\n\n".repeat(count)
    );
    let ast = markdown::to_mdast(&source, &markdown::ParseOptions::default()).unwrap();
    let started = std::time::Instant::now();
    let scripts = test_hooks::collect_ast_script_texts(&ast, &source);
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_millis(500),
        "{elapsed:?}"
    );
    assert!(
        scripts.len() == count && scripts.iter().all(|text| text == script),
        "list scripts were lost or changed"
    );
}

#[test]
fn flow_placeholders_keep_a_type_one_blocks_other_html() {
    let source = concat!(
        "<script>void 0;</script >\n",
        "    <div>Keep me</div>\n",
        "<script>void 1;</script>\n",
        "\n# After\n",
    );
    let html = page(&md(source), &registry(), false);
    let rendered = body(&html);
    assert!(
        rendered.contains(
            "<script>void 0;</script >\n    <div>Keep me</div>\n<script>void 1;</script>"
        ),
        "{rendered}"
    );
    assert!(rendered.contains("<h1>After</h1>"), "{rendered}");
    assert!(
        !rendered.contains("&lt;div&gt;Keep me&lt;/div&gt;"),
        "{rendered}"
    );
}

#[test]
fn examples_inside_flow_raw_text_stay_examples() {
    let example = "<script>void 1;</script>";
    let mut failures = Vec::new();
    for name in [
        "textarea", "title", "xmp", "noscript", "style", "iframe", "noembed", "noframes",
    ] {
        let source = format!("<script>void 0;</script><{name}>{example}</{name}>");
        let html = page(&md(&source), &registry(), false);
        let rendered = body(&html);
        if !rendered.contains("<script>void 0;</script>") || rendered.contains(example) {
            failures.push((name, rendered.to_string()));
        }
    }
    let commented = concat!(
        "<script>void 0;</script >\n",
        "<!-- <script>void 1;</script> -->\n",
        "\n# After\n",
    );
    let html = page(&md(commented), &registry(), false);
    let rendered = body(&html);
    if rendered.contains("<script>void 1;</script>") {
        failures.push(("comment", rendered.to_string()));
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn examples_inside_inline_raw_text_stay_examples() {
    let source = "A <textarea><script>void 1;</script></textarea> B\n";
    let html = page(&md(source), &registry(), false);
    let rendered = body(&html);
    assert!(!rendered.contains("<script>void 1;</script>"), "{rendered}");
    assert!(rendered.contains("&lt;textarea>"), "{rendered}");
}

#[test]
fn plaintext_keeps_the_rest_of_the_inline_context_inert() {
    let source = "A <plaintext><script>document.x=1</script></plaintext> \
                  <script>document.y=2</script> B";
    let html = page(&md(source), &registry(), false);
    let rendered = body(&html);
    assert!(!rendered.contains("<script>"), "{rendered}");
    assert!(
        rendered.contains("&lt;script>document.x=1&lt;/script>"),
        "{rendered}"
    );
    assert!(
        rendered.contains("&lt;script>document.y=2&lt;/script>"),
        "{rendered}"
    );
}

#[test]
fn flow_scripts_stay_inert_while_raw_text_from_an_earlier_block_stays_open() {
    let script = "<script>void 0;</script>";
    let mut failures = Vec::new();
    for opener in [
        "<textarea>",
        "<title>",
        "<xmp>",
        "<noscript>",
        "<style>",
        "<iframe>",
        "<noembed>",
        "<noframes>",
        "<plaintext>",
    ] {
        let source = format!("A {opener}\n\n{script}\n");
        let html = page(&md(&source), &registry(), false);
        let rendered = body(&html);
        if rendered.contains(script) || !rendered.contains("&lt;script>void 0;&lt;/script>") {
            failures.push((opener, rendered.to_string()));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn flow_scripts_stay_inert_while_a_comment_from_an_earlier_block_stays_open() {
    let script = "<script>void 0;</script>";
    let source = format!("A <!--\n\n{script} -->\n");
    let html = page(&md(&source), &registry(), false);
    let rendered = body(&html);
    assert!(!rendered.contains(script), "{rendered}");
    assert!(
        rendered.contains("&lt;script>void 0;&lt;/script>"),
        "{rendered}"
    );
}

#[test]
fn raw_text_scope_closed_in_a_later_block_keeps_scripts_running() {
    let script = "<script>void 1;</script>";
    for source in [
        format!("A <textarea>\n\nB </textarea> C\n\n{script}\n"),
        format!("<textarea>\n\nB </textarea> C\n\n{script}\n"),
        format!("A <!--\n\nB --> C\n\n{script}\n"),
    ] {
        let html = page(&md(&source), &registry(), false);
        assert!(body(&html).contains(script), "{source:?}: {html}");
    }
}

#[test]
fn unclosed_raw_text_scope_scanning_stays_linear() {
    let source = "<textarea>\n\n<script>void 0;</script>\n\n".repeat(10_000);
    let ast = markdown::to_mdast(&source, &markdown::ParseOptions::default()).unwrap();
    let started = std::time::Instant::now();
    let scripts = test_hooks::collect_ast_script_texts(&ast, &source);
    let elapsed = started.elapsed();
    assert!(
        scripts.is_empty(),
        "{} scripts were collected",
        scripts.len()
    );
    assert!(
        elapsed < std::time::Duration::from_millis(500),
        "{elapsed:?}"
    );
}

#[test]
fn raw_text_scope_closed_in_a_flow_script_block_restores_later_scripts() {
    let suppressed = "<script>void 0;</script>";
    let restored = "<script>evil()</script>";
    let source = format!("A <textarea>\n\n{suppressed} </textarea> {restored}\n");
    let html = page(&md(&source), &registry(), false);
    let rendered = body(&html);
    assert!(!rendered.contains(suppressed), "{rendered}");
    assert!(
        rendered.contains("&lt;script>void 0;&lt;/script>"),
        "{rendered}"
    );
    assert!(rendered.contains(restored), "{rendered}");
}

#[test]
fn raw_text_scope_closed_in_a_later_flow_block_restores_the_script_after_it() {
    let script = "<script>void 1;</script>";
    let source = format!("A <textarea>\n\n</textarea>\n{script}\n");
    let html = page(&md(&source), &registry(), false);
    let rendered = body(&html);
    assert!(rendered.contains(script), "{rendered}");
    assert!(!rendered.contains("&lt;script"), "{rendered}");
}

#[test]
fn flow_block_without_a_script_start_restores_the_script_after_other_html() {
    let script = "<script>void 1;</script>";
    let source = format!("<div>\n<!-- x -->\n{script}\n");
    let html = page(&md(&source), &registry(), false);
    let rendered = body(&html);
    assert!(rendered.contains("<div>"), "{rendered}");
    assert!(rendered.contains(script), "{rendered}");
}

#[test]
fn cross_block_raw_text_scope_scanning_stays_linear() {
    let script = "<script>void 0;</script>";
    let unit = format!("A <textarea>\n\nB </textarea> {script}\n\n");
    let count = 20_000;
    let source = unit.repeat(count);
    let ast = markdown::to_mdast(&source, &markdown::ParseOptions::default()).unwrap();
    let started = std::time::Instant::now();
    let scripts = test_hooks::collect_ast_script_texts(&ast, &source);
    let elapsed = started.elapsed();
    assert!(
        scripts.len() == count && scripts.iter().all(|text| text == script),
        "{} scripts were collected",
        scripts.len()
    );
    assert!(
        elapsed < std::time::Duration::from_millis(500),
        "{elapsed:?}"
    );
}

#[test]
fn inline_script_restoration_does_not_slice_outside_char_boundaries() {
    assert_eq!(
        test_hooks::restore_wrapped(
            "\u{1f600}<script><!--mt-script:ABCD:0--></script>".to_string(),
            "<!--mt-script:ABCD:0-->".to_string(),
            "<script>void 0</script>",
            "&lt;script>",
            "&lt;/script>",
        ),
        Err(vec![true])
    );
}

#[test]
fn unrecoverable_flow_script_stays_tag_filtered_and_the_rest_renders() {
    let source = concat!(
        "<script>void 0;</script >\n",
        "    <div>Keep me</div>\n",
        "<script>void 1;</script>\n",
        "\n# After\n",
    );
    let mut options = markdown::Options::gfm();
    options.compile.allow_dangerous_html = true;
    let mut calls = 0;
    let rendered = render_markdown_scripts(source, &mut options, |source, options| {
        let mut html = markdown::to_html_with_options(source, options).unwrap();
        calls += 1;
        if calls == 1 {
            let start = html.rfind("<!--mt-script:").unwrap();
            html.replace_range(start..start + 1, "&lt;");
        }
        Ok(html)
    })
    .unwrap();
    assert_eq!(calls, 2);
    assert!(rendered.contains("<script>void 0;</script >"), "{rendered}");
    assert!(!rendered.contains("<script>void 1;</script>"), "{rendered}");
    assert!(
        rendered.contains("&lt;script>void 1;&lt;/script>"),
        "{rendered}"
    );
    assert!(rendered.contains("<div>Keep me</div>"), "{rendered}");
    assert!(rendered.contains("<h1>After</h1>"), "{rendered}");
    assert!(!rendered.contains("mt-error"), "{rendered}");
}

#[test]
fn invalid_mdx_script_shows_one_diagnostic_without_running_authored_scripts() {
    let source = "Before\n\n<script>String(1<2)</script>\n\nAfter\n\n<script>later()</script>";
    let doc = Document::with_type(DocType::Mdx, source.into());
    let html = page(&doc, &registry(), false);
    let rendered = body(&html);
    let diagnostic = &doc.diagnostics()[0];
    assert_eq!(
        rendered.trim(),
        diagnostic_html("mdx rendering failed", &diagnostic.message, source)
    );
}

#[test]
fn markdown_filters_stray_raw_tags_before_later_blocks() {
    let script = "<ScRiPt>\nvoid 0;\n\nvoid 1;\n</sCrIpT>";
    let source = format!(
        "Intro <script>\n\n    </script>\n\n# After\n\n{script}<style>p{{display:none}}</style>"
    );
    let html = page(&md(&source), &registry(), false);
    let rendered = body(&html);
    assert!(rendered.contains("Intro &lt;script>"), "{rendered}");
    assert!(rendered.contains("<h1>After</h1>"), "{rendered}");
    assert!(
        rendered.contains(&format!("{script}&lt;style>")),
        "{rendered}"
    );
}

#[test]
fn markdown_script_spanning_paragraphs_follows_commonmark() {
    let source =
        "Before <script>\nvoid 0;\n\nvoid 1;\n</script>\n\nAfter\n\n<script>later()</script>";
    let html = page(&md(source), &registry(), false);
    assert_eq!(
        body(&html).trim(),
        "<p>Before &lt;script>\nvoid 0;</p>\n<p>void 1;\n&lt;/script></p>\n<p>After</p>\n<script>later()</script>"
    );
}
