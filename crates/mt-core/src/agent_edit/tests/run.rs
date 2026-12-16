//! Real-process runs against the compiled stub: envelope delivery, isolation,
//! limits, cancellation, and image-swap refusal.

#![cfg(any(windows, target_os = "linux"))]

use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{collections::BTreeMap, path::PathBuf};

use super::super::{
    AgentEditAction, AgentEditConsent, AgentEditError, AgentEditReplacement, PreparedAgentEdit,
    RunLimits,
};
use super::super::{MANDATORY_FLAGS, request_envelope};
use super::{Stubs, short_limits};

fn prepare(
    stubs: &mut Stubs,
    mode: &str,
    request: &super::super::AgentEditRequest,
) -> PreparedAgentEdit {
    let (runtime, _candidate) = stubs.runtime_for(mode);
    runtime.prepare(request, None).expect("a prepared run")
}

fn execute(prepared: PreparedAgentEdit) -> Result<AgentEditReplacement, AgentEditError> {
    let mut consent = AgentEditConsent::new();
    let authorization = prepared.authorize(&mut consent).expect("one-use consent");
    prepared.execute(authorization, &AtomicBool::new(false))
}

struct Report {
    cwd: String,
    argv: Vec<String>,
    environment: BTreeMap<String, String>,
    stdin: String,
}

fn report(stubs: &Stubs) -> Report {
    let text = fs::read_to_string(stubs.directory.path().join("record.txt")).expect("the report");
    let mut cwd = String::new();
    let mut argv = Vec::new();
    let mut environment = BTreeMap::new();
    let mut stdin = String::new();
    let mut in_stdin = false;
    for line in text.split('\n') {
        if in_stdin {
            stdin.push_str(line);
            stdin.push('\n');
            continue;
        }
        if let Some(rest) = line.strip_prefix("stdin=") {
            stdin.push_str(rest);
            in_stdin = true;
        } else if let Some(rest) = line.strip_prefix("cwd=") {
            cwd = rest.to_owned();
        } else if let Some(rest) = line.strip_prefix("argv")
            && let Some((_, value)) = rest.split_once('=')
        {
            argv.push(value.to_owned());
        } else if let Some(rest) = line.strip_prefix("env.")
            && let Some((key, value)) = rest.split_once('=')
        {
            environment.insert(key.to_owned(), value.to_owned());
        }
    }
    // The report appends one terminating newline after the stdin payload.
    stdin.truncate(stdin.trim_end_matches('\n').len());
    Report {
        cwd,
        argv,
        environment,
        stdin,
    }
}

#[test]
fn a_run_delivers_the_envelope_and_extracts_the_exact_replacement() {
    let mut stubs = Stubs::new();
    let request = stubs.request(AgentEditAction::Tighten, false);
    let envelope = request_envelope(&request);
    let prepared = prepare(&mut stubs, "record", &request);
    let work = prepared.work_dir().to_path_buf();
    let agent_dir = prepared.agent_dir().to_path_buf();
    let argv = prepared.argv().to_vec();
    // The scratch tree is removed when the prepared run is consumed, so the
    // kernel's canonical spelling of its working directory is captured first.
    #[cfg(unix)]
    let work_canonical = fs::canonicalize(&work).expect("the isolated work dir exists");
    // A host sentinel that must never reach the child.
    // SAFETY: the guard is process-global; this test only asserts the child
    // does not inherit it, and no other test reads these names.
    unsafe {
        std::env::set_var("MARKTURBO_SECRET_SENTINEL", "must-not-leak");
        std::env::set_var("INLINE_AGENT_HOST_SENTINEL", "must-not-leak");
    }
    let result = execute(prepared).expect("the stub run succeeds");
    // SAFETY: matching the set above.
    unsafe {
        std::env::remove_var("MARKTURBO_SECRET_SENTINEL");
        std::env::remove_var("INLINE_AGENT_HOST_SENTINEL");
    }
    assert_eq!(result.text(), format!("\n{}\t", request.selection()));
    assert!(result.text().starts_with('\n'));
    assert!(result.text().ends_with('\t'));

    let report = report(&stubs);
    assert_eq!(
        report.stdin, envelope,
        "stdin carries the envelope verbatim"
    );
    assert!(report.argv.len() >= 2);
    assert_eq!(&report.argv[1..], argv.as_slice(), "argv is the profile's");
    for flag in MANDATORY_FLAGS {
        assert!(report.argv.iter().any(|token| token == flag), "{flag}");
    }
    assert!(
        !report.argv.iter().any(|token| token.contains("alpha")),
        "no source text in argv"
    );
    #[cfg(windows)]
    assert_eq!(
        crate::workspace::long_path(PathBuf::from(&report.cwd).as_path()),
        crate::workspace::long_path(&work)
    );
    #[cfg(unix)]
    assert_eq!(PathBuf::from(&report.cwd), work_canonical);
    assert_eq!(
        report.environment.get("PI_CODING_AGENT_DIR"),
        Some(&agent_dir.to_string_lossy().into_owned())
    );
    assert!(report.environment.contains_key("MARKTURBO_AGENT_EDIT_KEY"));
    for forbidden in [
        "MARKTURBO_SECRET_SENTINEL",
        "INLINE_AGENT_HOST_SENTINEL",
        "COMSPEC",
        "COMPlus_ReadyToRun",
    ] {
        assert!(
            !report.environment.contains_key(forbidden),
            "{forbidden} must not be inherited"
        );
    }
    let allowed: &[&str] = if cfg!(windows) {
        &[
            "SYSTEMROOT",
            "WINDIR",
            "PATH",
            "TEMP",
            "TMP",
            "USERPROFILE",
            "LOCALAPPDATA",
            "APPDATA",
            "PI_CODING_AGENT_DIR",
            "MARKTURBO_AGENT_EDIT_KEY",
        ]
    } else {
        &[
            "PATH",
            "TMPDIR",
            "HOME",
            "PI_CODING_AGENT_DIR",
            "MARKTURBO_AGENT_EDIT_KEY",
        ]
    };
    for key in report.environment.keys() {
        assert!(allowed.contains(&key.as_str()), "{key} is not allowlisted");
    }
    assert!(
        !stubs.sentinels().is_empty(),
        "the approved image really ran"
    );
}

#[test]
fn stream_caps_kill_the_tree_before_the_timeout() {
    let mut stubs = Stubs::new();
    let request = stubs.request(AgentEditAction::Tighten, false);
    let (runtime, _) = stubs.runtime_for("flood");
    let limits = RunLimits {
        timeout: Duration::from_secs(20),
        stdout_cap: 64 * 1024,
        stderr_cap: 64 * 1024,
    };
    let runtime = runtime.with_limits(limits);
    let prepared = runtime.prepare(&request, None).expect("prepared");
    let started = Instant::now();
    assert_eq!(
        execute(prepared).unwrap_err(),
        AgentEditError::StdoutTooLarge
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the cap killed the tree, not the timeout"
    );

    let (runtime, _) = stubs.runtime_for("stderr-flood");
    let runtime = runtime.with_limits(limits);
    let prepared = runtime.prepare(&request, None).expect("prepared");
    assert_eq!(
        execute(prepared).unwrap_err(),
        AgentEditError::StderrTooLarge
    );
}

#[test]
fn a_timeout_kills_the_child_and_its_grandchild() {
    let mut stubs = Stubs::new();
    let request = stubs.request(AgentEditAction::Tighten, false);
    let (runtime, _) = stubs.runtime_for("tree");
    let runtime = runtime.with_limits(RunLimits {
        timeout: Duration::from_millis(1200),
        ..RunLimits::default()
    });
    let prepared = runtime.prepare(&request, None).expect("prepared");
    assert_eq!(execute(prepared).unwrap_err(), AgentEditError::TimedOut);
    assert!(
        stubs
            .sentinels()
            .iter()
            .any(|name| name == "spawned-childsleep"),
        "the grandchild was started before the kill: {:?}",
        stubs.sentinels()
    );
    std::thread::sleep(Duration::from_millis(2500));
    assert!(
        !stubs
            .sentinels()
            .iter()
            .any(|name| name == "child-survived"),
        "the grandchild outlived the timeout: {:?}",
        stubs.sentinels()
    );
}

#[test]
fn cancellation_kills_the_run_and_discards_nothing_into_the_buffer() {
    let mut stubs = Stubs::new();
    let request = stubs.request(AgentEditAction::Tighten, false);
    let (runtime, _) = stubs.runtime_for("sleep");
    let prepared = runtime.prepare(&request, None).expect("prepared");
    let mut consent = AgentEditConsent::new();
    let authorization = prepared.authorize(&mut consent).expect("consent");
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancelled);
    let canceller = std::thread::spawn(move || {
        // Long enough for a freshly copied image to start under Defender.
        std::thread::sleep(Duration::from_millis(1000));
        flag.store(true, Ordering::Release);
    });
    let started = Instant::now();
    let outcome = prepared.execute(authorization, &cancelled);
    canceller.join().expect("the canceller joins");
    assert_eq!(outcome.unwrap_err(), AgentEditError::Cancelled);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "cancellation killed the sleeping child"
    );
    assert!(stubs.sentinels().iter().any(|name| name == "spawned-sleep"));
}

#[test]
fn non_zero_exit_and_non_text_output_are_refused() {
    let mut stubs = Stubs::new();
    let request = stubs.request(AgentEditAction::Tighten, false);
    assert_eq!(
        execute(prepare(&mut stubs, "exit3", &request)).unwrap_err(),
        AgentEditError::ExitFailed
    );
    assert_eq!(
        execute(prepare(&mut stubs, "bad-utf8", &request)).unwrap_err(),
        AgentEditError::StdoutNotUtf8
    );
}

#[test]
fn wire_refusals_hold_end_to_end() {
    let cases = [
        ("stop-length", AgentEditError::AssistantStopped),
        ("stop-error", AgentEditError::AssistantStopped),
        ("aborted", AgentEditError::RunAborted),
        ("no-settled", AgentEditError::WireMissingSettled),
        ("no-message", AgentEditError::WireMissingAssistantMessage),
        ("bad-json", AgentEditError::ReplacementMalformed),
    ];
    let mut stubs = Stubs::new();
    let request = stubs.request(AgentEditAction::Tighten, false);
    for (mode, expected) in cases {
        assert_eq!(
            execute(prepare(&mut stubs, mode, &request)).unwrap_err(),
            expected,
            "{mode}"
        );
    }
    // `retry` proves the reader ignores the intermediate agent_end and the
    // aborted first attempt, and settles on the final answer.
    let replacement = execute(prepare(&mut stubs, "retry", &request)).expect("the retried answer");
    assert_eq!(replacement.text(), format!("\n{}\t", request.selection()));
    // A model that answers with the selected bytes unchanged still returns a
    // parseable replacement; refusing the no-op is the application's step.
    let unchanged = execute(prepare(&mut stubs, "no-change", &request)).expect("a reply");
    assert_eq!(unchanged.text(), request.selection());
}

#[test]
fn an_authorization_binds_one_preparation_only() {
    let mut stubs = Stubs::new();
    let (runtime, _) = stubs.runtime_for("echo");
    let first = runtime
        .prepare(&stubs.request(AgentEditAction::Tighten, false), None)
        .expect("first");
    let second = runtime
        .prepare(&stubs.request(AgentEditAction::Rewrite, false), None)
        .expect("second");
    let mut consent = AgentEditConsent::new();
    let authorization = first.authorize(&mut consent).expect("consent");
    assert_eq!(
        second
            .execute(authorization, &AtomicBool::new(false))
            .unwrap_err(),
        AgentEditError::AuthorizationMismatch
    );
    assert!(
        !stubs.any_spawned(),
        "a mismatched authorization never reaches the image"
    );
}

#[cfg(windows)]
#[test]
fn a_prepared_image_cannot_be_written_deleted_or_renamed() {
    let mut stubs = Stubs::new();
    let request = stubs.request(AgentEditAction::Tighten, false);
    let candidate = stubs.mode("echo");
    let runtime = stubs.runtime(candidate.clone(), short_limits());
    let prepared = runtime.prepare(&request, None).expect("prepared");
    assert!(
        fs::OpenOptions::new().write(true).open(&candidate).is_err(),
        "share-read-only refuses an in-place write"
    );
    assert!(fs::remove_file(&candidate).is_err(), "delete is refused");
    assert!(
        fs::rename(&candidate, candidate.with_extension("moved")).is_err(),
        "rename is refused"
    );
    drop(prepared);
    let replacement = execute(prepare(&mut stubs, "echo", &request)).expect("the verified image");
    assert_eq!(replacement.text(), format!("\n{}\t", request.selection()));
}

#[cfg(unix)]
#[test]
fn a_path_swap_after_verification_executes_the_sealed_image() {
    let mut stubs = Stubs::new();
    let request = stubs.request(AgentEditAction::Tighten, false);
    let candidate = stubs.mode("echo");
    let runtime = stubs.runtime(candidate.clone(), short_limits());
    let prepared = runtime.prepare(&request, None).expect("prepared");
    fs::write(&candidate, b"swapped bytes that must not execute").expect("the path is rewritten");
    let replacement = execute(prepared).expect("the sealed image runs");
    assert_eq!(replacement.text(), format!("\n{}\t", request.selection()));
}
