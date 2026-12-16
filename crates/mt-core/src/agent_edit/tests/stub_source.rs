// Deterministic compiled stub for the inline agent-edit suites. Never part of
// a shipped binary: the test support compiles it with rustc into a scratch
// directory and registers its exact digest in a test-only trust manifest.
//
// Behaviour is selected by the executable's own file stem (`stub-<mode>`), so
// one compiled image serves every protocol case. Every mode writes a
// `spawned-<mode>` sentinel next to the executable first, which is how the
// suites prove a refused or cancelled consent executed nothing. A report
// mode also records argv, cwd, environment and stdin for inspection.

use std::io::{Read, Write};
use std::time::Duration;

fn main() {
    let exe = std::env::current_exe().expect("the stub has an executable path");
    let child_run = std::env::args().any(|arg| arg == "--child");
    let mode = if child_run {
        "childsleep".to_owned()
    } else {
        stub_mode(&exe)
    };
    let directory = exe
        .parent()
        .expect("the stub has a directory")
        .to_path_buf();

    let mut stdin = String::new();
    let _ = std::io::stdin().read_to_string(&mut stdin);
    // Test-only observability: the suite's request instruction names a
    // sentinel directory, so the same assertions work for a copied image and
    // for a Linux memfd whose `/proc/self/exe` has no writable parent. A
    // grandchild takes the directory from the stub's own environment.
    let signal_dir = field(&stdin, "instructions")
        .and_then(|text| {
            let (_, rest) = text.split_once("mt-stub-dir=")?;
            Some(rest.split(';').next().unwrap_or_default().to_owned())
        })
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("MT_STUB_SIGNAL_DIR").map(std::path::PathBuf::from))
        .unwrap_or(directory);
    let _ = std::fs::create_dir_all(&signal_dir);
    let _ = std::fs::write(signal_dir.join(format!("spawned-{mode}")), b"ran");

    match mode.as_str() {
        "record" => {
            record(&signal_dir, &stdin);
            reply(&stdin, "stop", false, true);
        }
        "sleep" => std::thread::sleep(Duration::from_secs(60)),
        "slow" => {
            std::thread::sleep(Duration::from_millis(400));
            reply(&stdin, "stop", false, true);
        }
        "tree" => {
            let target = if cfg!(target_os = "linux") {
                std::path::PathBuf::from("/proc/self/exe")
            } else {
                exe
            };
            let _ = std::process::Command::new(&target)
                .arg("--child")
                .env("MT_STUB_SIGNAL_DIR", &signal_dir)
                .spawn();
            std::thread::sleep(Duration::from_secs(60));
        }
        "childsleep" => {
            std::thread::sleep(Duration::from_secs(2));
            let _ = std::fs::write(signal_dir.join("child-survived"), b"ran");
            std::thread::sleep(Duration::from_secs(60));
        }
        "flood" => {
            let chunk = vec![b'x'; 64 * 1024];
            let mut stdout = std::io::stdout();
            for _ in 0..64 {
                let _ = stdout.write_all(&chunk);
            }
            let _ = stdout.flush();
            std::thread::sleep(Duration::from_secs(30));
        }
        "stderr-flood" => {
            let chunk = vec![b'e'; 64 * 1024];
            let mut stderr = std::io::stderr();
            for _ in 0..16 {
                let _ = stderr.write_all(&chunk);
            }
            let _ = stderr.flush();
            std::thread::sleep(Duration::from_secs(30));
        }
        "exit3" => {
            reply(&stdin, "stop", false, true);
            std::process::exit(3);
        }
        "bad-utf8" => {
            let mut stdout = std::io::stdout();
            let _ = stdout.write_all(&[0xff, 0xfe, b'\n']);
        }
        "stop-length" => reply(&stdin, "length", false, true),
        "stop-error" => reply(&stdin, "error", false, true),
        "aborted" => reply(&stdin, "stop", true, true),
        "no-settled" => reply(&stdin, "stop", false, false),
        "no-message" => {
            println!("{{\"type\":\"message_end\",\"message\":{{\"role\":\"user\",\"content\":\"go\"}}}}");
            println!("{{\"type\":\"agent_settled\",\"aborted\":false}}");
        }
        "bad-json" => reply_text("not a reply"),
        "retry" => {
            println!(
                "{{\"type\":\"message_end\",\"message\":{{\"role\":\"assistant\",\"content\":[],\"stopReason\":\"error\"}}}}"
            );
            println!("{{\"type\":\"agent_end\",\"messages\":[],\"willRetry\":true}}");
            reply(&stdin, "stop", false, true);
        }
        "no-change" => {
            let selection = field(&stdin, "selection").unwrap_or_default();
            reply_text(&format!(
                "{{\"replacement\":{}}}",
                json_string(&selection)
            ));
        }
        _ => reply(&stdin, "stop", false, true),
    }
}

/// The mode a copy selects. On Windows that is the file's own stem
/// (`stub-<mode>.exe`); on Linux the sealed image is an anonymous memfd named
/// `mt-stub-<mode>`, so `/proc/self/exe` names the inode rather than the file.
fn stub_mode(exe: &std::path::Path) -> String {
    let stem = exe
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let name = exe
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if let Some((_, rest)) = name.split_once("mt-stub-") {
        let mode: String = rest
            .split_whitespace()
            .next()
            .unwrap_or("echo")
            .chars()
            .filter(|character| character.is_ascii_alphanumeric() || *character == '-')
            .collect();
        let mode = mode.strip_prefix("stub-").unwrap_or(&mode);
        if !mode.is_empty() {
            return mode.to_owned();
        }
    }
    stem.strip_prefix("stub-").unwrap_or("echo").to_owned()
}

/// A canonical successful answer: the replacement keeps the selected bytes and
/// adds one leading newline and one trailing tab, so a test can assert the
/// exact edge whitespace that crossed the envelope.
fn reply(stdin: &str, stop_reason: &str, aborted: bool, settled: bool) {
    let text = if stop_reason == "stop" {
        let selection = field(stdin, "selection").unwrap_or_default();
        format!("\n{selection}\t")
    } else {
        String::new()
    };
    let payload = format!("{{\"replacement\":{}}}", json_string(&text));
    println!(
        "{{\"type\":\"message_end\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":{}}}],\"stopReason\":\"{stop_reason}\"}}}}",
        json_string(&payload)
    );
    if settled {
        println!(
            "{{\"type\":\"agent_settled\",\"aborted\":{}}}",
            if aborted { "true" } else { "false" }
        );
    }
}

/// One assistant answer whose text blocks carry `payload` verbatim.
fn reply_text(payload: &str) {
    println!(
        "{{\"type\":\"message_end\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":{}}}],\"stopReason\":\"stop\"}}}}",
        json_string(payload)
    );
    println!("{{\"type\":\"agent_settled\",\"aborted\":false}}");
}

fn record(directory: &std::path::Path, stdin: &str) {
    let mut report = String::new();
    report.push_str("cwd=");
    report.push_str(
        &std::env::current_dir()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    report.push('\n');
    for (index, argument) in std::env::args().enumerate() {
        report.push_str(&format!("argv{index}={argument}\n"));
    }
    let mut environment: Vec<(String, String)> = std::env::vars().collect();
    environment.sort();
    for (key, value) in environment {
        report.push_str(&format!("env.{key}={value}\n"));
    }
    report.push_str("stdin=");
    report.push_str(stdin);
    report.push('\n');
    let _ = std::fs::write(directory.join("record.txt"), report);
}

/// The JSON string field `key` of the request envelope, unescaped.
fn field(input: &str, key: &str) -> Option<String> {
    let marker = format!("\"{key}\":\"");
    let start = input.find(&marker)? + marker.len();
    let mut out = String::new();
    let mut chars = input[start..].chars();
    while let Some(character) = chars.next() {
        match character {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let code = u32::from_str_radix(&hex, 16).ok()?;
                    out.push(char::from_u32(code)?);
                }
                _ => return None,
            },
            other => out.push(other),
        }
    }
    None
}

fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            character if (character as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => out.push(character),
        }
    }
    out.push('"');
    out
}
