use hadron_core::{DetectorReport, DiagnosticLevel, StructuredDiagnostic};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct CargoJsonEnvelope {
    reason: String,
    #[serde(default)]
    message: Option<RustcDiagnostic>,
}

#[derive(Debug, Deserialize)]
struct RustcDiagnostic {
    level: String,
    message: String,
    #[serde(default)]
    code: Option<RustcCode>,
    #[serde(default)]
    spans: Vec<RustcSpan>,
    #[serde(default)]
    rendered: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RustcCode {
    code: String,
}

#[derive(Debug, Deserialize)]
struct RustcSpan {
    file_name: String,
    line_start: u32,
    is_primary: bool,
}

/// Parses `cargo check --message-format=json` or `cargo clippy --message-format=json` output.
pub fn parse_cargo_json_diagnostics(stdout: &str) -> (u32, u32, Vec<StructuredDiagnostic>) {
    let mut errors = 0u32;
    let mut warnings = 0u32;
    let mut diagnostics = Vec::new();

    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(env) = serde_json::from_str::<CargoJsonEnvelope>(trimmed) else {
            continue;
        };
        if env.reason != "compiler-message" {
            continue;
        }
        let Some(msg) = env.message else {
            continue;
        };

        // Ignore summary lines like "aborting due to 1 previous error" that carry no span.
        let primary_span = msg
            .spans
            .iter()
            .find(|s| s.is_primary)
            .or_else(|| msg.spans.first());

        let level = match msg.level.as_str() {
            "error" | "error: internal compiler error" => {
                if primary_span.is_none() && msg.message.starts_with("aborting due to") {
                    continue;
                }
                errors += 1;
                DiagnosticLevel::Error
            }
            "warning" => {
                if primary_span.is_none() && msg.message.contains("generated") {
                    continue;
                }
                warnings += 1;
                DiagnosticLevel::Warning
            }
            _ => continue,
        };

        let (file, line_num) = match primary_span {
            Some(sp) => (PathBuf::from(&sp.file_name), sp.line_start),
            None => (PathBuf::from("<workspace>"), 0),
        };

        diagnostics.push(StructuredDiagnostic {
            code: msg.code.map(|c| c.code),
            level,
            file,
            line: line_num,
            message: msg.message,
            rendered_span: msg.rendered.unwrap_or_default(),
        });
    }

    (errors, warnings, diagnostics)
}

/// Parses standard `cargo test` human output into test counts and structured failure debris.
pub fn parse_cargo_test_output(exit_ok: bool, stdout: &str, stderr: &str) -> DetectorReport {
    let mut passed_tests = 0u32;
    let mut failed_tests = 0u32;
    let mut diagnostics = Vec::new();

    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("test ")
            && let Some(test_name) = rest.strip_suffix(" ... FAILED")
        {
            diagnostics.push(StructuredDiagnostic {
                code: Some("TEST_FAIL".to_string()),
                level: DiagnosticLevel::TestFailure,
                file: PathBuf::from("tests"),
                line: 0,
                message: format!("test `{}` failed", test_name.trim()),
                rendered_span: extract_failure_block(stdout, test_name.trim()),
            });
        } else if let Some(summary) = trimmed.strip_prefix("test result:") {
            // e.g. "test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
            for part in summary.split(';') {
                let tokens: Vec<&str> = part.split_whitespace().collect();
                for window in tokens.windows(2) {
                    if window[1] == "passed"
                        && let Ok(n) = window[0].parse::<u32>()
                    {
                        passed_tests += n;
                    } else if window[1] == "failed"
                        && let Ok(n) = window[0].parse::<u32>()
                    {
                        failed_tests += n;
                    }
                }
            }
        }
    }

    if !exit_ok && diagnostics.is_empty() {
        let combined_tail: String = stderr
            .lines()
            .rev()
            .take(15)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        diagnostics.push(StructuredDiagnostic {
            code: Some("DETECTOR_ERR".to_string()),
            level: DiagnosticLevel::TestFailure,
            file: PathBuf::from("tests"),
            line: 0,
            message: "test harness exited non-zero".to_string(),
            rendered_span: combined_tail,
        });
    }

    let total_tests = passed_tests + failed_tests;
    DetectorReport {
        passed: exit_ok && failed_tests == 0,
        total_tests,
        passed_tests,
        failed_tests,
        timed_out: false,
        diagnostics,
    }
}

fn extract_failure_block(stdout: &str, test_name: &str) -> String {
    let header = format!("---- {test_name} stdout ----");
    if let Some(start) = stdout.find(&header) {
        let after = &stdout[start + header.len()..];
        let block: String = after
            .lines()
            .skip_while(|l| l.trim().is_empty())
            .take_while(|l| !l.starts_with("---- ") && !l.starts_with("failures:"))
            .take(20)
            .collect::<Vec<_>>()
            .join("\n");
        return block;
    }
    String::new()
}
