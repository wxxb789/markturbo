//! Build an offline, metadata-only machine receipt for one Goal 07 Revision capture.
//!
//! This binary has no provider, credential, endpoint, or network boundary. It
//! consumes owner-local capture data, reuses the production Review and Revision
//! validators, and writes only digests, sizes, ranges, and other machine facts
//! to a create-new receipt.

use std::{env, ffi::OsString, path::PathBuf, process::ExitCode};

mod capture;
mod decisions;
mod io_guard;
mod receipt;
#[cfg(test)]
mod tests;

const INPUT_SCHEMA: &str = "markturbo-goal-07-revision-capture-v2";
const RECEIPT_SCHEMA: &str = "markturbo-goal-07-machine-receipt-v2";
const RUNNER_SCHEMA: &str = "markturbo-local-diff-receipt-v2";
const CORPUS_VERSION: &str = "goal-01-v1";
const MAX_CAPTURE_BYTES: usize = 16 * 1024 * 1024;
const MAX_DECISION_BYTES: usize = 256 * 1024;

#[derive(Debug)]
struct Arguments {
    inputs: Vec<PathBuf>,
    receipt: PathBuf,
    runner_sha256: String,
    expected_runner_sha256: Option<String>,
    decisions: Vec<PathBuf>,
}

fn main() -> ExitCode {
    if env::args_os()
        .skip(1)
        .any(|argument| argument == "--help" || argument == "-h")
    {
        print_help();
        return ExitCode::SUCCESS;
    }

    match run() {
        Ok(receipt_sha256) => {
            println!("GOAL07_MACHINE_RECEIPT_SHA256={receipt_sha256}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("Goal 07 machine evaluation did not complete: {message}");
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    println!(
        "usage: markturbo-goal07-evaluate --input <capture.json> --receipt <new-receipt.json> --runner-sha256 <sha256> [--expect-runner-sha256 <sha256>] [--decisions <owner-decisions.json> ...]\n\n\
         Reads one private, owner-local Goal 07 Revision capture completely offline.\n\
         The runner hash must be measured externally and supplied explicitly; this\n\
         portable binary does not self-hash. The create-new receipt contains only\n\
         machine metadata and digests, never source, answers, rationale, paths, or\n\
         owner intent judgments. Repeatable decisions files are matched by\n\
         artifact_id; a missing file leaves that case uncomposed. Each file\n\
         must carry the proposal/source/snapshot binding emitted with the same\n\
         capture, and approved output records only opaque digests."
    );
}

fn run() -> Result<String, String> {
    let arguments = parse_arguments(env::args_os().skip(1))?;
    io_guard::validate_digest(&arguments.runner_sha256, "runner SHA-256", false)?;
    if let Some(expected) = &arguments.expected_runner_sha256 {
        io_guard::validate_digest(expected, "expected runner SHA-256", false)?;
        if expected != &arguments.runner_sha256 {
            return Err("runner SHA-256 does not match the expected external anchor".to_owned());
        }
    }
    let captures = arguments
        .inputs
        .iter()
        .map(|path| {
            io_guard::read_private_file(path, MAX_CAPTURE_BYTES, "capture input")
                .and_then(|bytes| capture::parse_capture(&bytes))
        })
        .collect::<Result<Vec<_>, _>>()?;
    capture::validate_capture_set(&captures)?;
    let decisions = decisions::read_decisions_for_captures(&arguments.decisions, &captures)?;
    let receipt = receipt::build_receipt(&captures, &arguments.runner_sha256, &decisions)?;
    let receipt_bytes = serde_json::to_vec_pretty(&receipt)
        .map_err(|_| "could not serialize machine receipt".to_owned())?;
    io_guard::write_create_new(&arguments.receipt, &receipt_bytes)?;
    let mut file_bytes = receipt_bytes;
    file_bytes.push(b'\n');
    Ok(mt_core::hex::sha256(&file_bytes))
}

fn parse_arguments(arguments: impl IntoIterator<Item = OsString>) -> Result<Arguments, String> {
    let mut input = Vec::new();
    let mut receipt = None;
    let mut runner_sha256 = None;
    let mut expected_runner_sha256 = None;
    let mut decisions = Vec::new();
    let mut values = arguments.into_iter();

    while let Some(flag) = values.next() {
        let flag_text = flag
            .to_str()
            .ok_or_else(|| "command-line argument is not valid UTF-8".to_owned())?;
        match flag_text {
            "--input" => push_path(&mut input, values.next(), "input")?,
            "--receipt" | "--output" => set_path(&mut receipt, values.next(), "receipt")?,
            "--runner-sha256" => {
                if runner_sha256.is_some() {
                    return Err("runner SHA-256 was specified more than once".to_owned());
                }
                runner_sha256 = Some(
                    values
                        .next()
                        .and_then(|value| value.into_string().ok())
                        .ok_or_else(|| "runner SHA-256 is required".to_owned())?,
                );
            }
            "--expect-runner-sha256" => {
                if expected_runner_sha256.is_some() {
                    return Err("expected runner SHA-256 was specified more than once".to_owned());
                }
                expected_runner_sha256 = Some(
                    values
                        .next()
                        .and_then(|value| value.into_string().ok())
                        .ok_or_else(|| "expected runner SHA-256 is required".to_owned())?,
                );
            }
            "--decisions" => push_path(&mut decisions, values.next(), "decisions")?,
            "--help" | "-h" => return Err("help requested".to_owned()),
            _ => return Err("unrecognized evaluation argument".to_owned()),
        }
    }

    Ok(Arguments {
        inputs: if input.is_empty() {
            return Err("capture input is required".to_owned());
        } else {
            input
        },
        receipt: receipt.ok_or_else(|| "new receipt path is required".to_owned())?,
        runner_sha256: runner_sha256.ok_or_else(|| "runner SHA-256 is required".to_owned())?,
        expected_runner_sha256,
        decisions,
    })
}

fn set_path(
    slot: &mut Option<PathBuf>,
    value: Option<OsString>,
    label: &str,
) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!("{label} path was specified more than once"));
    }
    let value = value.ok_or_else(|| format!("{label} path is required"))?;
    if value.is_empty() {
        return Err(format!("{label} path is required"));
    }
    *slot = Some(PathBuf::from(value));
    Ok(())
}

fn push_path(slot: &mut Vec<PathBuf>, value: Option<OsString>, label: &str) -> Result<(), String> {
    let value = value.ok_or_else(|| format!("{label} path is required"))?;
    if value.is_empty() {
        return Err(format!("{label} path is required"));
    }
    slot.push(PathBuf::from(value));
    Ok(())
}
