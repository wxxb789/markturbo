use super::*;

fn range(text: &str, anchor: (u32, u32), head: (u32, u32)) -> Option<(usize, usize)> {
    SourceSelection { anchor, head }.byte_range(text)
}

#[test]
fn editor_positions_map_to_the_text_bytes_they_select() {
    let text = "ab\n\u{4e2d}\u{6587}\u{1f600}x\r\nz";
    let line = text.find('\u{4e2d}').unwrap();
    // UTF-16 columns: two CJK units and one surrogate pair before `x`.
    let x = text.find('x').unwrap();
    assert_eq!(range(text, (1, 0), (1, 4)), Some((line, x)));
    assert_eq!(&text[line..x], "\u{4e2d}\u{6587}\u{1f600}");
    // Selected backwards, the range is the same.
    assert_eq!(range(text, (1, 4), (1, 0)), Some((line, x)));
    // A column past the line stops before its `\r\n`.
    assert_eq!(range(text, (1, 0), (1, 99)), Some((line, x + 1)));
    // Across lines, and a line past the text clamps to its end.
    assert_eq!(range(text, (0, 1), (9, 0)), Some((1, text.len())));
    // A lone `\r` breaks a line, as it does in the editor.
    assert_eq!(range("a\rbc\r\nd", (1, 0), (1, 2)), Some((2, 4)));
    assert_eq!(range("a\rbc\r\nd", (2, 0), (2, 1)), Some((6, 7)));
    // A caret selects nothing.
    assert_eq!(range(text, (2, 1), (2, 1)), None);
    assert_eq!(range("", (0, 0), (3, 3)), None);
}
