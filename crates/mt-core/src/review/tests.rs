use super::*;

fn sections() -> ReviewSections {
    ReviewSections {
        stated_goal: "make the request testable".into(),
        relevant_context: vec!["the document is a prompt".into()],
        constraints: vec!["do not mutate source".into()],
        non_goals: vec!["do not run the prompt".into()],
        expected_deliverable: "a bounded implementation".into(),
        success_evidence: vec!["focused tests pass".into()],
        inferred_assumptions: vec!["the caller owns provider setup".into()],
        unresolved_decisions: vec!["which model is configured".into()],
    }
}

fn output(scope: ReviewScope, anchor: SourceAnchor) -> ReviewModelOutput {
    ReviewModelOutput {
        schema_version: REVIEW_SCHEMA_VERSION.to_owned(),
        scope,
        understood_intent: sections(),
        findings: vec![Finding::source("the source says this", anchor)],
        clarification_questions: vec![ClarificationQuestion::new(
            "Which target should be prioritized?",
            ClarificationPriority::High,
        )],
    }
}

fn provider_document_finding(
    scope: ReviewScope,
    kind: &str,
    text: &str,
    anchor: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "schema_version": REVIEW_SCHEMA_VERSION,
        "scope": scope,
        "understood_intent": {
            "stated_goal": "review the source",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a review",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [{
            "kind": kind,
            "text": text,
            "anchor": anchor
        }],
        "clarification_questions": []
    })
}

#[test]
fn selection_request_marks_missing_context_and_freezes_bytes() {
    let text = "prefix\n中文 selection\nsuffix";
    let start = text.find("中文").unwrap() as u64;
    let end = (text.find("selection").unwrap() + "selection".len()) as u64;
    let request = ReviewRequest::selection(
        ArtifactLens::Prompt,
        text,
        ByteRange::new(start, end).unwrap(),
        SourceSnapshot::new(7, 2),
    )
    .unwrap();
    assert!(request.scope.missing_context());
    assert_eq!(request.outbound_text(), Some("中文 selection"));
}

#[test]
fn result_rejects_anchor_outside_selection() {
    let text = "before\nselected\nafter";
    let start = text.find("selected").unwrap() as u64;
    let end = start + "selected".len() as u64;
    let request = ReviewRequest::selection(
        ArtifactLens::Prompt,
        text,
        ByteRange::new(start, end).unwrap(),
        SourceSnapshot::default(),
    )
    .unwrap();
    let result = output(
        request.scope,
        SourceAnchor::document(SourceLocation::bytes(0, 6)),
    );
    assert!(matches!(
        result.validate_against(&request),
        Err(ReviewValidationError::AnchorOutsideSelection)
    ));
}

#[test]
fn selection_ending_at_a_newline_does_not_include_the_next_line() {
    let request = ReviewRequest::selection(
        ArtifactLens::Prompt,
        "a\nb",
        ByteRange::new(0, 2).unwrap(),
        SourceSnapshot::default(),
    )
    .unwrap();
    let result = output(
        request.scope,
        SourceAnchor::document(SourceLocation::lines(2, 2)),
    );

    assert!(matches!(
        result.validate_against(&request),
        Err(ReviewValidationError::AnchorOutsideSelection)
    ));
}

#[test]
fn output_decode_is_strict_and_caps_questions() {
    let request =
        ReviewRequest::document(ArtifactLens::Prompt, "source", SourceSnapshot::default()).unwrap();
    let json = serde_json::json!({
        "schema_version": REVIEW_SCHEMA_VERSION,
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": "review the source",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a review",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [{
            "kind": "source",
            "text": "the evidence is present",
            "anchor": {"kind": "document_quote", "quote": "source"}
        }],
        "clarification_questions": [{
            "question": "Which target should be prioritized?",
            "priority": "high",
            "impact": null
        }]
    });
    let decoded = ReviewModelOutput::decode_json(&json.to_string(), &request).unwrap();
    assert_eq!(decoded.clarification_questions.len(), 1);

    let mut value = json.clone();
    value["unexpected"] = serde_json::json!(true);
    assert!(ReviewModelOutput::decode_json(&value.to_string(), &request).is_err());

    let mut aliased_field = json.clone();
    let stated_goal = aliased_field["understood_intent"]
        .as_object_mut()
        .unwrap()
        .remove("stated_goal")
        .unwrap();
    aliased_field["understood_intent"]["goal"] = stated_goal;
    assert!(ReviewModelOutput::decode_json(&aliased_field.to_string(), &request).is_err());

    let mut missing_nullable_field = json.clone();
    missing_nullable_field["clarification_questions"][0]
        .as_object_mut()
        .unwrap()
        .remove("impact");
    assert!(ReviewModelOutput::decode_json(&missing_nullable_field.to_string(), &request).is_err());

    let mut unsupported_anchor = json;
    unsupported_anchor["findings"][0]["anchor"] = serde_json::json!({
        "kind": "document_range",
        "start_byte": 0,
        "end_byte": 1,
    });
    assert!(ReviewModelOutput::decode_json(&unsupported_anchor.to_string(), &request).is_err());

    let mut too_many = output(
        ReviewScope::Document,
        SourceAnchor::document(SourceLocation::bytes(0, 1)),
    );
    too_many.clarification_questions = (0..=MAX_CLARIFICATION_QUESTIONS)
        .map(|_| ClarificationQuestion::new("question", ClarificationPriority::Low))
        .collect();
    assert!(matches!(
        too_many.validate_shape(),
        Err(ReviewValidationError::TooManyClarificationQuestions { .. })
    ));
}

#[test]
fn structured_output_bounds_cover_domain_and_wire_validation() {
    let request =
        ReviewRequest::document(ArtifactLens::Prompt, "source", SourceSnapshot::default()).unwrap();
    let response = serde_json::json!({
        "schema_version": REVIEW_SCHEMA_VERSION,
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": "review the source",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a review",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [],
        "clarification_questions": []
    });

    let mut oversized_text = response.clone();
    oversized_text["understood_intent"]["stated_goal"] =
        serde_json::json!("x".repeat(MAX_REVIEW_GENERATED_TEXT_BYTES + 1));
    let error = ReviewModelOutput::decode(&oversized_text.to_string(), &request).unwrap_err();
    assert!(matches!(
        error,
        ReviewDecodeError::Validation(ReviewValidationError::TextTooLarge {
            field: "understood_intent.stated_goal",
            byte_size,
            limit: MAX_REVIEW_GENERATED_TEXT_BYTES,
        }) if byte_size == MAX_REVIEW_GENERATED_TEXT_BYTES + 1
    ));
    assert!(!error.to_string().contains("xxxxxxxx"));

    let mut oversized_list = response.clone();
    oversized_list["understood_intent"]["relevant_context"] = serde_json::json!(
        (0..=MAX_REVIEW_INTENT_LIST_ENTRIES)
            .map(|index| format!("context {index}"))
            .collect::<Vec<_>>()
    );
    let error = ReviewModelOutput::decode(&oversized_list.to_string(), &request).unwrap_err();
    assert!(matches!(
        error,
        ReviewDecodeError::Validation(ReviewValidationError::TooManyIntentListEntries {
            field: "understood_intent.relevant_context",
            count,
            max: MAX_REVIEW_INTENT_LIST_ENTRIES,
        }) if count == MAX_REVIEW_INTENT_LIST_ENTRIES + 1
    ));

    let mut oversized_findings = response;
    oversized_findings["findings"] = serde_json::json!(
        (0..=MAX_REVIEW_FINDINGS)
            .map(|_| serde_json::json!({
                "kind": "inference",
                "text": "inference",
                "anchor": {"kind": "document_wide"}
            }))
            .collect::<Vec<_>>()
    );
    let error = ReviewModelOutput::decode(&oversized_findings.to_string(), &request).unwrap_err();
    assert!(matches!(
        error,
        ReviewDecodeError::Validation(ReviewValidationError::TooManyFindings {
            count,
            max: MAX_REVIEW_FINDINGS,
        }) if count == MAX_REVIEW_FINDINGS + 1
    ));

    let mut direct = output(
        ReviewScope::Document,
        SourceAnchor::document(SourceLocation::bytes(0, 6)),
    );
    direct.understood_intent.relevant_context = (0..=MAX_REVIEW_INTENT_LIST_ENTRIES)
        .map(|index| format!("context {index}").into())
        .collect();
    assert!(matches!(
        direct.validate_shape(),
        Err(ReviewValidationError::TooManyIntentListEntries {
            field: "understood_intent.relevant_context",
            ..
        })
    ));
    direct.understood_intent.relevant_context.clear();
    direct.findings = (0..=MAX_REVIEW_FINDINGS)
        .map(|_| Finding::inference("inference", SourceAnchor::DocumentWide))
        .collect();
    assert!(matches!(
        direct.validate_shape(),
        Err(ReviewValidationError::TooManyFindings { .. })
    ));
}

#[test]
fn source_quote_limit_is_larger_than_generated_text_and_is_enforced() {
    const {
        assert!(MAX_REVIEW_SOURCE_QUOTE_BYTES > MAX_REVIEW_GENERATED_TEXT_BYTES);
    }
    let source = "q".repeat(MAX_REVIEW_SOURCE_QUOTE_BYTES);
    let request = ReviewRequest::document(
        ArtifactLens::Prompt,
        source.clone(),
        SourceSnapshot::default(),
    )
    .unwrap();
    let response = provider_document_finding(
        request.scope,
        "source",
        "short generated label",
        serde_json::json!({"kind": "document_quote", "quote": source}),
    );
    let decoded = ReviewModelOutput::decode(&response.to_string(), &request).unwrap();
    assert_eq!(
        decoded.findings[0].text.as_str().len(),
        MAX_REVIEW_SOURCE_QUOTE_BYTES
    );

    let oversized_quote = "q".repeat(MAX_REVIEW_SOURCE_QUOTE_BYTES + 1);
    let oversized_request = ReviewRequest::document(
        ArtifactLens::Prompt,
        oversized_quote.clone(),
        SourceSnapshot::default(),
    )
    .unwrap();
    let response = provider_document_finding(
        oversized_request.scope,
        "source",
        "short generated label",
        serde_json::json!({"kind": "document_quote", "quote": oversized_quote}),
    );
    let error = ReviewModelOutput::decode(&response.to_string(), &oversized_request).unwrap_err();
    assert!(matches!(
        error,
        ReviewDecodeError::Validation(ReviewValidationError::TextTooLarge {
            field: "finding.anchor.quote",
            byte_size,
            limit: MAX_REVIEW_SOURCE_QUOTE_BYTES,
        }) if byte_size == MAX_REVIEW_SOURCE_QUOTE_BYTES + 1
    ));
    assert!(!error.to_string().contains("qqqq"));
}

#[test]
fn direct_serde_decode_rejects_renderable_review_values() {
    let request =
        ReviewRequest::document(ArtifactLens::Prompt, "source", SourceSnapshot::default()).unwrap();
    let output = output(
        ReviewScope::Document,
        SourceAnchor::document(SourceLocation::bytes(0, 6)),
    );
    let output_json = serde_json::to_string(&output).unwrap();
    assert!(serde_json::from_str::<ReviewModelOutput>(&output_json).is_err());

    let result = ReviewResult::ready(&request, output).unwrap();
    let result_json = serde_json::to_string(&result).unwrap();
    assert!(serde_json::from_str::<ReviewResult>(&result_json).is_err());
}

#[test]
fn provider_quote_anchors_are_derived_from_the_frozen_source() {
    let source = "before\nunique\nquoted evidence\nafter";
    let request =
        ReviewRequest::document(ArtifactLens::Prompt, source, SourceSnapshot::default()).unwrap();
    let response = serde_json::json!({
        "schema_version": REVIEW_SCHEMA_VERSION,
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": "review the source",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a review",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [{
            "kind": "source",
            "text": "the evidence is present",
            "anchor": {"kind": "document_quote", "quote": "unique quoted evidence"}
        }],
        "clarification_questions": []
    });

    let decoded = ReviewModelOutput::decode(&response.to_string(), &request).unwrap();
    let start = source.find("unique").unwrap() as u64;
    assert_eq!(
        decoded.findings[0].anchor,
        SourceAnchor::document(SourceLocation::bytes(
            start,
            start + "unique\nquoted evidence".len() as u64
        ))
    );
    assert_eq!(decoded.findings[0].text.as_str(), "unique\nquoted evidence");
}

#[test]
fn source_finding_discards_provider_paraphrase_for_the_frozen_quote() {
    let request = ReviewRequest::document(
        ArtifactLens::Prompt,
        "actual source statement",
        SourceSnapshot::default(),
    )
    .unwrap();
    let response = provider_document_finding(
        request.scope,
        "source",
        "provider paraphrase",
        serde_json::json!({
            "kind": "document_quote",
            "quote": "actual source statement"
        }),
    );

    let decoded = ReviewModelOutput::decode(&response.to_string(), &request).unwrap();
    assert_eq!(decoded.findings[0].text.as_str(), "actual source statement");
}

#[test]
fn source_statement_finding_recovers_original_folded_whitespace() {
    let request = ReviewRequest::document(
        ArtifactLens::Prompt,
        "actual\n  source statement",
        SourceSnapshot::default(),
    )
    .unwrap();
    let response = provider_document_finding(
        request.scope,
        "source_statement",
        "normalized by provider",
        serde_json::json!({
            "kind": "document_quote",
            "quote": "actual source statement"
        }),
    );

    let decoded = ReviewModelOutput::decode(&response.to_string(), &request).unwrap();
    assert_eq!(
        decoded.findings[0].text.as_str(),
        "actual\n  source statement"
    );
}

#[test]
fn inference_finding_keeps_provider_text() {
    let request = ReviewRequest::document(
        ArtifactLens::Prompt,
        "actual source statement",
        SourceSnapshot::default(),
    )
    .unwrap();
    let response = provider_document_finding(
        request.scope,
        "inference",
        "provider inference",
        serde_json::json!({
            "kind": "document_quote",
            "quote": "actual source statement"
        }),
    );

    let decoded = ReviewModelOutput::decode(&response.to_string(), &request).unwrap();
    assert_eq!(decoded.findings[0].text.as_str(), "provider inference");
}

#[test]
fn source_finding_rejects_document_wide_anchor() {
    let request = ReviewRequest::document(
        ArtifactLens::Prompt,
        "actual source statement",
        SourceSnapshot::default(),
    )
    .unwrap();
    let response = provider_document_finding(
        request.scope,
        "source",
        "provider paraphrase",
        serde_json::json!({"kind": "document_wide"}),
    );

    assert!(matches!(
        ReviewModelOutput::decode(&response.to_string(), &request),
        Err(ReviewDecodeError::Validation(
            ReviewValidationError::SourceFindingRequiresQuote
        ))
    ));
}

#[test]
fn provider_quote_anchors_include_their_bounded_source_paragraph() {
    let source = "before\n\ncontext before proof\nunique proof\ncontext after proof\n\nafter";
    let request =
        ReviewRequest::document(ArtifactLens::Prompt, source, SourceSnapshot::default()).unwrap();
    let response = serde_json::json!({
        "schema_version": REVIEW_SCHEMA_VERSION,
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": "review the source",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a review",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [{
            "kind": "source",
            "text": "the proof is present",
            "anchor": {"kind": "document_quote", "quote": "unique proof"}
        }],
        "clarification_questions": []
    });

    let decoded = ReviewModelOutput::decode(&response.to_string(), &request).unwrap();
    let start = source.find("context before proof").unwrap() as u64;
    let end = source.find("\n\nafter").unwrap() as u64;
    assert_eq!(
        decoded.findings[0].anchor,
        SourceAnchor::document(SourceLocation::bytes(start, end))
    );
}

#[test]
fn provider_quote_anchors_reject_absent_ambiguous_and_outside_selection_quotes() {
    let source = "repeat\nselected only\nrepeat";
    let document =
        ReviewRequest::document(ArtifactLens::Prompt, source, SourceSnapshot::default()).unwrap();
    let selection_start = source.find("selected").unwrap() as u64;
    let selection = ReviewRequest::selection(
        ArtifactLens::Prompt,
        source,
        ByteRange::new(
            selection_start,
            selection_start + "selected only".len() as u64,
        )
        .unwrap(),
        SourceSnapshot::default(),
    )
    .unwrap();
    let wire = |scope: ReviewScope, quote: &str| {
        serde_json::json!({
            "schema_version": REVIEW_SCHEMA_VERSION,
            "scope": scope,
            "understood_intent": {
                "stated_goal": "review the source",
                "relevant_context": [],
                "constraints": [],
                "non_goals": [],
                "expected_deliverable": "a review",
                "success_evidence": [],
                "inferred_assumptions": [],
                "unresolved_decisions": []
            },
            "findings": [{
                "kind": "source",
                "text": "the evidence is present",
                "anchor": {"kind": "document_quote", "quote": quote}
            }],
            "clarification_questions": []
        })
    };

    assert!(matches!(
        ReviewModelOutput::decode(&wire(document.scope, "missing").to_string(), &document),
        Err(ReviewDecodeError::Validation(
            ReviewValidationError::AnchorQuoteAbsent
        ))
    ));
    assert!(matches!(
        ReviewModelOutput::decode(&wire(document.scope, "repeat").to_string(), &document),
        Err(ReviewDecodeError::Validation(
            ReviewValidationError::AnchorQuoteAmbiguous
        ))
    ));
    assert!(matches!(
        ReviewModelOutput::decode(&wire(selection.scope, "repeat").to_string(), &selection),
        Err(ReviewDecodeError::Validation(
            ReviewValidationError::AnchorQuoteAbsent
        ))
    ));

    let exact_and_folded = ReviewRequest::document(
        ArtifactLens::Prompt,
        "evidence quote\nevidence   quote",
        SourceSnapshot::default(),
    )
    .unwrap();
    let decoded = ReviewModelOutput::decode(
        &wire(exact_and_folded.scope, "evidence quote").to_string(),
        &exact_and_folded,
    )
    .unwrap();
    assert_eq!(
        decoded.findings[0].anchor,
        SourceAnchor::document(SourceLocation::bytes(0, "evidence quote".len() as u64))
    );

    let folded_overlap =
        ReviewRequest::document(ArtifactLens::Prompt, "a  a  a", SourceSnapshot::default())
            .unwrap();
    assert!(matches!(
        ReviewModelOutput::decode(
            &wire(folded_overlap.scope, "a a").to_string(),
            &folded_overlap,
        ),
        Err(ReviewDecodeError::Validation(
            ReviewValidationError::AnchorQuoteAmbiguous
        ))
    ));

    let overlapping =
        ReviewRequest::document(ArtifactLens::Prompt, "aaaa", SourceSnapshot::default()).unwrap();
    assert!(matches!(
        ReviewModelOutput::decode(&wire(overlapping.scope, "aaa").to_string(), &overlapping),
        Err(ReviewDecodeError::Validation(
            ReviewValidationError::AnchorQuoteAmbiguous
        ))
    ));
}

#[test]
fn provider_quote_anchors_require_an_included_utf8_skill_file() {
    let package = SkillPackage::new(
        vec![SkillPackageFile::text("SKILL.md", "unique package evidence", "entry").unwrap()],
        Vec::new(),
    )
    .unwrap();
    let request = ReviewRequest::agent_skill(package, SourceSnapshot::default()).unwrap();
    let response = serde_json::json!({
        "schema_version": REVIEW_SCHEMA_VERSION,
        "scope": {"kind": "agent_skill_package"},
        "understood_intent": {
            "stated_goal": "review the skill",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a review",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [{
            "kind": "source",
            "text": "the evidence is present",
            "anchor": {
                "kind": "agent_skill_file_quote",
                "path": "SKILL.md",
                "quote": "unique package evidence"
            }
        }],
        "clarification_questions": []
    });

    let decoded = ReviewModelOutput::decode(&response.to_string(), &request).unwrap();
    assert_eq!(
        decoded.findings[0].anchor,
        SourceAnchor::agent_skill_file(
            "SKILL.md",
            SourceLocation::bytes(0, "unique package evidence".len() as u64)
        )
        .unwrap()
    );
}

#[test]
fn stale_result_keeps_output_but_changes_status() {
    let request =
        ReviewRequest::document(ArtifactLens::Prompt, "source", SourceSnapshot::new(1, 1)).unwrap();
    let output = output(
        ReviewScope::Document,
        SourceAnchor::document(SourceLocation::bytes(0, 6)),
    );
    let result = ReviewResult::ready(&request, output)
        .unwrap()
        .with_current_snapshot(SourceSnapshot::new(2, 1));
    assert_eq!(result.status, ReviewStatus::Stale);
    assert!(result.output.is_some());
}

#[test]
fn raw_binary_requires_a_digest_that_matches_the_bytes() {
    let bytes = b"raw bytes".to_vec();
    let digest = "9ab366ad455508d5f47b0128d7d243a2c0e4f5ce399b5f85cd10b343e745a4dc";
    assert!(
        SkillPackageFile::binary_raw("asset.bin", bytes.clone(), digest, "explicitly selected",)
            .is_ok()
    );
    assert!(matches!(
        SkillPackageFile::binary_raw(
            "asset.bin",
            bytes,
            "0000000000000000000000000000000000000000000000000000000000000000",
            "explicitly selected",
        )
        .unwrap_err(),
        SkillPackageError::InvalidSha256
    ));
}

#[test]
fn skill_package_deserialization_rejects_noncanonical_file_order() {
    let unsorted = SkillPackage {
        files: vec![
            SkillPackageFile::text("b.md", "B", "supporting file").unwrap(),
            SkillPackageFile::text("a.md", "A", "supporting file").unwrap(),
        ],
        omissions: Vec::new(),
    };
    assert!(matches!(
        unsorted.validate(),
        Err(SkillPackageError::NonCanonicalOrder)
    ));

    let request = serde_json::json!({
        "lens": "agent_skill",
        "scope": {"kind": "agent_skill_package"},
        "source": {
            "kind": "agent_skill_package",
            "package": unsorted,
        },
        "snapshot": {"revision": 0, "source_generation": 0},
    });
    let error = ReviewRequest::decode_json(&request.to_string()).unwrap_err();
    assert_eq!(
        error,
        ReviewDecodeError::Serde(serde_json::error::Category::Data)
    );
}

#[test]
fn skill_package_is_sorted_and_framed_without_following_symlinks() {
    let files = vec![
        SkillPackageFile::text("b.md", "B", "supporting file").unwrap(),
        SkillPackageFile::text("SKILL.md", "A", "entry file").unwrap(),
    ];
    let omissions =
        vec![SkillPackageOmission::symlink("link.md", "symbolic link omitted").unwrap()];
    let package = SkillPackage::new(files, omissions).unwrap();
    assert_eq!(package.files()[0].path, "SKILL.md");
    assert!(package.is_partial());
    let frames = package.source_frames();
    assert_eq!(frames[0].path(), "SKILL.md");
    let bytes = package.framed_bytes().expect("frame the package");
    assert_eq!(&bytes[..8], &(8_u64.to_be_bytes()));
    assert_eq!(
        u64::from_be_bytes(bytes[8 + 8..8 + 8 + 8].try_into().unwrap()),
        1
    );
}

#[test]
fn a_path_mutated_after_construction_frames_as_an_error_not_a_panic() {
    let mut package = SkillPackage::new(
        vec![SkillPackageFile::text("SKILL.md", "hello", "entry").unwrap()],
        Vec::new(),
    )
    .unwrap();
    package.files[0].path = "../notes.md".to_owned();
    assert_eq!(
        package.framed_bytes(),
        Err(SkillPackageError::InvalidRelativePath)
    );
}

#[test]
fn package_anchor_must_name_an_included_file() {
    let package = SkillPackage::new(
        vec![SkillPackageFile::text("SKILL.md", "hello", "entry").unwrap()],
        Vec::new(),
    )
    .unwrap();
    let request = ReviewRequest::agent_skill(package, SourceSnapshot::default()).unwrap();
    let anchor = SourceAnchor::agent_skill_file("missing.md", SourceLocation::bytes(0, 1)).unwrap();
    let result = output(ReviewScope::AgentSkillPackage, anchor);
    assert!(matches!(
        result.validate_against(&request),
        Err(ReviewValidationError::AnchorPathNotInPackage(_))
    ));
}
