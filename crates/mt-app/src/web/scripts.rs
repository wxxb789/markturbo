//! Markdown and MDX `<script>` range collection, nonce placeholder protection, and restoration.

use std::collections::HashMap;

use super::html_scan::{
    ScannedTag, comment_end_tail, html_raw_text_name, html_whitespace, is_html_end_tag,
    opening_tag_end, raw_text_end_tail, raw_text_name, scan_named_tag,
};

const FLOW_OPEN: &str = "<script>";
const FLOW_CLOSE: &str = "</script>";
const FLOW_CONTINUING_CLOSE: &str = "</script >";
const FLOW_OPEN_FILTERED: &str = "&lt;script>";
const FLOW_CLOSE_FILTERED: &str = "&lt;/script>";
const FLOW_CONTINUING_CLOSE_FILTERED: &str = "&lt;/script >";

struct ScriptPlaceholder<'a> {
    marker: String,
    script: &'a str,
    before: &'static str,
    after: &'static str,
}

type ScriptPlaceholders<'a> = Vec<ScriptPlaceholder<'a>>;

struct ScriptRange {
    start: usize,
    end: usize,
    script: String,
    flow: bool,
}

#[derive(Default)]
struct ScriptContext<'a> {
    inline_start: Option<usize>,
    list_opener: Option<(ListOpener<'a>, &'a ScriptContext<'a>)>,
}

#[derive(Clone, Copy)]
struct ListOpener<'a> {
    line_start: usize,
    prefix: &'a str,
    has_content: bool,
}

impl<'a> ListOpener<'a> {
    fn new(source: &'a str, item: &markdown::mdast::ListItem) -> Option<Self> {
        let position = item.position.as_ref()?;
        let line_start = line_start(source, position.start.offset);
        let content = item
            .children
            .first()
            .and_then(|child| child.position())
            .filter(|child| child.start.line == position.start.line);
        let prefix = match content {
            Some(child) => &source[line_start..child.start.offset],
            None => source[line_start..].split(['\r', '\n']).next()?,
        };
        Some(Self {
            line_start,
            prefix,
            has_content: content.is_some(),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RawTextScope {
    None,
    Comment,
    Element(&'static str),
}

pub(super) fn render_markdown_scripts(
    source: &str,
    options: &mut markdown::Options,
    mut compile: impl FnMut(&str, &markdown::Options) -> Result<String, String>,
) -> Result<String, String> {
    let (mut ranges, mut jsx_names) = collect_script_ranges(source, &options.parse);
    let html_text = options.parse.constructs.html_text;
    ranges.sort_unstable_by_key(|range| range.start);
    jsx_names.sort_unstable();
    let mut end = 0;
    ranges.retain(|range| {
        if range.start < end {
            return false;
        }
        end = range.end;
        true
    });
    while !ranges.is_empty() {
        let (protected, scripts) = protect_script_ranges(
            source,
            &ranges,
            &jsx_names,
            options.parse.constructs.mdx_jsx_text,
        )?;
        options.parse.constructs.html_text = true;
        let html = compile(&protected, options)?;
        match restore_inline_scripts(html, scripts) {
            Ok(html) => return Ok(html),
            Err(restore_failed) => {
                let mut failures = restore_failed.into_iter();
                ranges.retain(|_| !failures.next().expect("one status per script"));
            }
        }
    }
    options.parse.constructs.html_text = html_text;
    compile(source, options)
}

/// Return the raw `<script>...</script>` elements embedded inside an MDX JSX
/// block without exposing script-range bookkeeping to the renderer.
pub(super) fn collect_mdx_scripts(
    source: &str,
    parse_options: &markdown::ParseOptions,
) -> impl Iterator<Item = String> {
    collect_script_ranges(source, parse_options)
        .0
        .into_iter()
        .map(|range| range.script)
}

fn collect_script_ranges(
    source: &str,
    parse_options: &markdown::ParseOptions,
) -> (Vec<ScriptRange>, Vec<usize>) {
    if !source
        .as_bytes()
        .windows(b"<script".len())
        .any(|tag| tag.eq_ignore_ascii_case(b"<script"))
    {
        return (Vec::new(), Vec::new());
    }

    let Ok(ast) = markdown::to_mdast(source, parse_options) else {
        return (Vec::new(), Vec::new());
    };
    let mut ranges = Vec::new();
    let mut jsx_names = Vec::new();
    let context = ScriptContext::default();
    let mut scope = RawTextScope::None;
    collect_inline_script_ranges(
        &ast,
        source,
        &mut ranges,
        &mut jsx_names,
        &context,
        &mut scope,
    );
    (ranges, jsx_names)
}

fn protect_script_ranges<'a>(
    source: &str,
    ranges: &'a [ScriptRange],
    jsx_names: &[usize],
    mdx: bool,
) -> Result<(String, ScriptPlaceholders<'a>), String> {
    let marker_prefix = random_script_marker_prefix()?;
    let mut protected = String::with_capacity(source.len());
    let mut scripts = Vec::with_capacity(ranges.len());
    let mut jsx_names = jsx_names.iter().copied().peekable();
    let mut cursor = 0;
    for (
        index,
        &ScriptRange {
            start,
            end,
            ref script,
            flow,
        },
    ) in ranges.iter().enumerate()
    {
        copy_mdx_text(&mut protected, source, cursor, start, &mut jsx_names);
        let marker = format!("{marker_prefix}:{index}-->");
        if flow && !mdx {
            let (close, after) = if script_close_ends_block(script) {
                (FLOW_CLOSE, FLOW_CLOSE_FILTERED)
            } else {
                (FLOW_CONTINUING_CLOSE, FLOW_CONTINUING_CLOSE_FILTERED)
            };
            protected.push_str(FLOW_OPEN);
            protected.push_str(&marker);
            protected.push_str(close);
            scripts.push(ScriptPlaceholder {
                marker,
                script,
                before: FLOW_OPEN_FILTERED,
                after,
            });
        } else {
            // A punctuation guard keeps a line-leading comment in MDX's inline grammar.
            let gap = &source[cursor..start];
            let guard = if mdx && (flow || starts_mdx_line(gap, cursor == 0)) {
                "."
            } else {
                ""
            };
            let marker = format!("{guard}{marker}");
            protected.push_str(&marker);
            scripts.push(ScriptPlaceholder {
                marker,
                script,
                before: "",
                after: "",
            });
        }
        cursor = end;
    }
    copy_mdx_text(&mut protected, source, cursor, source.len(), &mut jsx_names);
    Ok((protected, scripts))
}

fn script_close_ends_block(script: &str) -> bool {
    script
        .get(script.len().saturating_sub(FLOW_CLOSE.len())..)
        .is_some_and(|close| close.eq_ignore_ascii_case(FLOW_CLOSE))
}

fn starts_mdx_line(gap: &str, first_script: bool) -> bool {
    gap.rsplit_once(['\r', '\n'])
        .map(|(_, line)| line)
        .or_else(|| first_script.then_some(gap))
        .is_some_and(|line| line.chars().all(|c| html_whitespace(c) || c == '>'))
}

fn copy_mdx_text(
    out: &mut String,
    source: &str,
    mut cursor: usize,
    end: usize,
    jsx_names: &mut std::iter::Peekable<impl Iterator<Item = usize>>,
) {
    while let Some(offset) = jsx_names.next_if(|&offset| offset < end) {
        out.push_str(&source[cursor..offset]);
        // A dollar-prefixed name stays an MDX tag when HTML text is enabled.
        if !source[offset..].starts_with(html_whitespace) {
            out.push('$');
        }
        cursor = offset;
    }
    out.push_str(&source[cursor..end]);
}

fn random_script_marker_prefix() -> Result<String, String> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut nonce = [0_u8; 16];
    getrandom::fill(&mut nonce)
        .map_err(|error| format!("could not generate script placeholder nonce: {error}"))?;

    let mut prefix = String::from("<!--mt-script:");
    for byte in nonce {
        prefix.push(HEX[usize::from(byte >> 4)] as char);
        prefix.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    Ok(prefix)
}

fn collect_inline_script_ranges(
    node: &markdown::mdast::Node,
    source: &str,
    ranges: &mut Vec<ScriptRange>,
    jsx_names: &mut Vec<usize>,
    context: &ScriptContext<'_>,
    scope: &mut RawTextScope,
) {
    use markdown::mdast::Node;
    let phrasing_block = matches!(
        node,
        Node::Paragraph(_) | Node::Heading(_) | Node::TableCell(_)
    );
    let next_context;
    let context = match node {
        Node::ListItem(item) => {
            next_context = ScriptContext {
                inline_start: None,
                list_opener: ListOpener::new(source, item).map(|opener| (opener, context)),
            };
            &next_context
        }
        _ if phrasing_block => {
            next_context = ScriptContext {
                inline_start: node.position().map(|position| position.start.offset),
                list_opener: context.list_opener,
            };
            &next_context
        }
        _ => context,
    };
    if context.inline_start.is_none()
        && let Node::Html(html) = node
    {
        collect_markdown_flow_scripts(html, source, ranges, scope);
        return;
    }
    let jsx = match node {
        Node::MdxJsxTextElement(jsx) => Some((&jsx.name, &jsx.position, true)),
        Node::MdxJsxFlowElement(jsx) => Some((&jsx.name, &jsx.position, false)),
        _ => None,
    };
    if let Some((name, Some(position), inline)) = jsx
        && let Some(raw) = source.get(position.start.offset..position.end.offset)
    {
        let start = position.start.offset;
        if name.as_deref() == Some("script") && !raw.ends_with("/>") {
            let end = position.end.offset;
            if let Some(script) = script_value(source, context, start, end) {
                ranges.push(ScriptRange {
                    start,
                    end,
                    script,
                    flow: !inline,
                });
            }
            return;
        }
        if inline {
            jsx_names.push(start + 1);
            if !raw.ends_with("/>")
                && let Some(close) = raw.rfind("</")
            {
                jsx_names.push(start + close + 2);
            }
        }
    }

    if phrasing_block {
        let mut events = Vec::new();
        collect_phrasing_events(node, source, &mut events);
        events.sort_unstable_by_key(|(offset, _)| *offset);

        let mut opening = None;
        for (_, event) in events {
            match event {
                PhrasingEvent::CommentOpen => {
                    if *scope == RawTextScope::None && opening.is_none() {
                        *scope = RawTextScope::Comment;
                    }
                }
                PhrasingEvent::CommentClose => {
                    if *scope == RawTextScope::Comment {
                        *scope = RawTextScope::None;
                    }
                }
                PhrasingEvent::Tag(start, end, tag) => {
                    if let RawTextScope::Element(name) = *scope {
                        if name != "plaintext" && is_html_end_tag(tag, name) {
                            *scope = RawTextScope::None;
                        }
                        continue;
                    }
                    if *scope == RawTextScope::Comment {
                        continue;
                    }
                    if opening.is_none()
                        && !is_script_tag(tag, false)
                        && let Some(name) = html_raw_text_name(tag)
                    {
                        *scope = RawTextScope::Element(name);
                        continue;
                    }
                    if is_script_tag(tag, false) {
                        opening.get_or_insert(start);
                    } else if is_script_tag(tag, true)
                        && let Some(start) = opening.take()
                        && let Some(script) = script_value(source, context, start, end)
                    {
                        ranges.push(ScriptRange {
                            start,
                            end,
                            script,
                            flow: false,
                        });
                    }
                }
            }
        }
    }

    if let Some(children) = node.children() {
        for child in children {
            collect_inline_script_ranges(child, source, ranges, jsx_names, context, scope);
        }
    }
}

fn collect_markdown_flow_scripts(
    html: &markdown::mdast::Html,
    source: &str,
    ranges: &mut Vec<ScriptRange>,
    scope: &mut RawTextScope,
) {
    let Some(position) = &html.position else {
        return;
    };
    let value = &html.value;
    let mut indentation = 0;
    let Some((_, mut remaining, mut content)) =
        next_flow_script(value.trim_start_matches([' ', '\t']), scope)
    else {
        return;
    };
    let mut line_ends = value
        .split_inclusive(['\r', '\n'])
        .zip(source[position.start.offset..position.end.offset].split_inclusive(['\r', '\n']))
        .scan(
            (0, position.start.offset),
            |(value_end, source_end), (line, raw)| {
                *value_end += line.len();
                *source_end += raw.len();
                Some((*value_end, *source_end))
            },
        )
        .peekable();
    let mut source_offset = |offset| {
        while let Some(&(value_end, source_end)) = line_ends.peek() {
            if offset < value_end || offset == value_end && offset == value.len() {
                return source_end.checked_sub(value_end - offset);
            }
            line_ends.next();
        }
        None
    };
    while let Some(tail) = raw_text_end_tail(content, "script") {
        let start = value.len() - remaining.len() - indentation;
        let end = value.len() - tail.len();
        let (Some(source_start), Some(source_end)) = (source_offset(start), source_offset(end))
        else {
            break;
        };
        ranges.push(ScriptRange {
            start: source_start,
            end: source_end,
            script: value[start..end].to_string(),
            flow: true,
        });
        let Some((offset, next, next_content)) = next_flow_script(tail, scope) else {
            break;
        };
        indentation = tail[..offset]
            .rsplit_once(['\r', '\n'])
            .map(|(_, line)| line)
            .filter(|line| line.bytes().all(|byte| matches!(byte, b' ' | b'\t')))
            .map_or(0, str::len);
        remaining = next;
        content = next_content;
    }
}

fn next_flow_script<'a>(
    tail: &'a str,
    scope: &mut RawTextScope,
) -> Option<(usize, &'a str, &'a str)> {
    let mut remaining = tail;
    loop {
        match *scope {
            RawTextScope::Comment => {
                remaining = comment_end_tail(remaining)?;
                *scope = RawTextScope::None;
                continue;
            }
            RawTextScope::Element(name) => {
                if name == "plaintext" {
                    return None;
                }
                remaining = raw_text_end_tail(remaining, name)?;
                *scope = RawTextScope::None;
                continue;
            }
            RawTextScope::None => {}
        }
        let offset = tail.len() - remaining.len();
        let less_than = remaining.find('<')?;
        let after = &remaining[less_than + 1..];
        let position = offset + less_than;
        if let Some(comment) = after.strip_prefix("!--") {
            match comment_end_tail(comment) {
                Some(after_comment) => remaining = after_comment,
                None => {
                    *scope = RawTextScope::Comment;
                    return None;
                }
            }
            continue;
        }
        let Some(ScannedTag {
            closing,
            name,
            after_tag,
            ..
        }) = scan_named_tag(after)
        else {
            remaining = after;
            continue;
        };
        if !closing && name.eq_ignore_ascii_case("script") {
            if let Some(content) = opening_tag_end(&tail[position..], "script") {
                return Some((position, &tail[position..], content));
            }
            remaining = after;
            continue;
        }
        if !closing && let Some(raw) = raw_text_name(name) {
            if raw == "plaintext" {
                *scope = RawTextScope::Element("plaintext");
                return None;
            }
            match raw_text_end_tail(after_tag, raw) {
                Some(after_raw) => remaining = after_raw,
                None => {
                    *scope = RawTextScope::Element(raw);
                    return None;
                }
            }
            continue;
        }
        remaining = after_tag;
    }
}

fn line_start(source: &str, offset: usize) -> usize {
    source[..offset]
        .rfind(['\r', '\n'])
        .map_or(0, |end| end + 1)
}

fn project_list_openers(projection: &mut String, context: &ScriptContext<'_>, before_line: usize) {
    let Some((opener, parent)) = &context.list_opener else {
        return;
    };
    project_list_openers(projection, parent, opener.line_start.min(before_line));
    if opener.line_start < before_line {
        projection.push_str(opener.prefix);
        if opener.has_content {
            projection.push_str("<!-- -->");
        }
        projection.push('\n');
    }
}

fn script_value(
    source: &str,
    context: &ScriptContext<'_>,
    start: usize,
    end: usize,
) -> Option<String> {
    let raw = &source[start..end];
    if !raw.contains('\n') && !raw.contains('\r') {
        return Some(raw.to_string());
    }
    let content_start = context.inline_start.unwrap_or(start);
    let content_line = line_start(source, content_start);
    let mut projection = String::new();
    project_list_openers(&mut projection, context, content_line);
    projection.push_str(&source[content_line..content_start]);
    let script_start = projection.len();
    projection.push_str(raw);
    let mut parse = markdown::ParseOptions::default();
    parse.constructs.code_indented = false;
    let ast = markdown::to_mdast(&projection, &parse).ok()?;
    if let Some(html) = html_node_at(&ast, &projection, script_start)
        && html.position.as_ref()?.end.offset == projection.len()
    {
        return Some(html.value.trim_start_matches([' ', '\t']).to_string());
    }

    const RAW_TAG: &str = "<span data-script=\"";
    projection.truncate(script_start);
    projection.push_str("x ");
    projection.push_str(RAW_TAG);
    projection.push_str(&raw.replace('&', "&amp;").replace('"', "&quot;"));
    projection.push_str("\">");
    let ast = markdown::to_mdast(&projection, &parse).ok()?;
    let html = html_node_at(&ast, &projection, script_start + 2)?;
    if html.position.as_ref()?.end.offset != projection.len() {
        return None;
    }
    Some(
        html.value
            .strip_prefix(RAW_TAG)?
            .strip_suffix("\">")?
            .replace("&quot;", "\"")
            .replace("&amp;", "&"),
    )
}

fn html_node_at<'a>(
    node: &'a markdown::mdast::Node,
    source: &str,
    offset: usize,
) -> Option<&'a markdown::mdast::Html> {
    if let markdown::mdast::Node::Html(html) = node
        && html.position.as_ref().is_some_and(|position| {
            offset < position.end.offset
                && source
                    .get(position.start.offset..offset)
                    .is_some_and(|prefix| prefix.bytes().all(|byte| matches!(byte, b' ' | b'\t')))
        })
    {
        return Some(html);
    }
    node.children()?
        .iter()
        .find_map(|child| html_node_at(child, source, offset))
}

enum PhrasingEvent<'a> {
    Tag(usize, usize, &'a str),
    CommentOpen,
    CommentClose,
}

fn collect_phrasing_events<'a>(
    node: &'a markdown::mdast::Node,
    source: &str,
    events: &mut Vec<(usize, PhrasingEvent<'a>)>,
) {
    match node {
        markdown::mdast::Node::Html(html) => {
            if let Some(position) = &html.position {
                events.push((
                    position.start.offset,
                    PhrasingEvent::Tag(position.start.offset, position.end.offset, &html.value),
                ));
            }
        }
        markdown::mdast::Node::Text(text) => {
            if let Some(position) = &text.position
                && let Some(text_source) = source.get(position.start.offset..position.end.offset)
            {
                collect_text_comment_events(text_source, position.start.offset, events);
            }
        }
        _ => {}
    }
    if let Some(children) = node.children() {
        for child in children {
            collect_phrasing_events(child, source, events);
        }
    }
}

fn collect_text_comment_events(
    text: &str,
    base: usize,
    events: &mut Vec<(usize, PhrasingEvent<'_>)>,
) {
    let mut index = 0;
    while let Some(found) = text[index..].find(['<', '-']) {
        let at = index + found;
        let rest = &text[at..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            if !is_escaped(text, at) && comment_end_tail(comment).is_none() {
                events.push((base + at, PhrasingEvent::CommentOpen));
            }
            index = at + 4;
        } else if rest.starts_with("-->") {
            events.push((base + at, PhrasingEvent::CommentClose));
            index = at + 3;
        } else if rest.starts_with("--!>") {
            events.push((base + at, PhrasingEvent::CommentClose));
            index = at + 4;
        } else {
            index = at + 1;
        }
    }
}

fn is_escaped(text: &str, offset: usize) -> bool {
    text[..offset]
        .bytes()
        .rev()
        .take_while(|&byte| byte == b'\\')
        .count()
        % 2
        == 1
}

fn is_script_tag(tag: &str, closing: bool) -> bool {
    let prefix = if closing { "</" } else { "<" };
    let Some(rest) = tag.strip_prefix(prefix) else {
        return false;
    };
    let Some(name) = rest.get(.."script".len()) else {
        return false;
    };
    name.eq_ignore_ascii_case("script")
        && match rest["script".len()..].chars().next() {
            Some(c) => html_whitespace(c) || c == '>' || (!closing && c == '/'),
            None => true,
        }
}

fn restore_inline_scripts(
    html: String,
    scripts: ScriptPlaceholders<'_>,
) -> Result<String, Vec<bool>> {
    let Some(first) = scripts.first() else {
        return Ok(html);
    };
    let (prefix, _) = first
        .marker
        .rsplit_once(':')
        .expect("script marker includes an id");
    let prefix = prefix.trim_start_matches('.');
    let markers: HashMap<&str, usize> = scripts
        .iter()
        .enumerate()
        .map(|(index, placeholder)| (placeholder.marker.as_str(), index))
        .collect();
    let mut counts = vec![0; scripts.len()];
    let mut matches = Vec::with_capacity(scripts.len());
    let mut cursor = 0;
    while let Some(offset) = html[cursor..].find(prefix) {
        let start = cursor + offset;
        let end = html[start..]
            .find("-->")
            .map_or(html.len(), |end| start + end + 3);
        let matched = markers
            .get(&html[start..end])
            .map(|&index| (start, index))
            .or_else(|| {
                (start > cursor && html.as_bytes()[start - 1] == b'.')
                    .then(|| markers.get(&html[start - 1..end]))
                    .flatten()
                    .map(|&index| (start - 1, index))
            });
        if let Some((marker_start, index)) = matched {
            let placeholder = &scripts[index];
            let span_start = marker_start
                .checked_sub(placeholder.before.len())
                .filter(|&span| {
                    html.as_bytes().get(span..marker_start) == Some(placeholder.before.as_bytes())
                });
            let span_end = end.checked_add(placeholder.after.len()).filter(|&span| {
                html.as_bytes().get(end..span) == Some(placeholder.after.as_bytes())
            });
            if let (Some(span_start), Some(span_end)) = (span_start, span_end) {
                counts[index] += 1;
                matches.push((span_start, span_end, index));
            }
        }
        cursor = end;
    }
    if counts.iter().any(|&count| count != 1) {
        return Err(counts.into_iter().map(|count| count != 1).collect());
    }
    let mut restored = String::with_capacity(html.len());
    let mut cursor = 0;
    for (start, end, index) in matches {
        restored.push_str(&html[cursor..start]);
        restored.push_str(scripts[index].script);
        cursor = end;
    }
    restored.push_str(&html[cursor..]);
    Ok(restored)
}

#[cfg(test)]
pub(super) mod test_hooks {
    use super::*;

    pub(in crate::web) struct TestPlaceholders<'a>(ScriptPlaceholders<'a>);

    pub(in crate::web) fn inline_placeholders<'a>(
        pairs: Vec<(String, &'a str)>,
    ) -> TestPlaceholders<'a> {
        TestPlaceholders(
            pairs
                .into_iter()
                .map(|(marker, script)| ScriptPlaceholder {
                    marker,
                    script,
                    before: "",
                    after: "",
                })
                .collect(),
        )
    }

    pub(in crate::web) fn restore_prepared(
        html: String,
        placeholders: TestPlaceholders<'_>,
    ) -> Result<String, Vec<bool>> {
        restore_inline_scripts(html, placeholders.0)
    }

    pub(in crate::web) fn restore_wrapped(
        html: String,
        marker: String,
        script: &str,
        before: &'static str,
        after: &'static str,
    ) -> Result<String, Vec<bool>> {
        restore_inline_scripts(
            html,
            vec![ScriptPlaceholder {
                marker,
                script,
                before,
                after,
            }],
        )
    }

    pub(in crate::web) struct TestRanges(Vec<ScriptRange>);

    pub(in crate::web) fn repeated_inline_ranges(source: &str, script: &str) -> TestRanges {
        TestRanges(
            source
                .match_indices(script)
                .map(|(start, script)| ScriptRange {
                    start,
                    end: start + script.len(),
                    script: script.to_string(),
                    flow: false,
                })
                .collect(),
        )
    }

    pub(in crate::web) fn protect_prepared(
        source: &str,
        ranges: &TestRanges,
        mdx: bool,
    ) -> Result<String, String> {
        protect_script_ranges(source, &ranges.0, &[], mdx).map(|(protected, _)| protected)
    }

    pub(in crate::web) fn collect_ast_script_texts(
        ast: &markdown::mdast::Node,
        source: &str,
    ) -> Vec<String> {
        let mut ranges = Vec::new();
        collect_inline_script_ranges(
            ast,
            source,
            &mut ranges,
            &mut Vec::new(),
            &ScriptContext::default(),
            &mut RawTextScope::None,
        );
        ranges.into_iter().map(|range| range.script).collect()
    }
}
