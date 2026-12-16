//! The built-in profile's argv allowlist: exact switches and values only.

use std::path::Path;

use super::super::{AgentEditError, MANDATORY_FLAGS, PROVIDER_ID, PiProfile};
use super::test_support::provider;

const AGENT_DIR: &str = "/tmp/mt-inline-agent/agent-dir";
const MODEL: &str = "inline-edit-stub";

fn argv() -> Vec<String> {
    let provider = provider();
    PiProfile.argv(Path::new(AGENT_DIR), &provider)
}

fn verify(argv: &[String]) -> Result<(), AgentEditError> {
    PiProfile.verify_argv(argv, Path::new(AGENT_DIR), MODEL)
}

#[test]
fn the_profile_argv_is_accepted_and_contains_every_mandatory_flag() {
    let argv = argv();
    assert!(verify(&argv).is_ok());
    for flag in MANDATORY_FLAGS {
        assert!(argv.iter().any(|token| token == flag), "{flag}");
    }
    assert!(argv.iter().any(|token| token == PROVIDER_ID));
    assert!(argv.iter().any(|token| token == MODEL));
}

#[test]
fn an_unknown_or_extra_flag_is_refused() {
    for extra in [
        "--tools",
        "--api-key",
        "--extension",
        "--system-prompt",
        "--",
        "positional",
        "--no-tools=false",
    ] {
        let mut argv = argv();
        argv.push(extra.to_owned());
        assert_eq!(verify(&argv), Err(AgentEditError::ForbiddenFlag), "{extra}");
    }
}

#[test]
fn a_repeated_flag_is_refused() {
    let mut repeated = argv();
    repeated.push("--no-tools".to_owned());
    assert_eq!(verify(&repeated), Err(AgentEditError::ForbiddenFlag));

    let mut repeated_value = argv();
    repeated_value.push("--mode".to_owned());
    repeated_value.push("json".to_owned());
    assert_eq!(verify(&repeated_value), Err(AgentEditError::ForbiddenFlag));
}

#[test]
fn every_missing_mandatory_flag_is_refused() {
    let base = argv();
    for flag in MANDATORY_FLAGS {
        let mut argv: Vec<String> = Vec::with_capacity(base.len());
        let mut skip_value = false;
        for token in &base {
            if skip_value {
                skip_value = false;
                continue;
            }
            if token == flag {
                skip_value = matches!(flag, "--mode" | "--agent-dir");
                continue;
            }
            argv.push(token.clone());
        }
        assert!(
            matches!(
                verify(&argv),
                Err(AgentEditError::MandatoryFlagMissing | AgentEditError::ForbiddenFlag)
            ),
            "a missing {flag} must not verify"
        );
    }
}

#[test]
fn a_missing_provider_or_model_is_refused() {
    for flag in ["--provider", "--model"] {
        let base = argv();
        let mut argv = Vec::new();
        let mut skip_value = false;
        for token in &base {
            if skip_value {
                skip_value = false;
                continue;
            }
            if token == flag {
                skip_value = true;
                continue;
            }
            argv.push(token.clone());
        }
        assert_eq!(verify(&argv), Err(AgentEditError::MandatoryFlagMissing));
    }
}

#[test]
fn an_invalid_flag_value_is_refused() {
    for (flag, replacement) in [
        ("--mode", "yaml"),
        ("--agent-dir", "/tmp/another-agent-dir"),
        ("--provider", "another-provider"),
        ("--model", "another-model"),
    ] {
        let mut argv = argv();
        let index = argv
            .iter()
            .position(|token| token == flag)
            .expect("the flag");
        argv[index + 1] = replacement.to_owned();
        assert_eq!(verify(&argv), Err(AgentEditError::ForbiddenFlag), "{flag}");
    }
    let mut dangling = argv();
    dangling.pop();
    assert_eq!(
        verify(&dangling),
        Err(AgentEditError::ForbiddenFlag),
        "a value flag without its value"
    );
}

#[test]
fn an_invalid_expected_model_is_refused() {
    for model in ["", " ", " leading", "trailing ", &"m".repeat(201)] {
        assert_eq!(
            PiProfile.verify_argv(&argv(), Path::new(AGENT_DIR), model),
            Err(AgentEditError::ForbiddenFlag),
            "{model:?}"
        );
    }
    assert_eq!(
        PiProfile.verify_argv(&argv(), Path::new(AGENT_DIR), "model\ncontrol"),
        Err(AgentEditError::ForbiddenFlag)
    );
}

#[test]
fn a_control_character_in_any_token_is_refused() {
    let mut boolean = argv();
    boolean[0] = "--print\n".to_owned();
    assert_eq!(verify(&boolean), Err(AgentEditError::ForbiddenFlag));
    let mut value = argv();
    value[1] = "--mode\n".to_owned();
    assert_eq!(verify(&value), Err(AgentEditError::ForbiddenFlag));
}
