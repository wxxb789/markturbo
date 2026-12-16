//! The stdin envelope and the strict `pi v1.10.0` JSONL reader.

use serde_json::{Value, json};

use super::super::{
    AgentEditError, ENVELOPE_SCHEMA, REPLY_FRAMING, decode_stream, request_envelope,
};

fn assistant(text_blocks: &[&str], stop_reason: &str) -> String {
    json!({
        "type": "message_end",
        "message": {
            "role": "assistant",
            "content": text_blocks
                .iter()
                .map(|text| json!({ "type": "text", "text": text }))
                .collect::<Vec<_>>(),
            "stopReason": stop_reason,
        }
    })
    .to_string()
}

fn replacement(replacement: &str) -> String {
    json!({ "replacement": replacement }).to_string()
}

fn settled(aborted: bool) -> String {
    json!({ "type": "agent_settled", "aborted": aborted }).to_string()
}

#[test]
fn the_envelope_carries_the_exact_selection_and_the_reply_framing() {
    let request = super::context_request();
    let envelope = request_envelope(&request);
    let value: Value = serde_json::from_str(&envelope).expect("one JSON object");
    assert_eq!(value["schema"], ENVELOPE_SCHEMA);
    assert_eq!(value["action"], "rewrite");
    assert_eq!(value["selection"], request.selection());
    assert_eq!(value["selection"], "alpha\tbeta");
    assert_eq!(value["context"], "  alpha\tbeta  \n");
    assert!(
        value["instructions"]
            .as_str()
            .is_some_and(|text| text.contains(REPLY_FRAMING))
    );
    assert!(
        !envelope.contains("Title") && !envelope.contains("Ending"),
        "the envelope carries the selection and its section, nothing else"
    );
}

#[test]
fn the_last_assistant_message_before_settlement_wins_after_a_retry() {
    let first = assistant(&[&replacement("first try")], "error");
    let stream = [
        json!({"type":"message_end","message":{"role":"user","content":"go"}}).to_string(),
        first,
        json!({"type":"agent_end","messages":[],"willRetry":true}).to_string(),
        assistant(&[&replacement("\n  alpha\tbeta  \n\t")], "stop"),
        settled(false),
    ]
    .join("\n");
    let replacement = decode_stream(&stream).expect("the retried answer");
    assert_eq!(replacement.text(), "\n  alpha\tbeta  \n\t");
}

#[test]
fn a_duplicate_settlement_is_refused() {
    for second in [settled(false), settled(true)] {
        let stream = [
            assistant(&[&replacement("x")], "stop"),
            settled(false),
            second,
        ]
        .join("\n");
        assert_eq!(
            decode_stream(&stream).unwrap_err(),
            AgentEditError::WireMalformed,
            "one terminal settlement only"
        );
    }
}

#[test]
fn text_blocks_are_concatenated_and_edge_whitespace_is_untouched() {
    let stream = [
        assistant(&["{", "\"replacement\":\" \\t\\n\\\"x"], "stop"),
        settled(false),
    ]
    .join("\n");
    // The concatenation is not valid JSON here; the point is the reader joins
    // text blocks before parsing rather than decoding each one alone.
    assert_eq!(
        decode_stream(&stream).unwrap_err(),
        AgentEditError::ReplacementMalformed
    );

    let joined = json!({ "replacement": " lead\ttrail " }).to_string();
    let (head, tail) = joined.split_at(5);
    assert_eq!(head, "{\"rep");
    let stream = [assistant(&[head, tail], "stop"), settled(false)].join("\n");
    assert_eq!(
        decode_stream(&stream).expect("joined blocks").text(),
        " lead\ttrail "
    );
}

#[test]
fn every_non_terminal_answer_is_refused() {
    for reason in ["length", "error", "aborted", "pending", "toolUse"] {
        let stream = [assistant(&[&replacement("x")], reason), settled(false)].join("\n");
        assert_eq!(
            decode_stream(&stream).unwrap_err(),
            AgentEditError::AssistantStopped,
            "stopReason {reason}"
        );
    }
    let stream = [assistant(&[&replacement("x")], "stop"), settled(true)].join("\n");
    assert_eq!(
        decode_stream(&stream).unwrap_err(),
        AgentEditError::RunAborted
    );
}

#[test]
fn a_stream_without_settlement_or_an_answer_is_refused() {
    let no_settled = assistant(&[&replacement("x")], "stop");
    assert_eq!(
        decode_stream(&no_settled).unwrap_err(),
        AgentEditError::WireMissingSettled
    );
    let no_answer = [
        json!({"type":"message_end","message":{"role":"user","content":"go"}}).to_string(),
        settled(false),
    ]
    .join("\n");
    assert_eq!(
        decode_stream(&no_answer).unwrap_err(),
        AgentEditError::WireMissingAssistantMessage
    );
    let empty = String::new();
    assert_eq!(
        decode_stream(&empty).unwrap_err(),
        AgentEditError::WireMissingSettled
    );
}

#[test]
fn malformed_records_and_replies_fail_closed() {
    let not_json = [String::from("{\"type\":\"agent_settled\""), settled(false)].join("\n");
    assert_eq!(
        decode_stream(&not_json).unwrap_err(),
        AgentEditError::WireMalformed
    );
    let not_object = [String::from("[]"), settled(false)].join("\n");
    assert_eq!(
        decode_stream(&not_object).unwrap_err(),
        AgentEditError::WireMalformed
    );
    let missing_type = [String::from("{}"), settled(false)].join("\n");
    assert_eq!(
        decode_stream(&missing_type).unwrap_err(),
        AgentEditError::WireMalformed
    );
    let missing_content = [
        json!({"type":"message_end","message":{"role":"assistant","stopReason":"stop"}})
            .to_string(),
        settled(false),
    ]
    .join("\n");
    assert_eq!(
        decode_stream(&missing_content).unwrap_err(),
        AgentEditError::WireMalformed
    );
    for (label, payload) in [
        ("plain text", "not a reply".to_owned()),
        ("array", "[]".to_owned()),
        (
            "unknown field",
            json!({"replacement":"x","extra":1}).to_string(),
        ),
        ("wrong type", json!({"replacement":7}).to_string()),
        ("empty", String::new()),
    ] {
        let stream = [assistant(&[payload.as_str()], "stop"), settled(false)].join("\n");
        assert_eq!(
            decode_stream(&stream).unwrap_err(),
            AgentEditError::ReplacementMalformed,
            "{label}"
        );
    }
}

#[test]
fn an_answer_after_settlement_is_refused() {
    let stream = [settled(false), assistant(&[&replacement("x")], "stop")].join("\n");
    assert_eq!(
        decode_stream(&stream).unwrap_err(),
        AgentEditError::WireMalformed
    );
}

#[test]
fn carriage_returns_and_blank_lines_are_framing_only() {
    let stream = format!(
        "{}\r\n\r\n{}\r\n",
        assistant(&[&replacement("\nkept\t")], "stop"),
        settled(false)
    );
    assert_eq!(
        decode_stream(&stream).expect("CRLF framing").text(),
        "\nkept\t"
    );
}
