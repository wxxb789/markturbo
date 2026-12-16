//! Selection scope: inline editing is strictly a proper sub-range.

use super::super::{
    AgentEditAction, AgentEditError, AgentEditRequest, MAX_CONTEXT_BYTES, enclosing_context,
};
use super::SOURCE;
use crate::review::SourceSnapshot;

fn build(
    start: usize,
    end: usize,
    action: AgentEditAction,
    instruction: &str,
) -> Result<AgentEditRequest, AgentEditError> {
    AgentEditRequest::new(
        SOURCE,
        SourceSnapshot::new(1, 0),
        start,
        end,
        action,
        instruction,
        false,
    )
}

#[test]
fn empty_selections_are_refused() {
    let (start, _) = super::selection_bounds();
    assert_eq!(
        build(start, start, AgentEditAction::Tighten, "").unwrap_err(),
        AgentEditError::SelectionEmpty
    );
    assert_eq!(
        build(SOURCE.len(), SOURCE.len(), AgentEditAction::Tighten, "").unwrap_err(),
        AgentEditError::SelectionEmpty
    );
}

#[test]
fn whole_document_selections_are_refused_however_their_edges_are_spelled() {
    let whole = AgentEditError::SelectionWholeDocument;
    assert_eq!(
        build(0, SOURCE.len(), AgentEditAction::Rewrite, "").unwrap_err(),
        whole
    );
    // Trailing whitespace left out: every non-whitespace byte is still inside.
    assert_eq!(
        build(0, SOURCE.trim_end().len(), AgentEditAction::Rewrite, "").unwrap_err(),
        whole
    );
    // Leading whitespace left out too.
    let first = SOURCE
        .find(|character: char| !character.is_whitespace())
        .unwrap();
    assert_eq!(
        build(first, SOURCE.trim_end().len(), AgentEditAction::Rewrite, "").unwrap_err(),
        whole
    );
    // From the first non-whitespace byte to the end of the document.
    assert_eq!(
        build(first, SOURCE.len(), AgentEditAction::Rewrite, "").unwrap_err(),
        whole
    );
}

#[test]
fn out_of_bounds_and_non_boundary_ranges_are_refused() {
    assert_eq!(
        build(0, SOURCE.len() + 1, AgentEditAction::Tighten, "").unwrap_err(),
        AgentEditError::SelectionOutsideSource
    );
    assert_eq!(
        build(5, 2, AgentEditAction::Tighten, "").unwrap_err(),
        AgentEditError::SelectionOutsideSource
    );
    let multibyte = "a\u{4e2d}\u{6587}b";
    let request = AgentEditRequest::new(
        multibyte,
        SourceSnapshot::default(),
        2,
        3,
        AgentEditAction::Tighten,
        "",
        false,
    );
    assert_eq!(
        request.unwrap_err(),
        AgentEditError::SelectionNotUtf8Boundary
    );
}

#[test]
fn the_selection_is_exact_and_the_snapshot_is_frozen() {
    let request = super::request(AgentEditAction::Tighten, false);
    let (start, end) = super::selection_bounds();
    assert_eq!(request.selection(), &SOURCE[start..end]);
    assert_eq!(request.range().start, start as u64);
    assert_eq!(request.range().end, end as u64);
    assert_eq!(request.selection_bytes(), (end - start) as u64);
    assert_eq!(request.context(), None, "selection-only by default");
    assert!(request.matches(SOURCE, SourceSnapshot::new(3, 0)));
    assert!(!request.matches(SOURCE, SourceSnapshot::new(4, 0)));
    assert!(!request.matches(&SOURCE.replace("alpha", "ALPHA"), SourceSnapshot::new(3, 0)));
}

#[test]
fn a_custom_instruction_is_required_and_bounded() {
    let (start, end) = super::selection_bounds();
    assert_eq!(
        build(start, end, AgentEditAction::Custom, "   ").unwrap_err(),
        AgentEditError::InstructionEmpty
    );
    let long = "x".repeat(super::super::MAX_INSTRUCTION_BYTES + 1);
    assert_eq!(
        build(start, end, AgentEditAction::Custom, &long).unwrap_err(),
        AgentEditError::InstructionTooLong
    );
    let request = build(start, end, AgentEditAction::Custom, "Use the active voice.").unwrap();
    assert_eq!(
        request.composed_instruction(),
        format!("Use the active voice. {}", super::super::REPLY_FRAMING)
    );
}

#[test]
fn context_is_the_bounded_enclosing_paragraph_and_contains_the_selection() {
    let request = super::context_request();
    let range = request.range();
    let start = range.start as usize;
    let end = range.end as usize;
    let context = request.context().expect("the paragraph is disclosed");
    assert!(context.contains(&SOURCE[start..end]));
    assert!(context.len() > end - start);
    assert!(context.len() <= MAX_CONTEXT_BYTES);
    assert_eq!(request.context_bytes(), context.len() as u64);
    assert!(!context.contains("Title"), "only the enclosing section");
    assert!(!context.contains("Ending"));
}

#[test]
fn context_is_absent_when_it_would_disclose_the_whole_document() {
    let source = "one paragraph only\n";
    let start = source.find("paragraph").unwrap();
    let end = start + "paragraph".len();
    assert_eq!(enclosing_context(source, start, end, 1024), None);

    let capped = enclosing_context(source, start, end, 4);
    assert_eq!(
        capped, None,
        "a cap smaller than the selection bounds nothing"
    );
}

#[test]
fn a_long_section_is_windowed_within_the_cap() {
    let source = (0..40)
        .map(|index| format!("line {index} with words\n"))
        .collect::<String>();
    let start = source.find("line 20").unwrap();
    let end = start + "line 20 with words".len();
    let (context_start, context_end) = enclosing_context(&source, start, end, 256).expect("window");
    assert!(context_start <= start && end <= context_end);
    assert!(context_end - context_start <= 256);
    assert!(context_end - context_start > end - start);
}

#[test]
fn a_windowed_section_keeps_the_selection_near_its_middle() {
    let source = (0..40).map(|_| "aaaaaaa\n").collect::<String>();
    let start = 20 * 8;
    let end = start + 7;
    let (context_start, context_end) =
        enclosing_context(&source, start, end, 80).expect("a 10-line window");
    let first_line = source[..context_start].matches('\n').count();
    let last_line = source[..context_end].matches('\n').count();
    let before = 20 - first_line;
    let after = last_line - 20;
    assert!(context_start <= start && end <= context_end);
    assert!(context_end - context_start <= 80);
    assert_eq!(last_line - first_line + 1, 10, "the whole cap is used");
    assert!(
        before >= 4 && after >= 4,
        "both sides grow: {before} before, {after} after"
    );
    assert!(
        before.abs_diff(after) <= 1,
        "the window is centered: {before} before, {after} after"
    );
}
