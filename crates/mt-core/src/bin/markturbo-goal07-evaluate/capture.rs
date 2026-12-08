//! Goal 07 capture decoding, corpus artifact binding, and capture-set validation.

use std::collections::BTreeSet;

use mt_core::review::provider::{
    REVISION_MAX_DECODED_RESPONSE_BYTES, RevisionAnswer, RevisionAnswers, ValidatedRevisionCapture,
    decode_review_output_capture, decode_revision_capture,
};
use mt_core::review::{ArtifactLens, ReviewRequest, ReviewSource, SkillFilePayload};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::io_guard::{decode_sha256, parse_json, validate_digest, validate_stable_id};
use super::{CORPUS_VERSION, INPUT_SCHEMA};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CaptureInput {
    schema: String,
    corpus_version: String,
    manifest_sha256: String,
    corpus_artifact: CorpusArtifact,
    request: Value,
    review_output: Value,
    answers: Vec<AnswerWire>,
    raw_revision_response: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CorpusArtifact {
    pub(super) artifact_id: String,
    pub(super) path: String,
    pub(super) lens: String,
    pub(super) sha256: String,
    pub(super) byte_count: u64,
    pub(super) files: Vec<CorpusArtifactFile>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CorpusArtifactFile {
    pub(super) path: String,
    pub(super) sha256: String,
    pub(super) byte_count: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AnswerWire {
    state: String,
    #[serde(default)]
    answer: Option<String>,
}

pub(super) struct ParsedCapture {
    pub(super) corpus_version: String,
    pub(super) manifest_sha256: String,
    pub(super) corpus_artifact: CorpusArtifact,
    pub(super) request: ReviewRequest,
    pub(super) answers: RevisionAnswers,
    pub(super) raw_revision_response: String,
    pub(super) revision: ValidatedRevisionCapture,
    pub(super) request_artifact_sha256: String,
    pub(super) request_artifact_byte_count: u64,
}

pub(super) fn parse_capture(bytes: &[u8]) -> Result<ParsedCapture, String> {
    let input: CaptureInput =
        parse_json(bytes, "capture input is not a valid Goal 07 JSON object")?;
    if input.schema != INPUT_SCHEMA {
        return Err("capture input schema is unsupported".to_owned());
    }
    if input.corpus_version != CORPUS_VERSION {
        return Err("capture corpus version is unsupported".to_owned());
    }
    validate_digest(&input.manifest_sha256, "manifest SHA-256", false)?;
    validate_stable_id(&input.corpus_artifact.artifact_id, "artifact identifier")?;
    validate_digest(
        &input.corpus_artifact.sha256,
        "corpus artifact SHA-256",
        false,
    )?;

    let request_json = serde_json::to_string(&input.request)
        .map_err(|_| "capture Review request is not serializable".to_owned())?;
    let request = ReviewRequest::decode_json(&request_json)
        .map_err(|_| "capture Review request failed production validation".to_owned())?;
    if input.corpus_artifact.lens != corpus_lens(request.lens) {
        return Err("capture corpus artifact lens does not match the Review request".to_owned());
    }

    let review_json = serde_json::to_string(&input.review_output)
        .map_err(|_| "capture Review output is not serializable".to_owned())?;
    let review_output = decode_review_output_capture(&review_json, &request)
        .map_err(|_| "capture Review output failed production validation".to_owned())?;

    if input.raw_revision_response.len() > REVISION_MAX_DECODED_RESPONSE_BYTES {
        return Err("capture Revision response exceeds the production bound".to_owned());
    }
    let answers = parse_answers(input.answers)?;
    let revision = decode_revision_capture(
        &request,
        &review_output,
        &answers,
        &input.raw_revision_response,
    )
    .map_err(|_| "capture Revision response failed production validation".to_owned())?;
    let (request_artifact_sha256, request_artifact_byte_count) = request_artifact_binding(
        &request,
        &input.corpus_artifact,
        revision.proposal().source(),
    )?;

    Ok(ParsedCapture {
        corpus_version: input.corpus_version,
        manifest_sha256: input.manifest_sha256,
        corpus_artifact: input.corpus_artifact,
        request,
        answers,
        raw_revision_response: input.raw_revision_response,
        revision,
        request_artifact_sha256,
        request_artifact_byte_count,
    })
}

pub(super) fn validate_capture_set(captures: &[ParsedCapture]) -> Result<(), String> {
    let first = captures
        .first()
        .ok_or_else(|| "at least one capture input is required".to_owned())?;
    let mut artifact_ids = BTreeSet::new();
    for capture in captures {
        if capture.corpus_version != first.corpus_version
            || capture.manifest_sha256 != first.manifest_sha256
        {
            return Err("capture inputs do not share one corpus identity".to_owned());
        }
        if !artifact_ids.insert(capture.corpus_artifact.artifact_id.as_str()) {
            return Err("capture inputs contain a duplicate artifact identifier".to_owned());
        }
    }
    Ok(())
}

pub(super) fn request_artifact_binding(
    request: &ReviewRequest,
    artifact: &CorpusArtifact,
    editable_source: &str,
) -> Result<(String, u64), String> {
    let artifact_digest = corpus_artifact_digest(artifact)?;
    match &request.source {
        ReviewSource::Document { .. } => {
            if artifact.files.len() != 1 {
                return Err("document capture must bind exactly one corpus file".to_owned());
            }
            let file = &artifact.files[0];
            if mt_core::hex::sha256(editable_source.as_bytes()) != file.sha256
                || editable_source.len() as u64 != file.byte_count
            {
                return Err("editable document source does not match the corpus file".to_owned());
            }
        }
        ReviewSource::AgentSkillPackage { package } => {
            let prefix = format!("{}/", artifact.path);
            let mut matched = 0_usize;
            let mut entrypoint = None;
            for file in &artifact.files {
                let package_path = file.path.strip_prefix(&prefix).ok_or_else(|| {
                    "Agent Skill corpus path is not rooted at its package path".to_owned()
                })?;
                let package_file = package
                    .files()
                    .iter()
                    .find(|candidate| candidate.path == package_path)
                    .ok_or_else(|| "Agent Skill request is missing a corpus file".to_owned())?;
                let (actual_sha, actual_count) = skill_file_digest(package_file);
                if actual_sha != file.sha256 || actual_count != file.byte_count {
                    return Err(
                        "Agent Skill request file does not match the corpus file".to_owned()
                    );
                }
                matched += 1;
                if package_path == "SKILL.md" {
                    entrypoint = Some((actual_sha, actual_count));
                }
            }
            let Some((entrypoint_sha, entrypoint_count)) = entrypoint else {
                return Err(
                    "Agent Skill request must cover every corpus file and SKILL.md".to_owned(),
                );
            };
            if matched != package.files().len() {
                return Err(
                    "Agent Skill request must cover every corpus file and SKILL.md".to_owned(),
                );
            }
            if entrypoint_sha != mt_core::hex::sha256(editable_source.as_bytes())
                || entrypoint_count != editable_source.len() as u64
            {
                return Err("Agent Skill editable source does not match SKILL.md".to_owned());
            }
        }
    }
    Ok((artifact_digest, artifact.byte_count))
}

pub(super) fn corpus_artifact_files_digest(files: &[CorpusArtifactFile]) -> Result<String, String> {
    let mut previous: Option<&str> = None;
    let mut digest = Sha256::new();
    for file in files {
        validate_corpus_relative_path(&file.path, "corpus artifact file path")?;
        if let Some(previous) = previous
            && file.path.as_str() <= previous
        {
            return Err("corpus artifact files must be sorted and duplicate-free".to_owned());
        }
        previous = Some(&file.path);
        let sha = decode_sha256(&file.sha256, "corpus artifact file SHA-256")?;
        let path_bytes = file.path.as_bytes();
        digest.update((path_bytes.len() as u64).to_be_bytes());
        digest.update(path_bytes);
        digest.update(file.byte_count.to_be_bytes());
        digest.update(sha);
    }
    Ok(mt_core::hex::encode(&digest.finalize()))
}

fn corpus_artifact_digest(artifact: &CorpusArtifact) -> Result<String, String> {
    if artifact.files.is_empty() {
        return Err("corpus artifact file metadata is empty".to_owned());
    }
    validate_corpus_relative_path(&artifact.path, "corpus artifact path")?;
    let is_single_file = artifact.files.len() == 1 && artifact.files[0].path == artifact.path;
    let prefix = format!("{}/", artifact.path);
    for file in &artifact.files {
        validate_corpus_relative_path(&file.path, "corpus artifact file path")?;
        if !is_single_file && !file.path.starts_with(&prefix) {
            return Err("corpus artifact file escapes its declared root".to_owned());
        }
    }
    let digest = corpus_artifact_files_digest(&artifact.files)?;
    let byte_count = corpus_artifact_metadata_byte_count(&artifact.files)?;
    if byte_count != artifact.byte_count {
        return Err("corpus artifact byte count does not match its file metadata".to_owned());
    }
    if digest != artifact.sha256 {
        return Err("corpus artifact digest does not match its file metadata".to_owned());
    }
    Ok(digest)
}

fn corpus_artifact_metadata_byte_count(files: &[CorpusArtifactFile]) -> Result<u64, String> {
    let mut byte_count = 0_u64;
    for file in files {
        byte_count = byte_count
            .checked_add(file.byte_count)
            .ok_or_else(|| "corpus artifact byte count overflow".to_owned())?;
    }
    Ok(byte_count)
}

fn validate_corpus_relative_path(value: &str, field: &str) -> Result<(), String> {
    if value.is_empty()
        || value.contains('\\')
        || value.starts_with('/')
        || !value.starts_with("evaluation/goal-01/")
        || value
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(format!("{field} is not a normalized corpus-relative path"));
    }
    Ok(())
}

fn skill_file_digest(file: &mt_core::review::SkillPackageFile) -> (String, u64) {
    match &file.payload {
        SkillFilePayload::Utf8 { content } => (
            mt_core::hex::sha256(content.as_bytes()),
            content.len() as u64,
        ),
        SkillFilePayload::RawBinary { bytes, .. } => {
            (mt_core::hex::sha256(bytes), bytes.len() as u64)
        }
        SkillFilePayload::Binary { sha256 } => (sha256.clone(), file.byte_size),
    }
}

fn parse_answers(values: Vec<AnswerWire>) -> Result<RevisionAnswers, String> {
    let answers = values
        .into_iter()
        .map(|answer| match answer.state.as_str() {
            "unanswered" if answer.answer.is_none() => Ok(RevisionAnswer::unanswered()),
            "intentionally_unspecified" if answer.answer.is_none() => {
                Ok(RevisionAnswer::intentionally_unspecified())
            }
            "answered" => answer
                .answer
                .filter(|value| !value.trim().is_empty())
                .map(RevisionAnswer::answered)
                .ok_or_else(|| "answered Revision state is missing text".to_owned()),
            _ => Err("Revision answer state is invalid".to_owned()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    RevisionAnswers::new(answers)
        .map_err(|_| "Revision answers failed production validation".to_owned())
}

fn corpus_lens(lens: ArtifactLens) -> &'static str {
    match lens {
        ArtifactLens::Prompt => "Task prompt",
        ArtifactLens::Specification | ArtifactLens::Plan => "Specification / plan",
        ArtifactLens::AgentInstructions => "Agent instructions",
        ArtifactLens::AgentSkill => "Agent Skill",
    }
}
