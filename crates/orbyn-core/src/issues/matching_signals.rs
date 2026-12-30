//! Deterministic, untrusted-text-safe signal extraction and scoring for issue matching.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use orbyn_contracts::{IssueDetail, IssueSummary};
use regex::Regex;

use crate::issues::shared::frame;

const MAX_TITLE_BYTES: usize = 512;
const MAX_BODY_BYTES: usize = 8 * 1024;
const MAX_COMMENT_BYTES: usize = 2 * 1024;
const MAX_COMMENTS_EXAMINED: usize = 3;
pub(crate) const MAX_EVIDENCE_CHARS: usize = 96;

static RE_RUST_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bE\d{4}\b").unwrap());
static RE_ERR_CONST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:(?:ERR|SQLITE|SQLSTATE|ENOENT|EACCES|ECONNREFUSED|ECONNRESET|ETIMEDOUT|EPIPE|SIGSEGV|SIGABRT)_[A-Z0-9_]{2,}|ENOENT|EACCES|ECONNREFUSED|ECONNRESET|ETIMEDOUT|EPIPE|EADDRINUSE)\b").unwrap()
});
static RE_HTTP_PAIR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([45]\d{2})\s+([a-z][a-z0-9_]{2,40})\b").unwrap());
static RE_HTTP_CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bhttp\s*([45]\d{2})\b").unwrap());
static RE_EXCEPTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b([A-Z][A-Za-z0-9]{2,40}(?:Error|Exception|Panic|Failure))\b").unwrap()
});
static RE_BACKTICK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\r\n]{2,80})`").unwrap());
static RE_FILE_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:\b(?:crates|src|web|docs|scripts|desktop|engine-host)/[A-Za-z0-9_./-]{2,80}\b|\b[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+\.(?:rs|ts|tsx|js|mjs|sql|css|py|go|json|toml|yml|yaml)\b|\b[A-Za-z0-9_-]{2,48}\.(?:rs|ts|tsx|mjs|sql|toml)\b)").unwrap()
});
static RE_MODULE_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([a-z][a-z0-9_]{1,32}(?:::[A-Za-z0-9_]{1,40})+)\b").unwrap());
static RE_SEMVER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bv?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)\b|\bv(\d+\.\d+)\b").unwrap()
});
static RE_PLATFORM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(macos|mac\s+os|darwin|apple\s+silicon|windows|win32|linux|ubuntu|debian|arm64|aarch64|x86_64)\b").unwrap()
});
static RE_ROUTE_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/(?:api|ws|agui)/[A-Za-z0-9_{}./-]{2,80}").unwrap());
static RE_ENV_FLAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bORBYN_[A-Z0-9_]{2,64}\b").unwrap());
static RE_CLI_CMD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:cargo|npm|npx|git|gh|orbyn)\s+[a-z0-9_-]+(?:\s+[a-z0-9_.-]+)?").unwrap()
});
static RE_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://[^\s)>`]+").unwrap());

const STOPWORDS: &[&str] = &[
    "about",
    "actual",
    "after",
    "again",
    "all",
    "also",
    "and",
    "another",
    "any",
    "are",
    "around",
    "because",
    "been",
    "before",
    "behavior",
    "being",
    "between",
    "both",
    "broken",
    "bug",
    "but",
    "can",
    "cannot",
    "cant",
    "could",
    "crash",
    "crashes",
    "did",
    "does",
    "doesnt",
    "doing",
    "done",
    "each",
    "error",
    "errors",
    "even",
    "expected",
    "fail",
    "failed",
    "failing",
    "fails",
    "failure",
    "feature",
    "fix",
    "for",
    "from",
    "getting",
    "had",
    "has",
    "have",
    "having",
    "here",
    "how",
    "into",
    "issue",
    "issues",
    "its",
    "just",
    "keep",
    "like",
    "make",
    "many",
    "more",
    "most",
    "need",
    "not",
    "now",
    "off",
    "only",
    "open",
    "other",
    "our",
    "out",
    "over",
    "please",
    "problem",
    "repro",
    "reproduce",
    "same",
    "see",
    "should",
    "since",
    "some",
    "steps",
    "still",
    "such",
    "than",
    "that",
    "the",
    "their",
    "them",
    "then",
    "there",
    "these",
    "they",
    "this",
    "those",
    "through",
    "trying",
    "unable",
    "under",
    "until",
    "upon",
    "use",
    "used",
    "using",
    "very",
    "want",
    "was",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "why",
    "will",
    "with",
    "without",
    "work",
    "working",
    "works",
    "would",
    "you",
    "your",
];

const GENERIC_LABELS: &[&str] = &[
    "bug",
    "enhancement",
    "feature",
    "duplicate",
    "wontfix",
    "won't fix",
    "question",
    "help wanted",
    "good first issue",
    "triage",
    "stale",
    "invalid",
    "documentation",
    "docs",
];

#[derive(Clone, Debug, Default)]
pub(crate) struct ExtractedSignals {
    pub error_ids: BTreeMap<String, String>,
    pub components: BTreeMap<String, String>,
    pub strict_components: BTreeSet<String>,
    pub versions: BTreeMap<String, String>,
    pub os_platforms: BTreeSet<String>,
    pub repro_tokens: BTreeMap<String, String>,
    pub has_repro_context: bool,
    pub lexical: BTreeSet<String>,
    pub title_lexical: BTreeSet<String>,
}

/// Sanitizes untrusted tracker text into a short single-line snippet with markers stripped.
pub(crate) fn sanitize_snippet(text: &str, max_chars: usize) -> String {
    let stripped = text
        .replace("<<<ISSUE TEXT", " ")
        .replace("ISSUE TEXT>>>", " ");
    let mut collapsed = String::new();
    let mut last_space = true;
    for ch in stripped.chars() {
        let mapped = if ch.is_control() || ch.is_whitespace() {
            ' '
        } else {
            ch
        };
        if mapped == ' ' {
            if !last_space {
                collapsed.push(' ');
                last_space = true;
            }
        } else {
            collapsed.push(mapped);
            last_space = false;
        }
    }
    let trimmed = collapsed.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    let mut out = String::new();
    for ch in trimmed.chars().take(max_chars.saturating_sub(1)) {
        out.push(ch);
    }
    out.push('…');
    out
}

fn push_bounded(map: &mut BTreeMap<String, String>, key: String, display: &str) {
    if !key.is_empty() && !map.contains_key(&key) && map.len() < 48 {
        let clean = sanitize_snippet(display, MAX_EVIDENCE_CHARS);
        if !clean.is_empty() {
            map.insert(key, clean);
        }
    }
}

fn extract_error_ids(text: &str, out: &mut BTreeMap<String, String>) {
    for m in RE_RUST_CODE.find_iter(text) {
        let raw = m.as_str();
        push_bounded(out, format!("err:{}", raw.to_ascii_lowercase()), raw);
    }
    for m in RE_ERR_CONST.find_iter(text) {
        let raw = m.as_str();
        push_bounded(out, format!("err:{}", raw.to_ascii_lowercase()), raw);
    }
    for caps in RE_HTTP_PAIR.captures_iter(text) {
        let code = &caps[1];
        let slug = &caps[2];
        let display = format!("{code} {slug}");
        push_bounded(out, format!("http:{code}:{slug}"), &display);
    }
    for caps in RE_HTTP_CODE.captures_iter(text) {
        let code = &caps[1];
        push_bounded(out, format!("http:{code}"), &format!("HTTP {code}"));
    }
    for caps in RE_EXCEPTION.captures_iter(text) {
        let raw = &caps[1];
        push_bounded(out, format!("exc:{}", raw.to_ascii_lowercase()), raw);
    }
    for caps in RE_BACKTICK.captures_iter(text) {
        let tok = caps[1].trim();
        let lower = tok.to_ascii_lowercase();
        let is_path_or_url = tok.contains('/') || tok.starts_with("http") || tok.ends_with(".rs");
        let is_env_flag = tok.starts_with("ORBYN_");
        let looks_like_error = !is_path_or_url
            && !is_env_flag
            && !tok.contains(' ')
            && (tok.contains('_')
                || lower.contains("error")
                || lower.contains("panic")
                || lower.contains("timeout")
                || lower.contains("refused")
                || lower.contains("denied")
                || lower.contains("untrusted")
                || lower.contains("corrupt"));
        if looks_like_error {
            push_bounded(out, format!("tok:{lower}"), tok);
        }
    }
}

fn is_generic_label(label: &str) -> bool {
    let lower = label.trim().to_ascii_lowercase();
    GENERIC_LABELS.contains(&lower.as_str())
        || lower.starts_with("priority:")
        || lower.starts_with("status:")
        || lower.starts_with("type:")
        || matches!(lower.as_str(), "p0" | "p1" | "p2" | "p3")
}

fn extract_components(summary: &IssueSummary, text: &str, out: &mut ExtractedSignals) {
    for label in &summary.labels {
        let trimmed = label.name.trim();
        if trimmed.is_empty() || is_generic_label(trimmed) {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        let key = format!("label:{lower}");
        push_bounded(&mut out.components, key.clone(), trimmed);
        if lower.starts_with("area:")
            || lower.starts_with("component:")
            || lower.starts_with("comp:")
            || lower.starts_with("mod:")
            || lower.starts_with("crate:")
        {
            out.strict_components.insert(key);
        }
    }
    let text_no_urls = RE_URL.replace_all(text, " ");
    let text_no_routes = RE_ROUTE_PATH.replace_all(&text_no_urls, " ");
    for m in RE_FILE_PATH.find_iter(&text_no_routes) {
        let raw = m.as_str().trim_matches(|c| c == '.' || c == '/');
        let lower = raw.to_ascii_lowercase();
        let key = format!("path:{lower}");
        push_bounded(&mut out.components, key.clone(), raw);
        // Also index file basename if it's a multi-segment path so full vs relative paths match.
        if let Some((_, base)) = lower.rsplit_once('/')
            && base.contains('.')
        {
            push_bounded(&mut out.components, format!("file:{base}"), base);
        }
        out.strict_components.insert(key);
    }
    for caps in RE_MODULE_PATH.captures_iter(&text_no_routes) {
        let raw = &caps[1];
        let key = format!("mod:{}", raw.to_ascii_lowercase());
        push_bounded(&mut out.components, key.clone(), raw);
        out.strict_components.insert(key);
    }
}

fn normalize_platform(raw: &str) -> &'static str {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("mac") || lower == "darwin" || lower.contains("apple") {
        "macos"
    } else if lower.contains("win") {
        "windows"
    } else if lower == "linux" || lower == "ubuntu" || lower == "debian" {
        "linux"
    } else if lower == "arm64" || lower == "aarch64" {
        "arm64"
    } else {
        "x86_64"
    }
}

fn extract_versions(text: &str, out: &mut ExtractedSignals) {
    let text_no_urls = RE_URL.replace_all(text, " ");
    for caps in RE_SEMVER.captures_iter(&text_no_urls) {
        let ver = caps.get(1).or_else(|| caps.get(2)).map(|m| m.as_str());
        if let Some(ver) = ver {
            let key = format!("ver:{}", ver.to_ascii_lowercase());
            push_bounded(&mut out.versions, key, ver);
        }
    }
    for caps in RE_PLATFORM.captures_iter(&text_no_urls) {
        let norm = normalize_platform(&caps[1]);
        let key = format!("plat:{norm}");
        push_bounded(&mut out.versions, key, norm);
        if matches!(norm, "macos" | "windows" | "linux") {
            out.os_platforms.insert(norm.to_owned());
        }
    }
}

fn extract_repro(text: &str, out: &mut ExtractedSignals) {
    for m in RE_ROUTE_PATH.find_iter(text) {
        let route = m
            .as_str()
            .trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '}');
        push_bounded(
            &mut out.repro_tokens,
            format!("route:{}", route.to_ascii_lowercase()),
            route,
        );
    }
    for m in RE_ENV_FLAG.find_iter(text) {
        let flag = m.as_str();
        push_bounded(
            &mut out.repro_tokens,
            format!("flag:{}", flag.to_ascii_lowercase()),
            flag,
        );
    }
    for m in RE_CLI_CMD.find_iter(text) {
        let cmd = sanitize_snippet(m.as_str(), 48);
        push_bounded(
            &mut out.repro_tokens,
            format!("cmd:{}", cmd.to_ascii_lowercase()),
            &cmd,
        );
    }
    let lower = text.to_ascii_lowercase();
    let has_numbered = lower.contains("1.") && lower.contains("2.");
    let has_heading = lower.contains("steps to reproduce")
        || lower.contains("reproduction")
        || lower.contains("repro:")
        || lower.contains("curl ");
    out.has_repro_context = has_numbered || has_heading || !out.repro_tokens.is_empty();
}

pub(crate) fn tokenize_lexical(text: &str) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    let cleaned = RE_URL.replace_all(text, " ");
    for raw in cleaned.split(|c: char| !c.is_ascii_alphanumeric()) {
        let tok = raw.to_ascii_lowercase();
        if tok.len() < 3 || tok.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if STOPWORDS.binary_search(&tok.as_str()).is_ok() {
            continue;
        }
        tokens.insert(tok);
        if tokens.len() >= 120 {
            break;
        }
    }
    tokens
}

/// Extracts bounded signals from a summary alone (used for fast pool pre-filtering when pool > 20).
pub(crate) fn extract_from_summary(summary: &IssueSummary) -> ExtractedSignals {
    let title = frame::cut(&summary.title, MAX_TITLE_BYTES);
    let mut out = ExtractedSignals::default();
    extract_error_ids(title, &mut out.error_ids);
    extract_components(summary, title, &mut out);
    extract_versions(title, &mut out);
    extract_repro(title, &mut out);
    out.title_lexical = tokenize_lexical(title);
    out.lexical = out.title_lexical.clone();
    out
}

/// Extracts bounded signals from a full `IssueDetail` (title + labels + capped body + capped comments).
pub(crate) fn extract_from_detail(detail: &IssueDetail) -> ExtractedSignals {
    let title = frame::cut(&detail.summary.title, MAX_TITLE_BYTES);
    let body = frame::cut(&detail.body, MAX_BODY_BYTES);
    let mut combined = String::with_capacity(title.len() + body.len() + 256);
    combined.push_str(title);
    combined.push('\n');
    combined.push_str(body);
    for comment in detail.comments.iter().take(MAX_COMMENTS_EXAMINED) {
        combined.push('\n');
        combined.push_str(frame::cut(&comment.body, MAX_COMMENT_BYTES));
    }
    let mut out = ExtractedSignals::default();
    extract_error_ids(&combined, &mut out.error_ids);
    extract_components(&detail.summary, &combined, &mut out);
    extract_versions(&combined, &mut out);
    extract_repro(&combined, &mut out);
    out.title_lexical = tokenize_lexical(title);
    out.lexical = tokenize_lexical(&combined);
    out
}
