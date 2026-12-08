use super::{
    ByteRange, ChangeId, RevisionChange, RevisionEdit, RevisionLimits, RevisionProposal,
    SourceSnapshot,
};

fn limits() -> RevisionLimits {
    RevisionLimits::default()
}

fn edit(source: &str, needle: &str, replacement: &str) -> RevisionEdit {
    let start = source
        .find(needle)
        .unwrap_or_else(|| panic!("fixture is missing {needle:?}")) as u64;
    RevisionEdit::new(
        ByteRange::new(start, start + needle.len() as u64).unwrap(),
        needle,
        replacement,
    )
}

fn change(rationale: &str, edits: Vec<RevisionEdit>) -> RevisionChange {
    RevisionChange::new(rationale, edits)
}

fn proposal(source: &str, changes: Vec<RevisionChange>) -> RevisionProposal {
    RevisionProposal::validate(source, SourceSnapshot::new(7, 3), changes, limits())
        .expect("valid revision fixture")
}

fn bounded_limits(max_output_bytes: usize) -> RevisionLimits {
    RevisionLimits {
        max_source_bytes: 4 * 1024,
        max_output_bytes,
        max_replacement_bytes: 4 * 1024,
        max_rationale_bytes: 1024,
        max_changes: 16,
        max_hunks: 32,
    }
}

fn apply_edits(source: &str, edits: &[(ByteRange, &str)]) -> String {
    let mut output = String::new();
    let mut cursor = 0_usize;
    for (range, replacement) in edits {
        let start = range.start as usize;
        let end = range.end as usize;
        output.push_str(&source[cursor..start]);
        output.push_str(replacement);
        cursor = end;
    }
    output.push_str(&source[cursor..]);
    output
}

#[test]
fn reject_all_is_byte_identical_to_the_reviewed_source() {
    let source = "before\n中文 🚀\nafter\n";
    let proposal = proposal(
        source,
        vec![change(
            "replace the heading",
            vec![edit(source, "before", "updated")],
        )],
    );

    assert_eq!(proposal.reject_all(), source);
}

#[test]
fn accepting_one_of_multiple_changes_applies_exactly_that_change() {
    let source = "first\nsecond\nthird\n";
    let proposal = proposal(
        source,
        vec![
            change(
                "revise the first line",
                vec![edit(source, "first", "FIRST")],
            ),
            change(
                "revise the second line",
                vec![edit(source, "second", "SECOND")],
            ),
            change(
                "revise the third line",
                vec![edit(source, "third", "THIRD")],
            ),
        ],
    );

    let composed = proposal
        .compose(&[
            (ChangeId(0), false),
            (ChangeId(1), true),
            (ChangeId(2), false),
        ])
        .expect("known local change IDs compose");
    assert_eq!(composed, "first\nSECOND\nthird\n");
}

#[test]
fn accept_all_is_exactly_the_displayed_final_preview() {
    let source = "alpha\nbeta\ngamma\n";
    let proposed = "ALPHA\nbeta\nGAMMA\n";
    let proposal = proposal(
        source,
        vec![
            change("update alpha", vec![edit(source, "alpha", "ALPHA")]),
            change("update gamma", vec![edit(source, "gamma", "GAMMA")]),
        ],
    );

    assert_eq!(proposal.accept_all(), proposed);
    assert_eq!(proposal.reject_all(), source);
}

#[test]
fn one_change_can_group_inseparable_hunks_without_importing_other_change_bytes() {
    let source = "title\nbody\nfooter\n";
    let proposal = proposal(
        source,
        vec![
            change(
                "the title and body must stay consistent",
                vec![edit(source, "title", "TITLE"), edit(source, "body", "BODY")],
            ),
            change("revise the footer", vec![edit(source, "footer", "FOOTER")]),
        ],
    );

    let grouped = proposal
        .compose(&[(ChangeId(0), true), (ChangeId(1), false)])
        .expect("group decision composes both inseparable hunks");
    assert_eq!(grouped, "TITLE\nBODY\nfooter\n");
    assert!(!grouped.contains("FOOTER"));
}

#[test]
fn source_and_snapshot_are_rechecked_before_composition() {
    let source = "stable source\n";
    let proposal = proposal(
        source,
        vec![change(
            "change the source",
            vec![edit(source, "stable", "changed")],
        )],
    );

    assert!(
        proposal
            .compose_against(
                "source changed before Apply\n",
                SourceSnapshot::new(7, 3),
                &[(ChangeId(0), true)],
            )
            .is_err()
    );
    assert!(
        proposal
            .compose_against(source, SourceSnapshot::new(8, 3), &[(ChangeId(0), true)],)
            .is_err()
    );
}

#[test]
fn overlapping_edits_reject_the_complete_proposal() {
    let source = "abcdef";
    let changes = vec![
        change(
            "first edit",
            vec![RevisionEdit::new(ByteRange::new(1, 4).unwrap(), "bcd", "X")],
        ),
        change(
            "overlapping edit",
            vec![RevisionEdit::new(ByteRange::new(3, 5).unwrap(), "de", "Y")],
        ),
    ];

    assert!(
        RevisionProposal::validate(source, SourceSnapshot::default(), changes, limits()).is_err()
    );
}

#[test]
fn out_of_range_edits_reject_the_complete_proposal() {
    let source = "abcdef";
    let changes = vec![
        change("valid edit", vec![edit(source, "ab", "AB")]),
        change(
            "outside the source",
            vec![RevisionEdit::new(ByteRange::new(5, 8).unwrap(), "f", "F")],
        ),
    ];

    assert!(
        RevisionProposal::validate(source, SourceSnapshot::default(), changes, limits()).is_err()
    );
}

#[test]
fn non_utf8_boundary_edits_reject_the_complete_proposal() {
    let source = "a中文b";
    let changes = vec![
        change("valid edit", vec![edit(source, "a", "A")]),
        change(
            "split a UTF-8 scalar",
            vec![RevisionEdit::new(ByteRange::new(2, 3).unwrap(), "中", "X")],
        ),
    ];

    assert!(
        RevisionProposal::validate(source, SourceSnapshot::default(), changes, limits()).is_err()
    );
}

#[test]
fn expected_source_mismatch_rejects_all_changes_before_local_diff() {
    let source = "authoritative bytes\n";
    let start = source.find("authoritative").unwrap() as u64;
    let changes = vec![change(
        "provider supplied an untrusted quote",
        vec![RevisionEdit::new(
            ByteRange::new(start, start + "authoritative".len() as u64).unwrap(),
            "provider guessed this text",
            "replacement",
        )],
    )];

    assert!(
        RevisionProposal::validate(source, SourceSnapshot::default(), changes, limits()).is_err()
    );
}

#[test]
fn one_oversized_change_rejects_the_entire_mixed_proposal() {
    let source = "keep\nreplace\n";
    let oversized = "x".repeat(8 * 1024 * 1024);
    let changes = vec![
        change("small valid edit", vec![edit(source, "keep", "KEEP")]),
        change(
            "unbounded output",
            vec![edit(source, "replace", &oversized)],
        ),
    ];

    assert!(
        RevisionProposal::validate(source, SourceSnapshot::default(), changes, limits()).is_err()
    );
}

#[test]
fn validation_rejects_a_subset_that_can_exceed_the_output_bound() {
    let source = "a".repeat(100);
    let growth = "x".repeat(50);
    let changes = vec![
        change(
            "grow the first byte",
            vec![RevisionEdit::new(
                ByteRange::new(0, 1).unwrap(),
                "a",
                growth,
            )],
        ),
        change(
            "remove the remaining bytes",
            vec![RevisionEdit::new(
                ByteRange::new(1, 100).unwrap(),
                &source[1..],
                "",
            )],
        ),
    ];

    assert!(
        RevisionProposal::validate(
            &source,
            SourceSnapshot::default(),
            changes,
            bounded_limits(100),
        )
        .is_err()
    );
}

#[test]
fn an_empty_proposal_is_valid_when_reject_all_fits_the_output_bound() {
    let source = "unchanged source";
    let proposal = RevisionProposal::validate(
        source,
        SourceSnapshot::default(),
        Vec::new(),
        bounded_limits(source.len()),
    )
    .expect("no safe change is a valid empty proposal");

    assert_eq!(proposal.reject_all(), source);
    assert_eq!(proposal.accept_all(), source);
    assert_eq!(proposal.compose(&[]).unwrap(), source);
}

#[test]
fn an_empty_proposal_is_rejected_when_reject_all_would_exceed_the_bound() {
    let source = "four";
    assert!(
        RevisionProposal::validate(
            source,
            SourceSnapshot::default(),
            Vec::new(),
            bounded_limits(3),
        )
        .is_err()
    );
}

#[test]
fn no_op_edits_are_malformed_even_when_the_source_is_valid() {
    let source = "same source";
    let changes = vec![change(
        "a provider no-op",
        vec![edit(source, "same", "same")],
    )];

    assert!(
        RevisionProposal::validate(source, SourceSnapshot::default(), changes, limits(),).is_err()
    );
}

#[test]
fn insertion_edits_at_valid_boundaries_preserve_exact_bytes() {
    let source = "中🚀文";
    let changes = vec![
        change(
            "insert at the beginning",
            vec![RevisionEdit::new(ByteRange::empty(0), "", "A")],
        ),
        change(
            "insert between scalars",
            vec![RevisionEdit::new(
                ByteRange::empty("中".len() as u64),
                "",
                "B",
            )],
        ),
        change(
            "insert at the end",
            vec![RevisionEdit::new(
                ByteRange::empty(source.len() as u64),
                "",
                "C",
            )],
        ),
    ];
    let proposal = proposal(source, changes);

    assert_eq!(proposal.accept_all(), "A中B🚀文C");
    assert_eq!(proposal.reject_all(), source);
}

#[test]
fn omitted_decisions_reject_and_duplicate_or_unknown_ids_fail_closed() {
    let source = "ab";
    let proposal = proposal(
        source,
        vec![
            change("uppercase a", vec![edit(source, "a", "A")]),
            change("uppercase b", vec![edit(source, "b", "B")]),
        ],
    );

    assert_eq!(proposal.compose(&[]).unwrap(), source);
    assert!(
        proposal
            .compose(&[(ChangeId(0), true), (ChangeId(0), false)])
            .is_err()
    );
    assert!(proposal.compose(&[(ChangeId(99), true)]).is_err());
}

#[test]
fn an_oversized_decision_list_is_rejected_before_decision_storage() {
    let source = "a";
    let proposal = proposal(
        source,
        vec![change("uppercase a", vec![edit(source, "a", "A")])],
    );
    let decisions = vec![(ChangeId(0), true); 2];

    assert!(proposal.compose(&decisions).is_err());
}

#[test]
fn unicode_crlf_frontmatter_fence_and_link_offsets_remain_exact() {
    let source = "---\r\ntitle: 原文\r\n---\r\n# 标题 🚀\r\n\r\n[链接](https://example.com)\r\n\r\n```rust\r\nlet value = 1;\r\n```\r\n";
    let changes = vec![
        change(
            "translate frontmatter title",
            vec![edit(source, "原文", "更新")],
        ),
        change("revise heading", vec![edit(source, "标题 🚀", "标题 🧪")]),
        change("rename link text", vec![edit(source, "链接", "新链接")]),
        change(
            "update fenced source",
            vec![edit(source, "let value = 1;", "let value = 2;")],
        ),
    ];
    let expected = "---\r\ntitle: 更新\r\n---\r\n# 标题 🧪\r\n\r\n[新链接](https://example.com)\r\n\r\n```rust\r\nlet value = 2;\r\n```\r\n";
    let proposal = proposal(source, changes);

    assert_eq!(proposal.accept_all(), expected);
    assert_eq!(proposal.reject_all(), source);
}

#[test]
fn deterministic_randomized_valid_unicode_edits_are_stable_and_complete() {
    for case in 0..64_u64 {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64 ^ case;
        let source: String = (0..32).map(|_| next_scalar(&mut seed)).collect();
        let boundaries: Vec<usize> = source
            .char_indices()
            .map(|(index, _)| index)
            .chain(std::iter::once(source.len()))
            .collect();
        let positions = [3_usize, 12, 22];
        let mut changes = Vec::with_capacity(positions.len());
        let mut replacements = Vec::with_capacity(positions.len());
        for position in positions {
            let start = boundaries[position];
            let end = boundaries[position + 1];
            let expected = &source[start..end];
            let mut replacement: String = (0..(1 + (next_u64(&mut seed) % 3)))
                .map(|_| next_scalar(&mut seed))
                .collect();
            if replacement == expected {
                replacement.push(next_scalar(&mut seed));
            }
            replacements.push((
                ByteRange::new(start as u64, end as u64).unwrap(),
                replacement.clone(),
            ));
            changes.push(change(
                "deterministic unicode edit",
                vec![RevisionEdit::new(
                    ByteRange::new(start as u64, end as u64).unwrap(),
                    expected,
                    replacement,
                )],
            ));
        }

        let expected: Vec<(ByteRange, &str)> = replacements
            .iter()
            .map(|(range, replacement)| (*range, replacement.as_str()))
            .collect();
        let proposed = apply_edits(&source, &expected);
        let first = proposal(&source, changes.clone());
        let second = proposal(&source, changes);
        let decisions: Vec<(ChangeId, bool)> =
            (0..3).map(|index| (ChangeId(index), true)).collect();

        assert_eq!(first.accept_all(), proposed);
        assert_eq!(first.reject_all(), source);
        assert_eq!(first.compose(&decisions).unwrap(), proposed);
        assert_eq!(first.hunks().len(), second.hunks().len());
        assert_eq!(second.accept_all(), proposed);
    }
}

fn next_u64(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *seed
}

fn next_scalar(seed: &mut u64) -> char {
    const POOL: &[char] = &['a', 'b', '你', '好', '界', '🚀', '🧪', 'e', '\u{301}'];
    POOL[(next_u64(seed) as usize) % POOL.len()]
}
