//! One bounded adapter run: stdin envelope, capped streams, timeout,
//! cancellation, and a process tree that dies before the call returns.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::AgentEditError;
use super::launch::{self, Containment, LaunchSpec};
use super::trust::PreparedAgentEdit;
use super::wire::{self, AgentEditReplacement};

/// Most a run may take before its process tree is killed.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
/// Most stdout bytes a run may produce before it is killed.
pub const DEFAULT_STDOUT_CAP: usize = 2 * 1024 * 1024;
/// Most stderr bytes a run may produce before it is killed.
pub const DEFAULT_STDERR_CAP: usize = 256 * 1024;

const POLL: Duration = Duration::from_millis(10);

/// Wall-clock and stream budgets one run is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunLimits {
    pub timeout: Duration,
    pub stdout_cap: usize,
    pub stderr_cap: usize,
}

impl Default for RunLimits {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            stdout_cap: DEFAULT_STDOUT_CAP,
            stderr_cap: DEFAULT_STDERR_CAP,
        }
    }
}

/// Run the prepared adapter to completion under its limits.
pub(super) fn run(
    prepared: PreparedAgentEdit,
    cancelled: &AtomicBool,
) -> Result<AgentEditReplacement, AgentEditError> {
    let limits = prepared.limits();
    let envelope = wire::request_envelope(prepared.request());
    let spec = LaunchSpec {
        argv: prepared.argv(),
        environment: prepared.environment(),
        work_dir: prepared.work_dir(),
    };
    let mut child = launch::spawn(prepared.image(), &spec)?;
    let killer = child.killer();
    let stdin = child.take_stdin().ok_or(AgentEditError::SpawnFailed)?;
    let stdout = child.take_stdout().ok_or(AgentEditError::SpawnFailed)?;
    let stderr = child.take_stderr().ok_or(AgentEditError::SpawnFailed)?;
    let out = Arc::new(LimitedSink::new(limits.stdout_cap, killer.clone()));
    let err = Arc::new(LimitedSink::new(limits.stderr_cap, killer));
    let stdin_thread = std::thread::spawn(move || {
        let mut stdin = stdin;
        let _ = stdin.write_all(envelope.as_bytes());
        let _ = stdin.flush();
    });
    let out_thread = {
        let sink = Arc::clone(&out);
        std::thread::spawn(move || sink.pump(stdout))
    };
    let err_thread = {
        let sink = Arc::clone(&err);
        std::thread::spawn(move || sink.pump(stderr))
    };

    let stop = wait_for(&mut child, cancelled, &out, &err, limits.timeout);
    // Sweep descendants that outlived the child, so every inherited pipe is
    // closed and the reader threads finish.
    child.settle();
    let _ = stdin_thread.join();
    let _ = out_thread.join();
    let _ = err_thread.join();

    match stop {
        Stop::Cancelled => Err(AgentEditError::Cancelled),
        Stop::TimedOut => Err(AgentEditError::TimedOut),
        Stop::WaitFailed => Err(AgentEditError::SpawnFailed),
        Stop::OutputTooLarge => {
            if out.overflowed() {
                Err(AgentEditError::StdoutTooLarge)
            } else {
                Err(AgentEditError::StderrTooLarge)
            }
        }
        Stop::Exited(status) => {
            if out.overflowed() {
                return Err(AgentEditError::StdoutTooLarge);
            }
            if err.overflowed() {
                return Err(AgentEditError::StderrTooLarge);
            }
            if !status.success() {
                return Err(AgentEditError::ExitFailed);
            }
            let stdout = out.take_text()?;
            wire::decode_stream(&stdout)
        }
    }
}

enum Stop {
    Exited(std::process::ExitStatus),
    Cancelled,
    TimedOut,
    OutputTooLarge,
    WaitFailed,
}

fn wait_for(
    child: &mut launch::ContainedChild,
    cancelled: &AtomicBool,
    out: &LimitedSink,
    err: &LimitedSink,
    timeout: Duration,
) -> Stop {
    let deadline = Instant::now() + timeout;
    loop {
        if cancelled.load(Ordering::Acquire) {
            child.kill_tree();
            return Stop::Cancelled;
        }
        if out.overflowed() || err.overflowed() {
            child.kill_tree();
            return Stop::OutputTooLarge;
        }
        match child.try_wait() {
            Ok(Some(status)) => return Stop::Exited(status),
            Ok(None) => {}
            Err(_) => {
                child.kill_tree();
                return Stop::WaitFailed;
            }
        }
        if Instant::now() >= deadline {
            child.kill_tree();
            return Stop::TimedOut;
        }
        std::thread::sleep(POLL);
    }
}

/// One capped stream, read incrementally; crossing the cap trips the
/// process tree immediately.
struct LimitedSink {
    cap: usize,
    overflow: AtomicBool,
    bytes: Mutex<Vec<u8>>,
    killer: Containment,
}

impl LimitedSink {
    fn new(cap: usize, killer: Containment) -> Self {
        Self {
            cap,
            overflow: AtomicBool::new(false),
            bytes: Mutex::new(Vec::new()),
            killer,
        }
    }

    fn pump(&self, mut reader: impl Read) {
        let mut chunk = [0_u8; 8 * 1024];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    let mut bytes = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
                    if bytes.len().saturating_add(read) > self.cap {
                        self.overflow.store(true, Ordering::Release);
                        self.killer.kill();
                        break;
                    }
                    bytes.extend_from_slice(&chunk[..read]);
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }

    fn overflowed(&self) -> bool {
        self.overflow.load(Ordering::Acquire)
    }

    fn take_text(&self) -> Result<String, AgentEditError> {
        let mut bytes = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8(std::mem::take(&mut *bytes)).map_err(|_| AgentEditError::StdoutNotUtf8)
    }
}
