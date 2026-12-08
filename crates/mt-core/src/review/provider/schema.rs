//! Structured JSON schemas and provider-specific schema adaptation for Review
//! and Revision transport.

use crate::model::Provider;
use crate::review as doc_review;
use crate::review::revision::RevisionLimits;

use super::{REVISION_MAX_ANSWER_BYTES, REVISION_SCHEMA_VERSION};

pub(super) fn domain_review_schema(request: &doc_review::ReviewRequest) -> serde_json::Value {
    let document_quote = serde_json::json!({
        "type": "object", "additionalProperties": false,
        "required": ["kind", "quote"],
        "properties": {
            "kind": {"enum": ["document_quote"]},
            "quote": {
                "type": "string",
                "minLength": 1,
                "maxLength": doc_review::MAX_REVIEW_SOURCE_QUOTE_BYTES
            }
        }
    });
    let skill_file_quote = serde_json::json!({
        "type": "object", "additionalProperties": false,
        "required": ["kind", "path", "quote"],
        "properties": {
            "kind": {"enum": ["agent_skill_file_quote"]},
            "path": {
                "type": "string",
                "minLength": 1,
                "maxLength": doc_review::MAX_REVIEW_GENERATED_TEXT_BYTES
            },
            "quote": {
                "type": "string",
                "minLength": 1,
                "maxLength": doc_review::MAX_REVIEW_SOURCE_QUOTE_BYTES
            }
        }
    });
    let document_wide = serde_json::json!({
        "type": "object", "additionalProperties": false,
        "required": ["kind"],
        "properties": {"kind": {"enum": ["document_wide"]}}
    });
    let (source_anchor, inference_anchor, scope) = match request.scope {
        doc_review::ReviewScope::Document => (
            document_quote.clone(),
            serde_json::json!({"anyOf": [document_quote, document_wide]}),
            serde_json::json!({
                "type": "object", "additionalProperties": false,
                "required": ["kind"],
                "properties": {"kind": {"enum": ["document"]}}
            }),
        ),
        doc_review::ReviewScope::Selection { range, .. } => (
            document_quote.clone(),
            document_quote,
            serde_json::json!({
                "type": "object", "additionalProperties": false,
                "required": ["kind", "range", "missing_context"],
                "properties": {
                    "kind": {"enum": ["selection"]},
                    "range": {
                        "type": "object", "additionalProperties": false,
                        "required": ["start", "end"],
                        "properties": {
                            "start": {"enum": [range.start]},
                            "end": {"enum": [range.end]}
                        }
                    },
                    "missing_context": {"enum": [true]}
                }
            }),
        ),
        doc_review::ReviewScope::AgentSkillPackage => (
            skill_file_quote.clone(),
            skill_file_quote,
            serde_json::json!({
                "type": "object", "additionalProperties": false,
                "required": ["kind"],
                "properties": {"kind": {"enum": ["agent_skill_package"]}}
            }),
        ),
    };
    let source_finding = serde_json::json!({
        "type": "object", "additionalProperties": false,
        "required": ["kind", "text", "anchor"],
        "properties": {
            "kind": {"type": "string", "enum": ["source", "source_statement"]},
            "text": {
                "type": "string",
                "minLength": 1,
                "maxLength": doc_review::MAX_REVIEW_GENERATED_TEXT_BYTES
            },
            "anchor": source_anchor
        }
    });
    let inference_finding = serde_json::json!({
        "type": "object", "additionalProperties": false,
        "required": ["kind", "text", "anchor"],
        "properties": {
            "kind": {"type": "string", "enum": ["inference"]},
            "text": {
                "type": "string",
                "minLength": 1,
                "maxLength": doc_review::MAX_REVIEW_GENERATED_TEXT_BYTES
            },
            "anchor": inference_anchor
        }
    });
    let intent_list = serde_json::json!({
        "type": "array",
        "maxItems": doc_review::MAX_REVIEW_INTENT_LIST_ENTRIES,
        "items": {
            "type": "string",
            "minLength": 1,
            "maxLength": doc_review::MAX_REVIEW_GENERATED_TEXT_BYTES
        }
    });
    serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["schema_version", "scope", "understood_intent", "findings", "clarification_questions"],
        "properties": {
            "schema_version": {"enum": [doc_review::REVIEW_SCHEMA_VERSION]},
            "scope": scope,
            "understood_intent": {
                "type": "object", "additionalProperties": false,
                "required": [
                    "stated_goal", "relevant_context", "constraints", "non_goals",
                    "expected_deliverable", "success_evidence", "inferred_assumptions",
                    "unresolved_decisions"
                ],
                "properties": {
                    "stated_goal": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": doc_review::MAX_REVIEW_GENERATED_TEXT_BYTES
                    },
                    "relevant_context": intent_list,
                    "constraints": intent_list,
                    "non_goals": intent_list,
                    "expected_deliverable": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": doc_review::MAX_REVIEW_GENERATED_TEXT_BYTES
                    },
                    "success_evidence": intent_list,
                    "inferred_assumptions": intent_list,
                    "unresolved_decisions": intent_list
                }
            },
            "findings": {
                "type": "array",
                "maxItems": doc_review::MAX_REVIEW_FINDINGS,
                "items": {"anyOf": [source_finding, inference_finding]}
            },
            "clarification_questions": {
                "type": "array", "maxItems": doc_review::MAX_CLARIFICATION_QUESTIONS,
                "items": {
                    "type": "object", "additionalProperties": false,
                    "required": ["question", "priority", "impact"],
                    "properties": {
                        "question": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": doc_review::MAX_REVIEW_GENERATED_TEXT_BYTES
                        },
                        "priority": {"type": "string", "enum": ["critical", "high", "medium", "low"]},
                        "impact": {
                            "type": ["string", "null"],
                            "maxLength": doc_review::MAX_REVIEW_GENERATED_TEXT_BYTES
                        }
                    }
                }
            }
        }
    })
}

pub(super) fn provider_review_schema(
    request: &doc_review::ReviewRequest,
    provider: Provider,
) -> serde_json::Value {
    let mut schema = domain_review_schema(request);
    if provider == Provider::AnthropicMessages {
        strip_anthropic_unsupported_constraints(&mut schema);
    }
    schema
}

fn domain_revision_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["schema_version", "groups", "question_coverage"],
        "properties": {
            "schema_version": {"enum": [REVISION_SCHEMA_VERSION]},
            "groups": {
                "type": "array",
                "maxItems": RevisionLimits::default().max_changes,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["rationale", "edits"],
                    "properties": {
                        "rationale": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": RevisionLimits::default().max_rationale_bytes
                        },
                        "edits": {
                            "type": "array",
                            "minItems": 1,
                            "maxItems": RevisionLimits::default().max_hunks,
                            "items": {
                                "type": "object",
                                "additionalProperties": false,
                                "required": ["range", "expected_source", "replacement"],
                                "properties": {
                                    "range": {
                                        "type": "object",
                                        "additionalProperties": false,
                                        "required": ["start", "end"],
                                        "properties": {
                                            "start": {"type": "integer", "minimum": 0},
                                            "end": {"type": "integer", "minimum": 0}
                                        }
                                    },
                                    "expected_source": {"type": "string"},
                                    "replacement": {"type": "string"}
                                }
                            }
                        }
                    }
                }
            },
            "question_coverage": {
                "type": "array",
                "maxItems": doc_review::MAX_CLARIFICATION_QUESTIONS,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["question_index", "question_id", "status"],
                    "properties": {
                        "question_index": {"type": "integer", "minimum": 0},
                        "question_id": {"type": "string", "minLength": 1},
                        "status": {
                            "oneOf": [
                                {
                                    "type": "object",
                                    "additionalProperties": false,
                                    "required": ["kind", "change_ids"],
                                    "properties": {
                                        "kind": {"enum": ["represented"]},
                                        "change_ids": {
                                            "type": "array",
                                            "minItems": 1,
                                            "items": {"type": "integer", "minimum": 0}
                                        }
                                    }
                                },
                                {
                                    "type": "object",
                                    "additionalProperties": false,
                                    "required": ["kind", "reason"],
                                    "properties": {
                                        "kind": {"enum": ["intentionally_omitted"]},
                                        "reason": {
                                            "type": "string",
                                            "minLength": 1,
                                            "maxLength": REVISION_MAX_ANSWER_BYTES
                                        }
                                    }
                                },
                                {
                                    "type": "object",
                                    "additionalProperties": false,
                                    "required": ["kind"],
                                    "properties": {
                                        "kind": {"enum": ["not_addressed"]}
                                    }
                                }
                            ]
                        }
                    }
                }
            }
        }
    })
}

pub(super) fn provider_revision_schema(provider: Provider) -> serde_json::Value {
    let mut schema = domain_revision_schema();
    if provider == Provider::AnthropicMessages {
        strip_anthropic_unsupported_constraints(&mut schema);
    }
    schema
}

fn strip_anthropic_unsupported_constraints(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(object) => {
            for key in ["minLength", "maxLength", "maxItems"] {
                object.remove(key);
            }
            for child in object.values_mut() {
                strip_anthropic_unsupported_constraints(child);
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                strip_anthropic_unsupported_constraints(value);
            }
        }
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => {}
    }
}
