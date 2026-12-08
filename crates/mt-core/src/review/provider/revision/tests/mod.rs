mod binding_and_decode;
#[cfg(feature = "model-transport")]
mod transport;

#[cfg(feature = "model-transport")]
use super::super::test_helpers::revision_fixture;

#[cfg(feature = "model-transport")]
pub(super) fn valid_revision_response() -> String {
    let (request, output, answers) = revision_fixture();
    let question_ids = answers
        .validate_against(&output)
        .unwrap()
        .into_iter()
        .map(|record| record.question_id)
        .collect::<Vec<_>>();
    let source = request;
    let source = source.outbound_text().unwrap();
    let start = source.find("title: old").unwrap() as u64;
    let end = start + "title: old".len() as u64;
    serde_json::json!({
        "schema_version": "revision-v1",
        "groups": [{
            "rationale": "The answered title decision is reflected without changing the plan's structure.",
            "edits": [{
                "range": {"start": start, "end": end},
                "expected_source": "title: old",
                "replacement": "title: new"
            }]
        }],
        "question_coverage": [
            {"question_index": 0, "question_id": question_ids[0].clone(), "status": {"kind": "represented", "change_ids": [0]}},
            {"question_index": 1, "question_id": question_ids[1].clone(), "status": {"kind": "intentionally_omitted", "reason": "No rollout change was requested."}},
            {"question_index": 2, "question_id": question_ids[2].clone(), "status": {"kind": "not_addressed"}}
        ]
    })
    .to_string()
}
