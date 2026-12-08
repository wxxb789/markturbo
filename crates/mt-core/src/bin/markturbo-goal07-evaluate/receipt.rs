//! Content-free Goal 07 machine receipt construction and proposal digesting.

use std::collections::BTreeMap;

use mt_core::review::provider::{
    RevisionAnswer, RevisionQuestionCoverage, RevisionQuestionCoverageStatus,
};
use mt_core::review::revision::{ChangeId, RevisionProposal};
use serde_json::{Value, json};

use super::capture::ParsedCapture;
use super::decisions::ParsedDecisions;
use super::io_guard::digest_json;
use super::{RECEIPT_SCHEMA, RUNNER_SCHEMA};

pub(super) fn build_receipt(
    captures: &[ParsedCapture],
    runner_sha256: &str,
    decisions: &BTreeMap<String, ParsedDecisions>,
) -> Result<Value, String> {
    let first = captures
        .first()
        .ok_or_else(|| "at least one capture input is required".to_owned())?;
    let cases = captures
        .iter()
        .map(|capture| {
            let case_decisions = decisions.get(&capture.corpus_artifact.artifact_id);
            Ok((
                capture.corpus_artifact.artifact_id.clone(),
                build_case(capture, case_decisions)?,
            ))
        })
        .collect::<Result<BTreeMap<_, _>, String>>()?;
    Ok(json!({
        "schema": RECEIPT_SCHEMA,
        "corpus_version": first.corpus_version,
        "manifest_sha256": first.manifest_sha256,
        "runner_schema": RUNNER_SCHEMA,
        "runner_executable_sha256": runner_sha256,
        "cases": cases,
    }))
}

pub(super) fn proposal_digest(
    proposal: &RevisionProposal,
    coverage: &[RevisionQuestionCoverage],
) -> Result<String, String> {
    let hunks = proposal
        .hunks()
        .iter()
        .map(|hunk| {
            let range = hunk.source();
            json!({
                "change_id": hunk.change_id().0,
                "source_start": range.start,
                "source_end": range.end,
                "expected_source_sha256": mt_core::hex::sha256(hunk.expected_source().as_bytes()),
                "replacement_sha256": mt_core::hex::sha256(hunk.replacement().as_bytes()),
                "rationale_sha256": mt_core::hex::sha256(hunk.rationale().as_bytes()),
            })
        })
        .collect::<Vec<_>>();
    let snapshot = proposal.snapshot();
    let coverage = build_question_coverage(coverage);
    digest_json(&json!({
        "binding_schema": "markturbo-goal-07-proposal-binding-v2",
        "source_sha256": mt_core::hex::sha256(proposal.source().as_bytes()),
        "source_byte_count": proposal.source().len(),
        "source_revision": snapshot.revision,
        "source_generation": snapshot.source_generation,
        "hunks": hunks,
        "coverage": coverage,
    }))
}

fn build_case(
    capture: &ParsedCapture,
    decisions: Option<&ParsedDecisions>,
) -> Result<Value, String> {
    let proposal = capture.revision.proposal();
    let source = proposal.source();
    let editable_source_sha256 = mt_core::hex::sha256(source.as_bytes());
    let editable_source_byte_count = source.len();
    let review_scope_bytes = serde_json::to_vec(&capture.request)
        .map_err(|_| "capture Review request is not serializable".to_owned())?;
    let review_scope_sha256 = mt_core::hex::sha256(&review_scope_bytes);
    let review_scope_byte_count = review_scope_bytes.len();
    let binding = capture.revision.binding();
    let review_context_sha256 = mt_core::hex::encode(binding.review_context_digest());
    let answers_sha256 = mt_core::hex::encode(binding.answers_digest());
    let proposal_sha256 = proposal_digest(proposal, capture.revision.question_coverage())?;

    let (changes, displayed_diff_sha256) = build_diff_metadata(
        &capture.corpus_artifact.artifact_id,
        proposal,
        decisions.map(|value| &value.intent_change_ids),
    )?;
    let question_coverage = build_question_coverage(capture.revision.question_coverage());
    let (
        answered_material_question_ids,
        represented_question_ids,
        intentionally_omitted_question_ids,
    ) = question_id_lists(capture);
    let reject_all_source = proposal.reject_all();
    let reject_all = json!({
        "source_sha256": editable_source_sha256,
        "result_sha256": mt_core::hex::sha256(reject_all_source.as_bytes()),
        "source_byte_count": editable_source_byte_count,
        "result_byte_count": reject_all_source.len(),
    });
    let approved_output = build_approved_output(proposal, &proposal_sha256, decisions)?;

    Ok(json!({
        "artifact_id": capture.corpus_artifact.artifact_id,
        "corpus_artifact_lens": capture.corpus_artifact.lens,
        "corpus_artifact_sha256": capture.corpus_artifact.sha256,
        "corpus_artifact_byte_count": capture.corpus_artifact.byte_count,
        "request_artifact_sha256": capture.request_artifact_sha256,
        "request_artifact_byte_count": capture.request_artifact_byte_count,
        "review_scope_sha256": review_scope_sha256,
        "review_scope_byte_count": review_scope_byte_count,
        "editable_source_sha256": editable_source_sha256,
        "editable_source_byte_count": editable_source_byte_count,
        "source_binding_sha256": mt_core::hex::encode(binding.source_sha256()),
        "review_context_sha256": review_context_sha256,
        "answers_sha256": answers_sha256,
        "raw_revision_response_sha256": mt_core::hex::sha256(capture.raw_revision_response.as_bytes()),
        "proposal_sha256": proposal_sha256,
        "source_revision": binding.source_revision(),
        "source_generation": binding.source_generation(),
        "artifact_lens_sha256": mt_core::hex::encode(binding.artifact_lens_digest()),
        "displayed_diff_sha256": displayed_diff_sha256,
        "changes": changes,
        "answered_material_question_ids": answered_material_question_ids,
        "represented_question_ids": represented_question_ids,
        "intentionally_omitted_question_ids": intentionally_omitted_question_ids,
        "question_coverage": question_coverage,
        "reject_all": reject_all,
        "approved_output": approved_output,
    }))
}

fn build_diff_metadata(
    artifact_id: &str,
    proposal: &RevisionProposal,
    intent_change_ids: Option<&BTreeMap<ChangeId, Vec<String>>>,
) -> Result<(Vec<Value>, String), String> {
    let mut groups: BTreeMap<ChangeId, Vec<Value>> = BTreeMap::new();
    let mut hunk_digests = Vec::with_capacity(proposal.hunks().len());
    let mut hunk_ordinals: BTreeMap<ChangeId, usize> = BTreeMap::new();

    for hunk in proposal.hunks() {
        let ordinal = hunk_ordinals.entry(hunk.change_id()).or_insert(0);
        let change_id = format!("{}-CH-{:02}", artifact_id, hunk.change_id().0 + 1);
        let hunk_id = format!("{}-H-{:02}", change_id, *ordinal + 1);
        *ordinal += 1;
        let replacement_sha256 = mt_core::hex::sha256(hunk.replacement().as_bytes());
        let rationale_sha256 = mt_core::hex::sha256(hunk.rationale().as_bytes());
        let source_range = hunk.source();
        let display_digest = digest_json(&json!({
            "hunk_id": hunk_id,
            "source_start": source_range.start,
            "source_end": source_range.end,
            "replacement_sha256": replacement_sha256,
            "replacement_byte_count": hunk.replacement().len(),
            "rationale_sha256": rationale_sha256,
            "rationale_byte_count": hunk.rationale().len(),
            "runner_schema": RUNNER_SCHEMA,
            "utf8_boundaries_verified": true,
        }))?;
        let hunk_value = json!({
            "hunk_id": hunk_id,
            "source_start": source_range.start,
            "source_end": source_range.end,
            "replacement_sha256": replacement_sha256,
            "replacement_byte_count": hunk.replacement().len(),
            "rationale_sha256": rationale_sha256,
            "rationale_byte_count": hunk.rationale().len(),
            "displayed_diff_sha256": display_digest,
            "runner_schema": RUNNER_SCHEMA,
            "local_diff_verified": true,
            "utf8_boundaries_verified": true,
        });
        hunk_digests.push(display_digest);
        groups.entry(hunk.change_id()).or_default().push(hunk_value);
    }

    let changes = groups
        .into_iter()
        .map(|(change_id, hunks)| {
            json!({
                "change_id": format!("{}-CH-{:02}", artifact_id, change_id.0 + 1),
                "intent_change_ids": intent_change_ids
                    .and_then(|mapping| mapping.get(&change_id))
                    .cloned()
                    .unwrap_or_default(),
                "hunks": hunks,
            })
        })
        .collect::<Vec<_>>();
    let displayed_diff_sha256 = digest_json(&json!({
        "runner_schema": RUNNER_SCHEMA,
        "changes": changes,
        "hunk_digests": hunk_digests,
    }))?;
    Ok((changes, displayed_diff_sha256))
}

fn build_question_coverage(coverage: &[RevisionQuestionCoverage]) -> Vec<Value> {
    coverage
        .iter()
        .map(|item| {
            let status = match item.status() {
                RevisionQuestionCoverageStatus::Represented { change_ids } => json!({
                    "kind": "represented",
                    "change_ids": change_ids.iter().map(|id| id.0).collect::<Vec<_>>(),
                }),
                RevisionQuestionCoverageStatus::IntentionallyOmitted { reason } => json!({
                    "kind": "intentionally_omitted",
                    "reason_sha256": mt_core::hex::sha256(reason.as_bytes()),
                    "reason_byte_count": reason.len(),
                }),
                RevisionQuestionCoverageStatus::NotAddressed => json!({
                    "kind": "not_addressed",
                }),
            };
            json!({
                "question_index": item.question_index(),
                "question_id": item.question_id(),
                "status": status,
            })
        })
        .collect()
}

fn question_id_lists(capture: &ParsedCapture) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut answered = Vec::new();
    let mut represented = Vec::new();
    let mut intentionally_omitted = Vec::new();
    for coverage in capture.revision.question_coverage() {
        match coverage.status() {
            RevisionQuestionCoverageStatus::Represented { .. } => {
                represented.push(coverage.question_id().to_owned());
            }
            RevisionQuestionCoverageStatus::IntentionallyOmitted { .. } => {
                intentionally_omitted.push(coverage.question_id().to_owned());
            }
            RevisionQuestionCoverageStatus::NotAddressed => {}
        }
        if matches!(
            capture.answers.as_slice().get(coverage.question_index()),
            Some(RevisionAnswer::Answered(_))
        ) {
            answered.push(coverage.question_id().to_owned());
        }
    }
    answered.sort();
    represented.sort();
    intentionally_omitted.sort();
    (answered, represented, intentionally_omitted)
}

fn build_approved_output(
    proposal: &RevisionProposal,
    proposal_sha256: &str,
    decisions: Option<&ParsedDecisions>,
) -> Result<Value, String> {
    let Some(decisions) = decisions else {
        return Ok(json!({
            "status": "not_composed",
            "decision_file_sha256": Value::Null,
            "decision_set_sha256": Value::Null,
            "proposal_sha256": Value::Null,
            "decision_count": 0,
            "result_sha256": Value::Null,
            "result_byte_count": Value::Null,
        }));
    };
    let result = proposal
        .compose(&decisions.decisions)
        .map_err(|_| "owner decisions could not compose the validated proposal".to_owned())?;
    Ok(json!({
        "status": "composed",
        "decision_file_sha256": decisions.raw_sha256,
        "decision_set_sha256": decisions.decision_set_sha256,
        "proposal_sha256": proposal_sha256,
        "decision_count": decisions.decisions.len(),
        "result_sha256": mt_core::hex::sha256(result.as_bytes()),
        "result_byte_count": result.len(),
    }))
}
