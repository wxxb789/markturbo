//! Owner composition decision parsing and cryptographic capture binding.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use mt_core::review::revision::ChangeId;
use serde::Deserialize;
use serde_json::json;

use super::MAX_DECISION_BYTES;
use super::capture::ParsedCapture;
use super::io_guard::{
    digest_json, parse_json, read_private_file, validate_digest, validate_stable_id,
};
use super::receipt::proposal_digest;

const DECISION_SCHEMA: &str = "markturbo-goal-07-owner-composition-v2";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionFile {
    schema: String,
    artifact_id: String,
    proposal_sha256: String,
    editable_source_sha256: String,
    editable_source_byte_count: u64,
    source_binding_sha256: String,
    source_revision: u64,
    source_generation: u64,
    artifact_lens_sha256: String,
    review_context_sha256: String,
    answers_sha256: String,
    decisions: Vec<DecisionWire>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionWire {
    change_id: u32,
    accepted: bool,
    intent_change_ids: Vec<String>,
}

pub(super) struct ParsedDecisions {
    pub(super) raw_sha256: String,
    pub(super) decision_set_sha256: String,
    pub(super) decisions: Vec<(ChangeId, bool)>,
    pub(super) intent_change_ids: BTreeMap<ChangeId, Vec<String>>,
}

pub(super) fn read_decisions_for_captures(
    paths: &[PathBuf],
    captures: &[ParsedCapture],
) -> Result<BTreeMap<String, ParsedDecisions>, String> {
    let mut result = BTreeMap::new();
    for path in paths {
        let bytes = read_private_file(path, MAX_DECISION_BYTES, "owner decisions")?;
        let decision_file: DecisionFile =
            parse_json(&bytes, "owner decision file is not valid machine JSON")?;
        let artifact_id = decision_file.artifact_id.clone();
        let capture = captures
            .iter()
            .find(|capture| capture.corpus_artifact.artifact_id == artifact_id)
            .ok_or_else(|| {
                "owner decision artifact is not present in the capture set".to_owned()
            })?;
        if result.contains_key(&artifact_id) {
            return Err("owner decision files contain a duplicate artifact identifier".to_owned());
        }
        let decisions = validate_decision_file(&bytes, decision_file, capture)?;
        result.insert(artifact_id, decisions);
    }
    Ok(result)
}

fn validate_decision_file(
    bytes: &[u8],
    decision_file: DecisionFile,
    capture: &ParsedCapture,
) -> Result<ParsedDecisions, String> {
    if decision_file.schema != DECISION_SCHEMA {
        return Err("owner decision file schema is unsupported".to_owned());
    }
    if decision_file.artifact_id != capture.corpus_artifact.artifact_id {
        return Err("owner decision artifact does not match the capture".to_owned());
    }
    validate_digest(
        &decision_file.proposal_sha256,
        "owner decision proposal SHA-256",
        false,
    )?;
    validate_digest(
        &decision_file.editable_source_sha256,
        "owner decision editable source SHA-256",
        false,
    )?;
    validate_digest(
        &decision_file.source_binding_sha256,
        "owner decision source binding SHA-256",
        false,
    )?;
    validate_digest(
        &decision_file.artifact_lens_sha256,
        "owner decision artifact lens SHA-256",
        false,
    )?;
    validate_digest(
        &decision_file.review_context_sha256,
        "owner decision Review context SHA-256",
        false,
    )?;
    validate_digest(
        &decision_file.answers_sha256,
        "owner decision answers SHA-256",
        false,
    )?;
    let proposal_sha256 = proposal_digest(
        capture.revision.proposal(),
        capture.revision.question_coverage(),
    )?;
    if decision_file.proposal_sha256 != proposal_sha256 {
        return Err("owner decisions are bound to a different proposal".to_owned());
    }
    let proposal_source = capture.revision.proposal().source();
    let binding = capture.revision.binding();
    let editable_source_sha256 = mt_core::hex::sha256(proposal_source.as_bytes());
    let source_binding_sha256 = mt_core::hex::encode(binding.source_sha256());
    if decision_file.editable_source_sha256 != editable_source_sha256
        || decision_file.editable_source_byte_count != proposal_source.len() as u64
        || decision_file.source_binding_sha256 != source_binding_sha256
    {
        return Err("owner decisions are bound to a different editable source".to_owned());
    }
    if decision_file.source_revision != binding.source_revision()
        || decision_file.source_generation != binding.source_generation()
        || decision_file.artifact_lens_sha256
            != mt_core::hex::encode(binding.artifact_lens_digest())
        || decision_file.review_context_sha256
            != mt_core::hex::encode(binding.review_context_digest())
        || decision_file.answers_sha256 != mt_core::hex::encode(binding.answers_digest())
    {
        return Err("owner decisions are bound to a different Revision request".to_owned());
    }

    let expected_ids = capture
        .revision
        .proposal()
        .hunks()
        .iter()
        .map(|hunk| hunk.change_id())
        .collect::<BTreeSet<_>>();
    let mut seen = BTreeSet::new();
    let mut decisions = Vec::with_capacity(decision_file.decisions.len());
    let mut intent_change_ids = BTreeMap::new();
    for decision in decision_file.decisions {
        let id = ChangeId(decision.change_id);
        if !expected_ids.contains(&id) || !seen.insert(id) {
            return Err("owner decisions do not cover the validated change groups".to_owned());
        }
        let mut previous_intent_id: Option<&str> = None;
        for intent_id in &decision.intent_change_ids {
            validate_stable_id(intent_id, "owner intent ChangeId")?;
            if let Some(previous) = previous_intent_id
                && intent_id.as_str() <= previous
            {
                return Err("owner intent_change_ids must be sorted and duplicate-free".to_owned());
            }
            previous_intent_id = Some(intent_id);
        }
        intent_change_ids.insert(id, decision.intent_change_ids);
        decisions.push((id, decision.accepted));
    }
    if seen != expected_ids {
        return Err("owner decisions do not cover every validated change group".to_owned());
    }
    decisions.sort_by_key(|(id, _)| *id);
    Ok(ParsedDecisions {
        raw_sha256: mt_core::hex::sha256(bytes),
        decision_set_sha256: decision_set_digest(&decisions)?,
        decisions,
        intent_change_ids,
    })
}

fn decision_set_digest(decisions: &[(ChangeId, bool)]) -> Result<String, String> {
    digest_json(&json!({
        "decisions": decisions
            .iter()
            .map(|(change_id, accepted)| {
                json!({"change_id": change_id.0, "accepted": accepted})
            })
            .collect::<Vec<_>>(),
    }))
}
