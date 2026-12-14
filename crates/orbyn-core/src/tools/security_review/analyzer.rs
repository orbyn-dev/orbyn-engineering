//! Deterministic local defensive static analyzer (runs on redacted text only).

use std::sync::OnceLock;

use orbyn_contracts::{
    SecurityFindingDisposition, SecurityFindingSeverity, SecurityReviewFinding,
    SecurityReviewPreviewFile,
};
use regex::Regex;

use crate::redaction::cut_safely;
use crate::util::new_id;

/// Maximum length of a stored redacted evidence snippet.
const MAX_EVIDENCE_CHARS: usize = 200;
const FINDING_SOURCE: &str = "Orbyn Local Static Analyzer (defensive-static-v1)";

struct Rule {
    severity: SecurityFindingSeverity,
    title: &'static str,
    impact: &'static str,
    confidence: &'static str,
    suggested_fix: &'static str,
    pattern: Regex,
}

fn static_rules() -> &'static [Rule] {
    static RULES: OnceLock<Vec<Rule>> = OnceLock::new();
    RULES.get_or_init(|| {
        vec![
            Rule {
                severity: SecurityFindingSeverity::Critical,
                title: "TLS certificate verification disabled",
                impact: "Disabling certificate verification lets an active network attacker intercept or tamper with encrypted traffic.",
                confidence: "high",
                suggested_fix: "Advice only: keep standard TLS certificate verification enabled and configure trusted CA certificates explicitly if needed.",
                pattern: Regex::new(
                    r"(?i)(danger_accept_invalid_certs\s*\(\s*true\s*\)|rejectUnauthorized\s*:\s*false|NODE_TLS_REJECT_UNAUTHORIZED\s*=\s*['\x22]?0|InsecureSkipVerify\s*:\s*true|verify\s*=\s*False)",
                )
                .expect("valid static regex"),
            },
            Rule {
                severity: SecurityFindingSeverity::High,
                title: "Hardcoded secret or credential in source",
                impact: "Credentials committed to source can be extracted from repository history and reused without authorization.",
                confidence: "high",
                suggested_fix: "Advice only: move the credential to an environment variable or platform secret store, rotate the value, and remove it from source.",
                pattern: Regex::new(r"\[hidden: [^\]]+\]").expect("valid static regex"),
            },
            Rule {
                severity: SecurityFindingSeverity::High,
                title: "Dynamic code evaluation",
                impact: "Evaluating dynamic strings allows untrusted input to execute arbitrary code with this process's privileges.",
                confidence: "medium",
                suggested_fix: "Advice only: replace dynamic evaluation with a structured parser or an explicit allowlist of operations.",
                pattern: Regex::new(r"\b(?:eval\s*\(|new\s+Function\s*\()").expect("valid static regex"),
            },
            Rule {
                severity: SecurityFindingSeverity::High,
                title: "Potential shell command injection",
                impact: "Interpolating input into a shell command string can allow arbitrary command execution.",
                confidence: "medium",
                suggested_fix: "Advice only: invoke executables directly with an argument array rather than a shell string, and validate arguments strictly.",
                pattern: Regex::new(
                    r#"(?i)(Command::new\(\s*"(?:sh|bash|cmd)"\s*\)|child_process\.exec\s*\(|execSync\s*\([^)]*(?:\$\{|\+)|subprocess\.[A-Za-z_]+\([^)]*shell\s*=\s*True|os\.system\s*\()"#,
                )
                .expect("valid static regex"),
            },
            Rule {
                severity: SecurityFindingSeverity::High,
                title: "Potential SQL injection via string interpolation",
                impact: "Formatting values directly into SQL statements can allow callers to alter query logic or read unintended rows.",
                confidence: "medium",
                suggested_fix: "Advice only: use parameterized queries with bound placeholders instead of string formatting.",
                pattern: Regex::new(
                    r#"(?i)(?:SELECT|INSERT|UPDATE|DELETE)\b[^\n]*(?:\$\{|\{\}|"\s*\+\s*|\bformat!\s*\()"#,
                )
                .expect("valid static regex"),
            },
            Rule {
                severity: SecurityFindingSeverity::Medium,
                title: "Unescaped HTML rendering",
                impact: "Injecting raw HTML into the DOM can introduce cross-site scripting (XSS) if any part of the string is untrusted.",
                confidence: "medium",
                suggested_fix: "Advice only: render plain text or structured JSX elements instead, or sanitize HTML with a strict allowlist.",
                pattern: Regex::new(r"\b(?:dangerouslySetInnerHTML|\.innerHTML\s*=)")
                    .expect("valid static regex"),
            },
            Rule {
                severity: SecurityFindingSeverity::Low,
                title: "Excess diagnostic detail exposed",
                impact: "Exposing stack traces, backtraces, or raw environment dumps in diagnostics can reveal internal paths, tokens, or architecture details.",
                confidence: "medium",
                suggested_fix: "Advice only: return a concise, stable error message to callers and keep internal diagnostics redacted and bounded.",
                pattern: Regex::new(
                    r"\b(?:error\.stack|err\.stack|std::backtrace|backtrace::Backtrace|env::vars\s*\(|dump_env|DEBUG_DUMP)\b",
                )
                .expect("valid static regex"),
            },
        ]
    })
}

pub(super) fn analyze_redacted_files(
    files: &[SecurityReviewPreviewFile],
) -> Vec<SecurityReviewFinding> {
    let rules = static_rules();
    let mut findings = Vec::new();
    for file in files {
        for (idx, line) in file.redacted_preview.lines().enumerate() {
            let line_no = u32::try_from(idx + 1).ok();
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            for rule in rules {
                if rule.pattern.is_match(line) {
                    findings.push(SecurityReviewFinding {
                        id: new_id(),
                        severity: rule.severity,
                        title: rule.title.to_owned(),
                        impact: rule.impact.to_owned(),
                        path: file.path.clone(),
                        line: line_no,
                        redacted_evidence: cut_safely(trimmed, MAX_EVIDENCE_CHARS),
                        confidence: rule.confidence.to_owned(),
                        suggested_fix: rule.suggested_fix.to_owned(),
                        source: FINDING_SOURCE.to_owned(),
                        disposition: SecurityFindingDisposition::Open,
                    });
                }
            }
        }
    }
    findings
}

pub(super) fn build_summary(reviewed_count: usize, finding_count: usize) -> String {
    let file_word = if reviewed_count == 1 { "file" } else { "files" };
    if finding_count == 0 {
        format!(
            "Reviewed {reviewed_count} selected {file_word}. No concerns reported in the reviewed changes."
        )
    } else {
        let concern_word = if finding_count == 1 {
            "concern"
        } else {
            "concerns"
        };
        format!(
            "Reviewed {reviewed_count} selected {file_word} and reported {finding_count} {concern_word} for your attention."
        )
    }
}
