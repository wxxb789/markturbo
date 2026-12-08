use std::{collections::BTreeMap, fs, path::PathBuf};

use mt_core::model::RevisionRequestBinding;
use mt_core::review::provider::{
    RevisionAnswer, RevisionAnswers, decode_review_output_capture, decode_revision_capture,
};
use mt_core::review::revision::ChangeId;
use mt_core::review::{
    ArtifactLens, ByteRange, ClarificationPriority, ClarificationQuestion, Finding,
    ReviewModelOutput, ReviewRequest, ReviewScope, ReviewSections, SourceAnchor, SourceSnapshot,
    StructuredText,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::capture::{
    CorpusArtifact, CorpusArtifactFile, ParsedCapture, corpus_artifact_files_digest, parse_capture,
    request_artifact_binding,
};
use super::decisions::{ParsedDecisions, read_decisions_for_captures};
use super::io_guard::{
    read_private_file, reject_unsafe_path_from, repository_root, repository_root_from_manifest,
};
use super::receipt::{build_receipt, proposal_digest};
use super::{CORPUS_VERSION, MAX_DECISION_BYTES};

fn review_output(scope: ReviewScope) -> ReviewModelOutput {
    ReviewModelOutput {
        schema_version: "review-v1".to_owned(),
        scope,
        understood_intent: ReviewSections {
            stated_goal: StructuredText::from("goal"),
            relevant_context: Vec::new(),
            constraints: Vec::new(),
            non_goals: Vec::new(),
            expected_deliverable: StructuredText::from("deliverable"),
            success_evidence: Vec::new(),
            inferred_assumptions: Vec::new(),
            unresolved_decisions: Vec::new(),
        },
        findings: if matches!(scope, ReviewScope::Document) {
            vec![Finding::inference("inert", SourceAnchor::DocumentWide)]
        } else {
            Vec::new()
        },
        clarification_questions: Vec::<ClarificationQuestion>::new(),
    }
}

fn revision_response(groups: Value) -> String {
    json!({
        "schema_version": "revision-v1",
        "groups": groups,
        "question_coverage": [],
    })
    .to_string()
}

fn revision_question_id(question: &str, question_index: usize, priority: u8) -> String {
    let mut digest = Sha256::new();
    digest.update(b"markturbo-revision-question-v1\0");
    digest.update((question_index as u64).to_be_bytes());
    digest.update(question.as_bytes());
    digest.update([priority]);
    digest.update([0]);
    mt_core::hex::encode(&digest.finalize())
}

fn revision_response_with_question(groups: Value, status: Value) -> String {
    json!({
        "schema_version": "revision-v1",
        "groups": groups,
        "question_coverage": [{
            "question_index": 0,
            "question_id": revision_question_id("question", 0, 1),
            "status": status,
        }],
    })
    .to_string()
}

fn document_capture_with_parts(
    source: &str,
    response: String,
    output: ReviewModelOutput,
    answers: RevisionAnswers,
) -> ParsedCapture {
    let request =
        ReviewRequest::document(ArtifactLens::Prompt, source, SourceSnapshot::default()).unwrap();
    let revision = decode_revision_capture(&request, &output, &answers, &response).unwrap();
    let file_path = "evaluation/goal-01/task-prompts/01-upgrade-gpui-without-regression.md";
    let file = CorpusArtifactFile {
        path: file_path.to_owned(),
        sha256: mt_core::hex::sha256(source.as_bytes()),
        byte_count: source.len() as u64,
    };
    let mut corpus_artifact = CorpusArtifact {
        artifact_id: "TP-01".to_owned(),
        path: file_path.to_owned(),
        lens: "Task prompt".to_owned(),
        sha256: "0".repeat(64),
        byte_count: source.len() as u64,
        files: vec![file],
    };
    corpus_artifact.sha256 = corpus_artifact_files_digest(&corpus_artifact.files).unwrap();
    let (request_artifact_sha256, request_artifact_byte_count) =
        request_artifact_binding(&request, &corpus_artifact, revision.proposal().source()).unwrap();
    ParsedCapture {
        corpus_version: CORPUS_VERSION.to_owned(),
        manifest_sha256: "1".repeat(64),
        corpus_artifact,
        request,
        answers,
        raw_revision_response: response,
        revision,
        request_artifact_sha256,
        request_artifact_byte_count,
    }
}

fn document_capture(source: &str, response: String) -> ParsedCapture {
    document_capture_with_parts(
        source,
        response,
        review_output(ReviewScope::Document),
        RevisionAnswers::empty(),
    )
}

fn document_capture_with_question(source: &str, response: String) -> ParsedCapture {
    let mut output = review_output(ReviewScope::Document);
    output.clarification_questions = vec![ClarificationQuestion::new(
        "question",
        ClarificationPriority::High,
    )];
    document_capture_with_parts(
        source,
        response,
        output,
        RevisionAnswers::new(vec![RevisionAnswer::answered("answer")]).unwrap(),
    )
}

fn selection_capture() -> ParsedCapture {
    let source = "prefix\nselected\nsuffix";
    let range = ByteRange::new(7, 15).unwrap();
    let request = ReviewRequest::selection(
        ArtifactLens::Prompt,
        source,
        range,
        SourceSnapshot::default(),
    )
    .unwrap();
    let output = review_output(ReviewScope::selection(range));
    let response = revision_response(json!([
        {
            "rationale": "clarify the selected text",
            "edits": [{
                "range": {"start": 0, "end": 8},
                "expected_source": "selected",
                "replacement": "chosen"
            }]
        }
    ]));
    let answers = RevisionAnswers::empty();
    let revision = decode_revision_capture(&request, &output, &answers, &response).unwrap();
    let file_path = "evaluation/goal-01/task-prompts/selection.md";
    let file = CorpusArtifactFile {
        path: file_path.to_owned(),
        sha256: mt_core::hex::sha256(source.as_bytes()),
        byte_count: source.len() as u64,
    };
    let mut corpus_artifact = CorpusArtifact {
        artifact_id: "TP-SEL-01".to_owned(),
        path: file_path.to_owned(),
        lens: "Task prompt".to_owned(),
        sha256: "0".repeat(64),
        byte_count: source.len() as u64,
        files: vec![file],
    };
    corpus_artifact.sha256 = corpus_artifact_files_digest(&corpus_artifact.files).unwrap();
    let (request_artifact_sha256, request_artifact_byte_count) =
        request_artifact_binding(&request, &corpus_artifact, revision.proposal().source()).unwrap();
    ParsedCapture {
        corpus_version: CORPUS_VERSION.to_owned(),
        manifest_sha256: "1".repeat(64),
        corpus_artifact,
        request,
        answers,
        raw_revision_response: response,
        revision,
        request_artifact_sha256,
        request_artifact_byte_count,
    }
}

fn decision_value(capture: &ParsedCapture, artifact_id: &str) -> Value {
    let receipt = build_receipt(
        std::slice::from_ref(capture),
        &"3".repeat(64),
        &BTreeMap::new(),
    )
    .unwrap();
    let case = &receipt["cases"][artifact_id];
    json!({
        "schema": "markturbo-goal-07-owner-composition-v2",
        "artifact_id": artifact_id,
        "proposal_sha256": case["proposal_sha256"].clone(),
        "editable_source_sha256": case["editable_source_sha256"].clone(),
        "editable_source_byte_count": case["editable_source_byte_count"].clone(),
        "source_binding_sha256": case["source_binding_sha256"].clone(),
        "source_revision": case["source_revision"].clone(),
        "source_generation": case["source_generation"].clone(),
        "artifact_lens_sha256": case["artifact_lens_sha256"].clone(),
        "review_context_sha256": case["review_context_sha256"].clone(),
        "answers_sha256": case["answers_sha256"].clone(),
        "decisions": [{
            "change_id": 0,
            "accepted": true,
            "intent_change_ids": [format!("{artifact_id}-IV-01")]
        }],
    })
}

fn write_temp_decision(value: &Value, label: &str) -> PathBuf {
    // macOS can spell its temporary root through the /var symlink.
    let path = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "markturbo-g07-{label}-{}-{:x}.json",
        std::process::id(),
        Sha256::digest(label.as_bytes())
    ));
    fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap();
    path
}

#[test]
fn malformed_capture_fails_before_revision_decode() {
    assert!(parse_capture(br#"{"schema":"wrong"}"#).is_err());
}

#[test]
fn validated_review_output_capture_round_trips_through_the_production_seam() {
    let request =
        ReviewRequest::document(ArtifactLens::Prompt, "source", SourceSnapshot::default()).unwrap();
    let output = review_output(ReviewScope::Document);
    let serialized = serde_json::to_string(&output).unwrap();
    let decoded = decode_review_output_capture(&serialized, &request).unwrap();
    assert_eq!(decoded, output);
}

#[test]
fn empty_proposal_and_reject_all_are_byte_identical() {
    let capture = document_capture("alpha\r\n世界😀\r\n", revision_response(json!([])));
    let receipt = build_receipt(
        std::slice::from_ref(&capture),
        &"3".repeat(64),
        &BTreeMap::new(),
    )
    .unwrap();
    let case = &receipt["cases"]["TP-01"];
    assert_eq!(case["changes"], json!([]));
    assert_eq!(
        case["reject_all"]["source_sha256"],
        case["reject_all"]["result_sha256"]
    );
    assert_eq!(
        case["reject_all"]["source_byte_count"],
        case["reject_all"]["result_byte_count"]
    );
}

#[test]
fn deletion_and_grouped_multi_hunk_are_recorded_without_content() {
    let source = "one\r\ntwo\r\nthree";
    let response = revision_response(json!([
        {
            "rationale": "remove two and three",
            "edits": [
                {"range": {"start": 5, "end": 8}, "expected_source": "two", "replacement": ""},
                {"range": {"start": 10, "end": 15}, "expected_source": "three", "replacement": "3"}
            ]
        }
    ]));
    let capture = document_capture(source, response);
    let receipt = build_receipt(
        std::slice::from_ref(&capture),
        &"3".repeat(64),
        &BTreeMap::new(),
    )
    .unwrap();
    let case = &receipt["cases"]["TP-01"];
    assert_eq!(case["changes"][0]["hunks"].as_array().unwrap().len(), 2);
    assert_eq!(case["changes"][0]["intent_change_ids"], json!([]));
    assert_eq!(
        case["changes"][0]["hunks"][0]["replacement_byte_count"],
        json!(0)
    );
    assert!(case["changes"][0]["hunks"][0].get("replacement").is_none());
}

#[test]
fn optional_decision_file_only_emits_composed_hashes() {
    let response = revision_response(json!([
        {"rationale": "rename", "edits": [{"range": {"start": 0, "end": 3}, "expected_source": "old", "replacement": "new"}]}
    ]));
    let capture = document_capture("old", response);
    let decisions = ParsedDecisions {
        raw_sha256: "4".repeat(64),
        decision_set_sha256: "5".repeat(64),
        decisions: vec![(ChangeId(0), true)],
        intent_change_ids: BTreeMap::from([(ChangeId(0), Vec::new())]),
    };
    let decisions = BTreeMap::from([("TP-01".to_owned(), decisions)]);
    let receipt = build_receipt(&[capture], &"3".repeat(64), &decisions).unwrap();
    let approved = &receipt["cases"]["TP-01"]["approved_output"];
    assert_eq!(approved["status"], json!("composed"));
    assert_eq!(approved["decision_file_sha256"], json!("4".repeat(64)));
    assert_ne!(approved["result_sha256"], Value::Null);
    assert!(approved.get("intent_judgment").is_none());
}

#[test]
fn receipt_identity_fields_are_copyable_into_owner_decision() {
    let capture = document_capture(
        "old",
        revision_response(json!([
            {"rationale": "rename", "edits": [{"range": {"start": 0, "end": 3}, "expected_source": "old", "replacement": "new"}]}
        ])),
    );
    let receipt = build_receipt(
        std::slice::from_ref(&capture),
        &"3".repeat(64),
        &BTreeMap::new(),
    )
    .unwrap();
    let case = &receipt["cases"]["TP-01"];
    assert_eq!(
        case["editable_source_sha256"],
        json!(mt_core::hex::sha256(b"old"))
    );
    assert_eq!(
        case["source_binding_sha256"],
        json!(mt_core::hex::encode(
            capture.revision.binding().source_sha256()
        ))
    );
    assert_eq!(
        case["review_context_sha256"],
        json!(mt_core::hex::encode(
            capture.revision.binding().review_context_digest()
        ))
    );

    let decision = decision_value(&capture, "TP-01");
    assert_eq!(
        decision["editable_source_sha256"],
        case["editable_source_sha256"]
    );
    assert_eq!(
        decision["source_binding_sha256"],
        case["source_binding_sha256"]
    );
    let path = write_temp_decision(&decision, "receipt-scaffold");
    assert!(
        read_decisions_for_captures(std::slice::from_ref(&path), std::slice::from_ref(&capture))
            .is_ok()
    );
    let _ = fs::remove_file(path);
}

#[test]
fn selection_receipt_identity_can_author_a_valid_decision() {
    let capture = selection_capture();
    let receipt = build_receipt(
        std::slice::from_ref(&capture),
        &"3".repeat(64),
        &BTreeMap::new(),
    )
    .unwrap();
    let case = &receipt["cases"]["TP-SEL-01"];
    assert_eq!(
        case["editable_source_sha256"],
        json!(mt_core::hex::sha256(
            capture.revision.proposal().source().as_bytes()
        ))
    );
    assert_eq!(
        case["source_binding_sha256"],
        json!(mt_core::hex::encode(
            capture.revision.binding().source_sha256()
        ))
    );
    let decision = decision_value(&capture, "TP-SEL-01");
    let path = write_temp_decision(&decision, "selection-receipt-scaffold");
    assert!(
        read_decisions_for_captures(std::slice::from_ref(&path), std::slice::from_ref(&capture))
            .is_ok()
    );
    let _ = fs::remove_file(path);
}

#[test]
fn multiple_decision_files_bind_to_matching_captures() {
    let first = document_capture(
        "old",
        revision_response(json!([
            {"rationale": "rename", "edits": [{"range": {"start": 0, "end": 3}, "expected_source": "old", "replacement": "new"}]}
        ])),
    );
    let mut second = document_capture(
        "two",
        revision_response(json!([
            {"rationale": "rename", "edits": [{"range": {"start": 0, "end": 3}, "expected_source": "two", "replacement": "new"}]}
        ])),
    );
    second.corpus_artifact.artifact_id = "TP-02".to_owned();
    let first_decision_path =
        write_temp_decision(&decision_value(&first, "TP-01"), "first-decision");
    let second_decision_path =
        write_temp_decision(&decision_value(&second, "TP-02"), "second-decision");
    let captures = vec![first, second];
    let decisions = read_decisions_for_captures(
        &[first_decision_path.clone(), second_decision_path.clone()],
        &captures,
    )
    .unwrap();
    let receipt = build_receipt(&captures, &"3".repeat(64), &decisions).unwrap();
    assert_eq!(
        receipt["cases"]["TP-01"]["approved_output"]["status"],
        json!("composed")
    );
    assert_eq!(
        receipt["cases"]["TP-02"]["approved_output"]["status"],
        json!("composed")
    );
    assert_eq!(
        receipt["cases"]["TP-01"]["changes"][0]["intent_change_ids"],
        json!(["TP-01-IV-01"])
    );
    assert_eq!(
        receipt["cases"]["TP-02"]["changes"][0]["intent_change_ids"],
        json!(["TP-02-IV-01"])
    );
    let _ = fs::remove_file(first_decision_path);
    let _ = fs::remove_file(second_decision_path);
}

#[test]
fn missing_duplicate_and_unknown_decision_files_fail_closed() {
    let first = document_capture(
        "old",
        revision_response(json!([
            {"rationale": "rename", "edits": [{"range": {"start": 0, "end": 3}, "expected_source": "old", "replacement": "new"}]}
        ])),
    );
    let mut second = document_capture(
        "two",
        revision_response(json!([
            {"rationale": "rename", "edits": [{"range": {"start": 0, "end": 3}, "expected_source": "two", "replacement": "new"}]}
        ])),
    );
    second.corpus_artifact.artifact_id = "TP-02".to_owned();
    let first_path = write_temp_decision(&decision_value(&first, "TP-01"), "missing-decision");
    let captures = vec![first, second];
    let missing =
        read_decisions_for_captures(std::slice::from_ref(&first_path), &captures).unwrap();
    let receipt = build_receipt(&captures, &"3".repeat(64), &missing).unwrap();
    assert_eq!(
        receipt["cases"]["TP-02"]["approved_output"]["status"],
        json!("not_composed")
    );
    assert!(
        read_decisions_for_captures(&[first_path.clone(), first_path.clone()], &captures).is_err()
    );
    let mut missing_intent = decision_value(&captures[0], "TP-01");
    missing_intent["decisions"][0]
        .as_object_mut()
        .unwrap()
        .remove("intent_change_ids");
    let missing_intent_path = write_temp_decision(&missing_intent, "missing-intent");
    assert!(
        read_decisions_for_captures(std::slice::from_ref(&missing_intent_path), &captures).is_err()
    );
    let mut duplicate_intent = decision_value(&captures[0], "TP-01");
    duplicate_intent["decisions"][0]["intent_change_ids"] = json!(["TP-01-IV-01", "TP-01-IV-01"]);
    let duplicate_intent_path = write_temp_decision(&duplicate_intent, "duplicate-intent");
    assert!(
        read_decisions_for_captures(std::slice::from_ref(&duplicate_intent_path), &captures)
            .is_err()
    );
    let mut invalid_intent = decision_value(&captures[0], "TP-01");
    invalid_intent["decisions"][0]["intent_change_ids"] = json!([42]);
    let invalid_intent_path = write_temp_decision(&invalid_intent, "invalid-intent");
    assert!(
        read_decisions_for_captures(std::slice::from_ref(&invalid_intent_path), &captures).is_err()
    );
    let unknown_value = decision_value(&captures[0], "TP-99");
    let unknown_path = write_temp_decision(&unknown_value, "unknown-decision");
    assert!(read_decisions_for_captures(std::slice::from_ref(&unknown_path), &captures).is_err());
    let _ = fs::remove_file(first_path);
    let _ = fs::remove_file(missing_intent_path);
    let _ = fs::remove_file(duplicate_intent_path);
    let _ = fs::remove_file(invalid_intent_path);
    let _ = fs::remove_file(unknown_path);
}

#[test]
fn owner_decisions_reject_replay_across_question_coverage_metadata() {
    let groups = json!([
        {
            "rationale": "rename",
            "edits": [{
                "range": {"start": 0, "end": 3},
                "expected_source": "old",
                "replacement": "new"
            }]
        }
    ]);
    let represented = document_capture_with_question(
        "old",
        revision_response_with_question(
            groups.clone(),
            json!({"kind": "represented", "change_ids": [0]}),
        ),
    );
    let omitted = document_capture_with_question(
        "old",
        revision_response_with_question(
            groups,
            json!({
                "kind": "intentionally_omitted",
                "reason": "The answered question is intentionally not written."
            }),
        ),
    );
    assert_eq!(
        represented.revision.binding(),
        omitted.revision.binding(),
        "coverage is proposal metadata, not request binding"
    );
    assert_ne!(
        proposal_digest(
            represented.revision.proposal(),
            represented.revision.question_coverage()
        )
        .unwrap(),
        proposal_digest(
            omitted.revision.proposal(),
            omitted.revision.question_coverage()
        )
        .unwrap()
    );

    let path = write_temp_decision(&decision_value(&represented, "TP-01"), "coverage-replay");
    let result = read_decisions_for_captures(std::slice::from_ref(&path), &[omitted]);
    assert!(
        result.is_err(),
        "owner decision must not cross proposal coverage"
    );
    let _ = fs::remove_file(path);
}

#[test]
fn owner_decisions_reject_source_and_request_binding_replay() {
    let capture = document_capture(
        "old",
        revision_response(json!([
            {"rationale": "rename", "edits": [{"range": {"start": 0, "end": 3}, "expected_source": "old", "replacement": "new"}]}
        ])),
    );
    let fields = [
        ("editable_source_sha256", json!("1".repeat(64))),
        (
            "editable_source_byte_count",
            json!(capture.revision.proposal().source().len() + 1),
        ),
        ("source_binding_sha256", json!("5".repeat(64))),
        ("source_revision", json!(1)),
        ("source_generation", json!(1)),
        ("artifact_lens_sha256", json!("2".repeat(64))),
        ("review_context_sha256", json!("3".repeat(64))),
        ("answers_sha256", json!("4".repeat(64))),
    ];
    for (index, (field, value)) in fields.into_iter().enumerate() {
        let mut decision = decision_value(&capture, "TP-01");
        decision[field] = value;
        let path = write_temp_decision(&decision, &format!("binding-replay-{index}"));
        assert!(
            read_decisions_for_captures(
                std::slice::from_ref(&path),
                std::slice::from_ref(&capture)
            )
            .is_err(),
            "owner decision field {field} must remain bound"
        );
        let _ = fs::remove_file(path);
    }
}

#[test]
fn immutable_corpus_guard_uses_manifest_anchor_not_current_directory() {
    let root = repository_root().unwrap();
    let fake_current_dir =
        std::env::temp_dir().join(format!("markturbo-g07-cwd-{}", std::process::id()));
    fs::create_dir_all(&fake_current_dir).unwrap();
    let corpus_path = root
        .join("evaluation")
        .join("goal-01")
        .join("MANIFEST.sha256");
    let result = reject_unsafe_path_from(&corpus_path, "capture input", &fake_current_dir, &root);
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("immutable evaluation corpus"));
    let _ = fs::remove_dir(&fake_current_dir);
}

#[cfg(windows)]
#[test]
fn immutable_corpus_guard_rejects_alternate_case_path() {
    let root = repository_root().unwrap();
    let alternate_case_path = root
        .join("EVALUATION")
        .join("GOAL-01")
        .join("MANIFEST.SHA256");
    let result = reject_unsafe_path_from(
        &alternate_case_path,
        "capture input",
        &std::env::temp_dir(),
        &root,
    );
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("immutable evaluation corpus"));
}

#[test]
fn moved_manifest_anchor_fails_closed() {
    let moved_manifest = std::env::temp_dir()
        .join(format!("markturbo-g07-moved-{}", std::process::id()))
        .join("crates")
        .join("mt-app");
    assert!(repository_root_from_manifest(&moved_manifest).is_err());
}

#[test]
fn private_file_reader_enforces_bound_from_open_handle() {
    let path = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "markturbo-g07-private-bound-{}",
        std::process::id()
    ));
    fs::write(&path, vec![b'x'; MAX_DECISION_BYTES + 1]).unwrap();
    let result = read_private_file(&path, MAX_DECISION_BYTES, "owner decisions");
    assert!(result.unwrap_err().contains("exceeds its bound"));
    let _ = fs::remove_file(path);
}

#[test]
fn agent_skill_uses_only_active_skill_entrypoint_as_editable_source() {
    let package = mt_core::review::SkillPackage::new(
        vec![
            mt_core::review::SkillPackageFile::text("SKILL.md", "active\n", "entry").unwrap(),
            mt_core::review::SkillPackageFile::text("references/readme.md", "support\n", "support")
                .unwrap(),
        ],
        Vec::new(),
    )
    .unwrap();
    let request = ReviewRequest::agent_skill(package, SourceSnapshot::default()).unwrap();
    let expected_binding_digest: [u8; 32] =
        Sha256::digest(request.outbound_bytes().expect("frame the package")).into();
    let output = review_output(ReviewScope::AgentSkillPackage);
    let answers = RevisionAnswers::empty();
    let response = revision_response(json!([
        {"rationale": "clarify", "edits": [{"range": {"start": 0, "end": 6}, "expected_source": "active", "replacement": "ACTIVE"}]}
    ]));
    let revision = decode_revision_capture(&request, &output, &answers, &response).unwrap();
    assert_eq!(revision.proposal().source(), "active\n");
    assert_eq!(revision.binding().source_sha256(), &expected_binding_digest);
    let mut capture = ParsedCapture {
        corpus_version: CORPUS_VERSION.to_owned(),
        manifest_sha256: "1".repeat(64),
        corpus_artifact: {
            let files = vec![
                CorpusArtifactFile {
                    path: "evaluation/goal-01/snapshots/skills/gpui/SKILL.md".to_owned(),
                    sha256: mt_core::hex::sha256(b"active\n"),
                    byte_count: 7,
                },
                CorpusArtifactFile {
                    path: "evaluation/goal-01/snapshots/skills/gpui/references/readme.md"
                        .to_owned(),
                    sha256: mt_core::hex::sha256(b"support\n"),
                    byte_count: 8,
                },
            ];
            let mut artifact = CorpusArtifact {
                artifact_id: "AS-01".to_owned(),
                path: "evaluation/goal-01/snapshots/skills/gpui".to_owned(),
                lens: "Agent Skill".to_owned(),
                sha256: "0".repeat(64),
                byte_count: 15,
                files,
            };
            artifact.sha256 = corpus_artifact_files_digest(&artifact.files).unwrap();
            artifact
        },
        request,
        answers,
        raw_revision_response: response,
        revision,
        request_artifact_sha256: String::new(),
        request_artifact_byte_count: 0,
    };
    let (request_artifact_sha256, request_artifact_byte_count) = request_artifact_binding(
        &capture.request,
        &capture.corpus_artifact,
        capture.revision.proposal().source(),
    )
    .unwrap();
    capture.request_artifact_sha256 = request_artifact_sha256;
    capture.request_artifact_byte_count = request_artifact_byte_count;
    let receipt = build_receipt(
        std::slice::from_ref(&capture),
        &"3".repeat(64),
        &BTreeMap::new(),
    )
    .unwrap();
    let case = &receipt["cases"]["AS-01"];
    assert_eq!(
        case["editable_source_sha256"],
        json!(mt_core::hex::sha256(b"active\n"))
    );
    assert_eq!(
        case["source_binding_sha256"],
        json!(mt_core::hex::encode(
            capture.revision.binding().source_sha256()
        ))
    );
    assert_eq!(case["editable_source_byte_count"], json!(7));
    let decision = decision_value(&capture, "AS-01");
    let decision_path = write_temp_decision(&decision, "agent-skill-receipt-scaffold");
    assert!(
        read_decisions_for_captures(
            std::slice::from_ref(&decision_path),
            std::slice::from_ref(&capture)
        )
        .is_ok()
    );
    let _ = fs::remove_file(decision_path);
    let serialized = serde_json::to_string(&receipt).unwrap();
    assert!(!serialized.contains("active"));
    assert!(!serialized.contains("support"));
}

#[test]
fn receipt_has_no_content_or_filesystem_claims() {
    let capture = document_capture("private source", revision_response(json!([])));
    let receipt = build_receipt(&[capture], &"3".repeat(64), &BTreeMap::new()).unwrap();
    let serialized = serde_json::to_string(&receipt).unwrap();
    for forbidden in [
        "private source",
        "\"rationale\":",
        "\"answer\":",
        "\"source_text\":",
        "\"absolute_path\":",
        "\"dirty\":",
        "\"undo\":",
        "\"trust\":",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "receipt leaked {forbidden}"
        );
    }
}

#[test]
fn binding_digest_helpers_are_production_values() {
    let capture = document_capture("source", revision_response(json!([])));
    let binding: &RevisionRequestBinding = capture.revision.binding();
    assert_ne!(binding.review_context_digest(), &[0; 32]);
    assert_ne!(binding.answers_digest(), &[0; 32]);
}
