//! The lossless stdin envelope and the strict `pi v1.10.0` JSONL reader.
//!
//! The request travels as one JSON object on stdin, never in argv: JSON string
//! escaping is what preserves a selection's leading and trailing spaces, tabs
//! and newlines verbatim. The reply is read from the terminal `agent_settled`
//! event and the last assistant `message_end` before it, whose
//! `message.stopReason` must be exactly `"stop"`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{AgentEditError, AgentEditRequest};

/// The envelope schema this adapter sends on stdin.
pub const ENVELOPE_SCHEMA: &str = "markturbo.inline-edit.v1";

/// The assistant's structured reply, parsed strictly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEditReplacement {
    text: String,
}

impl AgentEditReplacement {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn into_text(self) -> String {
        self.text
    }
}

#[derive(Serialize)]
struct Envelope<'a> {
    schema: &'static str,
    action: &'static str,
    instructions: String,
    selection: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<&'a str>,
}

/// The exact stdin payload for `request`: one JSON object, selection bytes
/// JSON-escaped, no document path and no prompt text duplicated into argv.
pub fn request_envelope(request: &AgentEditRequest) -> String {
    serde_json::to_string(&Envelope {
        schema: ENVELOPE_SCHEMA,
        action: request.action().id(),
        instructions: request.composed_instruction(),
        selection: request.selection(),
        context: request.context(),
    })
    .expect("a request envelope of strings always serializes")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    replacement: String,
}

/// Validate one collected stdout stream and extract the replacement.
pub fn decode_stream(stdout: &str) -> Result<AgentEditReplacement, AgentEditError> {
    let mut settled = false;
    let mut aborted = false;
    let mut answer: Option<(String, String)> = None;
    for line in stdout.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line).map_err(|_| AgentEditError::WireMalformed)?;
        let object = value.as_object().ok_or(AgentEditError::WireMalformed)?;
        let kind = object
            .get("type")
            .and_then(Value::as_str)
            .ok_or(AgentEditError::WireMalformed)?;
        match kind {
            "message_end" => {
                if settled {
                    return Err(AgentEditError::WireMalformed);
                }
                let message = object
                    .get("message")
                    .and_then(Value::as_object)
                    .ok_or(AgentEditError::WireMalformed)?;
                let role = message
                    .get("role")
                    .and_then(Value::as_str)
                    .ok_or(AgentEditError::WireMalformed)?;
                match role {
                    // Both roles complete on this stream; only the assistant
                    // one is the answer, and a later one replaces an earlier
                    // retried attempt.
                    "assistant" => answer = Some(assistant_message(message)?),
                    "user" | "system" | "toolResult" => {}
                    _ => return Err(AgentEditError::WireMalformed),
                }
            }
            "agent_settled" => {
                if settled {
                    return Err(AgentEditError::WireMalformed);
                }
                aborted = object
                    .get("aborted")
                    .and_then(Value::as_bool)
                    .ok_or(AgentEditError::WireMalformed)?;
                settled = true;
            }
            _ => {}
        }
    }
    if !settled {
        return Err(AgentEditError::WireMissingSettled);
    }
    if aborted {
        return Err(AgentEditError::RunAborted);
    }
    let Some((reason, text)) = answer else {
        return Err(AgentEditError::WireMissingAssistantMessage);
    };
    if reason != "stop" {
        return Err(AgentEditError::AssistantStopped);
    }
    decode_reply(&text)
}

/// The assistant message's terminal reason and its concatenated text blocks.
fn assistant_message(
    message: &serde_json::Map<String, Value>,
) -> Result<(String, String), AgentEditError> {
    let reason = message
        .get("stopReason")
        .and_then(Value::as_str)
        .ok_or(AgentEditError::WireMalformed)?
        .to_owned();
    let content = message
        .get("content")
        .and_then(Value::as_array)
        .ok_or(AgentEditError::WireMalformed)?;
    let mut text = String::new();
    for block in content {
        let block = block.as_object().ok_or(AgentEditError::WireMalformed)?;
        match block.get("type").and_then(Value::as_str) {
            Some("text") => text.push_str(
                block
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or(AgentEditError::WireMalformed)?,
            ),
            Some(_) => {}
            None => return Err(AgentEditError::WireMalformed),
        }
    }
    Ok((reason, text))
}

fn decode_reply(text: &str) -> Result<AgentEditReplacement, AgentEditError> {
    let reply: Reply =
        serde_json::from_str(text.trim()).map_err(|_| AgentEditError::ReplacementMalformed)?;
    Ok(AgentEditReplacement {
        text: reply.replacement,
    })
}
