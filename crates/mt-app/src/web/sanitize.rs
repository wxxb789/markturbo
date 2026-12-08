//! HTML shell CSP injection and document `<link>` neutralization.

use std::borrow::Cow;

use super::html_scan::{
    ScannedTag, comment_end_tail, html_whitespace, opening_tag_end, raw_text_end_tail,
    raw_text_name, scan_named_tag, scan_tag_end, tag_attributes,
};

#[derive(Clone, Copy)]
enum LinkScope {
    Document,
    ForeignObject(usize),
    Foreign(&'static str),
}

/// Replace `<link ...>` elements outside raw-text elements and comments with
/// inert `<template data-mt-link ...></template>` nodes so the preview never
/// initiates preload, prefetch, dns-prefetch, or stylesheet fetches.
pub(super) fn neutralize_document_links(page: &str) -> Cow<'_, str> {
    let mut remaining = page;
    let mut output = None;
    let mut copied = 0;
    let mut scopes = vec![LinkScope::Document];
    let mut tag_tail_len = None;
    while let Some((_, after_start)) = remaining.split_once('<') {
        remaining = after_start;
        let Some(attributes) = tag_attributes(after_start, "link") else {
            if tag_tail_len.is_some_and(|len| after_start.len() > len) {
                continue;
            }
            if let Some(comment) = after_start.strip_prefix("!--") {
                remaining = comment_end_tail(comment).unwrap_or_default();
                continue;
            }
            let Some(ScannedTag {
                closing,
                name,
                end,
                after_tag,
            }) = scan_named_tag(after_start)
            else {
                continue;
            };
            tag_tail_len = Some(after_tag.len());
            match scopes.last().copied() {
                Some(LinkScope::Foreign(root)) => {
                    if closing && name.eq_ignore_ascii_case(root) {
                        scopes.pop();
                    } else if !closing && !end.slash {
                        if root == "svg" && name.eq_ignore_ascii_case("foreignObject") {
                            scopes.push(LinkScope::ForeignObject(0));
                        } else if let Some(next) = ["svg", "math"]
                            .into_iter()
                            .find(|next| name.eq_ignore_ascii_case(next))
                        {
                            scopes.push(LinkScope::Foreign(next));
                        }
                    }
                }
                _ => {
                    if closing {
                        if name.eq_ignore_ascii_case("foreignObject") {
                            let pop = match scopes.last_mut() {
                                Some(LinkScope::ForeignObject(depth)) if *depth == 0 => true,
                                Some(LinkScope::ForeignObject(depth)) => {
                                    *depth -= 1;
                                    false
                                }
                                _ => false,
                            };
                            if pop {
                                scopes.pop();
                            }
                        }
                    } else if name.eq_ignore_ascii_case("plaintext") {
                        break;
                    } else if raw_text_name(name).is_some() {
                        remaining = raw_text_end_tail(after_tag, name).unwrap_or_default();
                    } else if !end.slash
                        && let Some(root) = ["svg", "math"]
                            .into_iter()
                            .find(|root| name.eq_ignore_ascii_case(root))
                    {
                        scopes.push(LinkScope::Foreign(root));
                    } else if !end.slash
                        && name.eq_ignore_ascii_case("foreignObject")
                        && let Some(LinkScope::ForeignObject(depth)) = scopes.last_mut()
                    {
                        *depth += 1;
                    }
                }
            }
            continue;
        };
        let start = page.len() - after_start.len() - 1;
        let neutralized = output.get_or_insert_with(|| String::with_capacity(page.len()));
        neutralized.push_str(&page[copied..start]);
        neutralized.push_str("<template data-mt-link");
        let mut copied_attributes = 0;
        let end = scan_tag_end(attributes, |offset| {
            if tag_attributes(&attributes[offset + 1..], "link").is_some() {
                neutralized.push_str(&attributes[copied_attributes..offset]);
                neutralized.push_str("&lt;");
                copied_attributes = offset + 1;
            }
        });
        neutralized.push_str(&attributes[copied_attributes..end.offset - usize::from(end.slash)]);
        if let Some(quote) = end.quote {
            neutralized.push(quote.into());
        }
        neutralized.push_str("></template>");
        remaining = attributes.get(end.offset + 1..).unwrap_or_default();
        copied = page.len() - remaining.len();
    }
    match output {
        Some(mut neutralized) => {
            neutralized.push_str(&page[copied..]);
            Cow::Owned(neutralized)
        }
        None => Cow::Borrowed(page),
    }
}

/// Preserve the original shell when its leading structure is unambiguous.
/// Otherwise let the HTML parser imply a head from the leading policy meta.
pub(super) fn build_html_raw(source: &str, head_prefix: &str) -> String {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let start = skip_html_trivia(source);
    let (after_doctype, has_doctype) = match html_doctype_end(start) {
        Some(rest) => (rest, true),
        None => (start, false),
    };
    let before_html = skip_html_trivia(after_doctype);
    let after_html = opening_tag_end(before_html, "html").unwrap_or(before_html);
    let head = opening_tag_end(skip_html_trivia(after_html), "head");
    let (prefix, rest) = source.split_at(source.len() - head.unwrap_or(after_html).len());
    let doctype = if has_doctype { "" } else { "<!doctype html>" };
    format!("{doctype}{prefix}{head_prefix}{rest}")
}

fn html_doctype_end(source: &str) -> Option<&str> {
    let keyword = source.get(..9)?;
    if !keyword.eq_ignore_ascii_case("<!doctype") {
        return None;
    }

    let mut rest = take_html_whitespace(&source[9..])?;
    let name_end = rest.find(|c: char| html_whitespace(c) || c == '>')?;
    if !rest[..name_end].eq_ignore_ascii_case("html") {
        return None;
    }
    rest = &rest[name_end..];

    if let Some(tail) = rest.strip_prefix('>') {
        return Some(tail);
    }
    rest = take_html_whitespace(rest)?;
    if let Some(tail) = rest.strip_prefix('>') {
        return Some(tail);
    }

    if let Some(after_public) = take_doctype_keyword(rest, "public") {
        let public_id = take_quoted_doctype_id(take_html_whitespace(after_public)?)?;
        let after_id = public_id.trim_start_matches(html_whitespace);
        let rest = if after_id.starts_with('>') {
            after_id
        } else if after_id.len() != public_id.len() {
            take_quoted_doctype_id(after_id)?
        } else {
            public_id
        };
        return rest.trim_start_matches(html_whitespace).strip_prefix('>');
    }

    if let Some(after_system) = take_doctype_keyword(rest, "system") {
        let system_id = take_quoted_doctype_id(take_html_whitespace(after_system)?)?;
        return system_id
            .trim_start_matches(html_whitespace)
            .strip_prefix('>');
    }

    None
}

fn take_html_whitespace(source: &str) -> Option<&str> {
    let rest = source.trim_start_matches(html_whitespace);
    (rest.len() != source.len()).then_some(rest)
}

fn take_doctype_keyword<'a>(source: &'a str, keyword: &str) -> Option<&'a str> {
    let rest = source.get(..keyword.len())?;
    if !rest.eq_ignore_ascii_case(keyword) {
        return None;
    }
    let rest = &source[keyword.len()..];
    rest.chars()
        .next()
        .is_some_and(html_whitespace)
        .then_some(rest)
}

fn take_quoted_doctype_id(source: &str) -> Option<&str> {
    let quote = source.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    let end = source[quote.len_utf8()..].find(quote)? + quote.len_utf8();
    if source[quote.len_utf8()..end].contains('>') {
        return None;
    }
    Some(&source[end + quote.len_utf8()..])
}

fn skip_html_trivia(mut source: &str) -> &str {
    loop {
        source = source.trim_start_matches(html_whitespace);
        let Some(comment) = source.strip_prefix("<!--") else {
            return source;
        };
        let Some(rest) = html_comment_end(comment) else {
            return source;
        };
        source = rest;
    }
}

fn html_comment_end(comment: &str) -> Option<&str> {
    if comment.starts_with('>') || comment.starts_with("->") {
        return None;
    }
    let (body, rest) = comment.split_once("-->")?;
    if body.contains("--!>") {
        return None;
    }
    Some(rest)
}
