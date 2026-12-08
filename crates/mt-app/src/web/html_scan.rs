//! Shared HTML tag, comment, and raw-text lexical primitives.

const HTML_RAW_TEXT_NAMES: [&str; 10] = [
    "script",
    "style",
    "textarea",
    "title",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "noscript",
    "plaintext",
];

pub(super) fn html_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n' | '\x0c')
}

pub(super) fn raw_text_name(name: &str) -> Option<&'static str> {
    HTML_RAW_TEXT_NAMES
        .into_iter()
        .find(|raw| name.eq_ignore_ascii_case(raw))
}

pub(super) fn comment_end_tail(comment: &str) -> Option<&str> {
    comment
        .strip_prefix('>')
        .or_else(|| comment.strip_prefix("->"))
        .or_else(|| {
            comment.match_indices('-').find_map(|(offset, _)| {
                let tail = &comment[offset + 1..];
                tail.strip_prefix("->").or_else(|| tail.strip_prefix("-!>"))
            })
        })
}

pub(super) fn tag_attributes<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    let (tag, rest) = source.split_at_checked(name.len())?;
    (tag.eq_ignore_ascii_case(name)
        && (rest.is_empty() || rest.starts_with(|c| html_whitespace(c) || matches!(c, '/' | '>'))))
    .then_some(rest)
}

pub(super) struct TagEnd {
    pub(super) offset: usize,
    pub(super) slash: bool,
    pub(super) quote: Option<u8>,
}

pub(super) struct ScannedTag<'a> {
    pub(super) closing: bool,
    pub(super) name: &'a str,
    pub(super) end: TagEnd,
    pub(super) after_tag: &'a str,
}

/// Parse an ASCII-named tag starting immediately after `<`, returning its
/// closing flag, name, attribute-scan result, and slice after `>`.
pub(super) fn scan_named_tag(after_lt: &str) -> Option<ScannedTag<'_>> {
    let (closing, tag) = match after_lt.strip_prefix('/') {
        Some(tag) => (true, tag),
        None => (false, after_lt),
    };
    if !tag.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let name_end = tag
        .find(|c| html_whitespace(c) || matches!(c, '/' | '>'))
        .unwrap_or(tag.len());
    let (name, attributes) = tag.split_at(name_end);
    let end = scan_tag_end(attributes, |_| {});
    let after_tag = attributes.get(end.offset + 1..).unwrap_or_default();
    Some(ScannedTag {
        closing,
        name,
        end,
        after_tag,
    })
}

pub(super) fn scan_tag_end(attributes: &str, mut visit_less_than: impl FnMut(usize)) -> TagEnd {
    #[derive(Clone, Copy)]
    enum State {
        BeforeName,
        Name,
        AfterName,
        BeforeValue,
        Unquoted,
        Quoted(u8),
        Slash,
    }
    use State::*;

    let mut state = BeforeName;
    for (offset, byte) in attributes.bytes().enumerate() {
        if byte == b'<' {
            visit_less_than(offset);
        }
        let space = html_whitespace(byte.into());
        state = match (state, byte) {
            (Quoted(quote), byte) if quote == byte => BeforeName,
            (Quoted(_), _) => state,
            (_, b'>') => {
                return TagEnd {
                    offset,
                    slash: matches!(state, Slash),
                    quote: None,
                };
            }
            (Unquoted, _) if space => BeforeName,
            (Unquoted, _) => Unquoted,
            (BeforeValue, b'\'' | b'"') => Quoted(byte),
            (BeforeValue, _) if space => BeforeValue,
            (BeforeValue, _) => Unquoted,
            (Name | AfterName, b'=') => BeforeValue,
            (Name | AfterName, _) if space => AfterName,
            (_, _) if space => BeforeName,
            (_, b'/') => Slash,
            _ => Name,
        };
    }
    TagEnd {
        offset: attributes.len(),
        slash: matches!(state, Slash),
        quote: match state {
            Quoted(quote) => Some(quote),
            _ => None,
        },
    }
}

pub(super) fn raw_text_end_tail<'a>(content: &'a str, name: &str) -> Option<&'a str> {
    let attributes = content
        .match_indices("</")
        .find_map(|(start, _)| tag_attributes(&content[start + 2..], name))?;
    attributes.get(scan_tag_end(attributes, |_| {}).offset + 1..)
}

pub(super) fn opening_tag_end<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    let source = source.strip_prefix('<')?;
    if !source.get(..name.len())?.eq_ignore_ascii_case(name) {
        return None;
    }
    let mut rest = &source[name.len()..];
    loop {
        if let Some(tail) = rest.strip_prefix('>') {
            return Some(tail);
        }
        let attrs = rest.trim_start_matches(html_whitespace);
        if attrs.len() == rest.len() {
            return None;
        }
        if let Some(tail) = attrs.strip_prefix('>') {
            return Some(tail);
        }
        let name_end = attrs
            .find(|c: char| {
                html_whitespace(c) || matches!(c, '=' | '>' | '/' | '<' | '\'' | '"' | '\0')
            })
            .unwrap_or(attrs.len());
        if name_end == 0 {
            return None;
        }
        if attrs[..name_end].eq_ignore_ascii_case("manifest") {
            return None;
        }
        rest = &attrs[name_end..];
        if let Some(value) = rest.trim_start_matches(html_whitespace).strip_prefix('=') {
            let value = value.trim_start_matches(html_whitespace);
            if let Some(quote @ ('\'' | '"')) = value.chars().next() {
                rest = value[1..].split_once(quote)?.1;
            } else {
                let end = value
                    .find(|c: char| {
                        html_whitespace(c) || matches!(c, '>' | '<' | '=' | '\'' | '"' | '`' | '\0')
                    })
                    .unwrap_or(value.len());
                if end == 0 {
                    return None;
                }
                rest = &value[end..];
            }
        }
    }
}

fn html_tag_name(tag: &str) -> Option<(&str, bool)> {
    let (closing, rest) = match tag.strip_prefix("</") {
        Some(rest) => (true, rest),
        None => (false, tag.strip_prefix('<')?),
    };
    let name_end = rest
        .find(|c| html_whitespace(c) || matches!(c, '/' | '>'))
        .unwrap_or(rest.len());
    Some((&rest[..name_end], closing))
}

pub(super) fn html_raw_text_name(tag: &str) -> Option<&'static str> {
    let (name, closing) = html_tag_name(tag)?;
    if closing {
        return None;
    }
    raw_text_name(name)
}

pub(super) fn is_html_end_tag(tag: &str, name: &str) -> bool {
    html_tag_name(tag)
        .is_some_and(|(tag_name, closing)| closing && tag_name.eq_ignore_ascii_case(name))
}
