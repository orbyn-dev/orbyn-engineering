//! Making engine failure text fit to show. Stderr can hold terminal codes and, when a
//! CLI dumps a request, credentials. A line that looks like a secret is dropped whole,
//! because telling what part of it is the secret is guesswork.

const HIDDEN_LINE: &str = "[a line was hidden because it may hold a credential]";

/// Text that names a credential by key, in lower case.
const KEYED: &[&str] = &[
    "authorization:",
    "bearer ",
    "cookie:",
    "-----begin",
    "api_key=",
    "api_key:",
    "api-key:",
    "api-key=",
    "apikey=",
    "apikey:",
    "password=",
    "password:",
    "passwd=",
    "secret=",
    "secret:",
    "token=",
    "_auth=",
    "_authtoken=",
    "_password=",
    "token:",
];

/// How vendors start their tokens.
const PREFIXES: &[&str] = &[
    "sk-",
    "ghp_",
    "gho_",
    "ghs_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "eyJ",
    "AKIA",
];

const MIN_OPAQUE_CHARS: usize = 32;

/// Removes escape sequences: CSI (`ESC [ ... letter`), OSC (`ESC ] ... BEL` or `ESC \`)
/// and any other two-byte sequence.
fn strip_ansi(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            plain.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for code in chars.by_ref() {
                    if ('@'..='~').contains(&code) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(code) = chars.next() {
                    if code == '\u{7}' {
                        break;
                    }
                    if code == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    plain
}

fn is_uuid(word: &str) -> bool {
    let parts: Vec<&str> = word.split('-').collect();
    parts.iter().map(|part| part.len()).eq([8, 4, 4, 4, 12])
        && word.chars().all(|c| c == '-' || c.is_ascii_hexdigit())
}

/// A long unbroken mix of letters and digits, which prose and paths are not. A path
/// separator alone does not clear it, since base64 uses `/` too, so a word with more
/// than one is taken for a path.
fn is_opaque(word: &str) -> bool {
    if word.chars().count() < MIN_OPAQUE_CHARS || is_uuid(word) {
        return false;
    }
    let token_chars = word
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_+=-/.".contains(c));
    let separators = word.chars().filter(|c| *c == '/').count();
    token_chars
        && separators < 2
        && word.chars().any(|c| c.is_ascii_digit())
        && word.chars().any(|c| c.is_ascii_alphabetic())
}

fn looks_secret(line: &str) -> bool {
    let lower = line.to_lowercase();
    KEYED.iter().any(|key| lower.contains(key))
        || crate::redaction::Redactor::locked()
            .class_of(line)
            .is_some()
        || line
            .split(|c: char| c.is_whitespace() || "=:\"'`,;()[]{}<>".contains(c))
            .any(|word| PREFIXES.iter().any(|prefix| word.starts_with(prefix)) || is_opaque(word))
}

/// Failure text with terminal codes gone and credential-looking lines dropped.
pub fn clean(text: &str) -> String {
    let plain = strip_ansi(text);
    let mut kept: Vec<&str> = Vec::new();
    for line in plain.lines() {
        if !looks_secret(line) {
            kept.push(line);
        } else if kept.last() != Some(&HIDDEN_LINE) {
            kept.push(HIDDEN_LINE);
        }
    }
    kept.join("\n").trim().to_owned()
}

/// True for how the engines put a usage or rate limit stop into words.
pub fn is_limit_failure(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "usage limit",
        "rate limit",
        "hit your limit",
        "limit reached",
        "quota",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

/// Auth failure message for built-in DeepSeek API key storage, pointing to connection settings rather than a CLI.
pub const BUNDLED_DEEPSEEK_AUTH_MESSAGE: &str = "DeepSeek isn't connected. Open connection settings to sign in or check your API key, then try again.";

/// True for DeepSeek and its profiles, which use Orbyn's built-in API key storage.
pub fn is_bundled_engine(engine_id: &str) -> bool {
    engine_id == "deepseek" || engine_id.starts_with("deepseek:")
}

/// True for how the engines say they have no usable login.
pub fn is_sign_in_failure(text: &str) -> bool {
    let lower = text.to_lowercase();
    let no_api_key = lower.contains("no api key") && !lower.contains("no api key required");
    no_api_key
        || [
            "not logged in",
            "not signed in",
            "please run /login",
            "login required",
            "authentication required",
            "authentication_error",
            "auth required",
            "authrequired",
            "invalid api key",
            "missing api key",
            "missing_credential",
            "unauthorized",
            "status 401",
            "401 unauthorized",
            "token has expired",
            "token expired",
            "fx needs access to vercel ai gateway",
            "isn't connected. open connection settings",
        ]
        .iter()
        .any(|phrase| lower.contains(phrase))
}

/// The patterns a URL uses to carry a login or a credential: `scheme://user:pass@` and the values of
/// credential-named query parameters. Compiled once; both are matched without regard to case.
fn outward_patterns() -> &'static (regex::Regex, regex::Regex) {
    static PATTERNS: std::sync::OnceLock<(regex::Regex, regex::Regex)> = std::sync::OnceLock::new();
    PATTERNS.get_or_init(|| {
        (
            regex::Regex::new(r"(?i)\b(https?://)[^/\s@]+@").expect("a fixed URL login pattern"),
            regex::Regex::new(
                r"(?i)([?&](?:token|access_token|refresh_token|id_token|api[_-]?key|access[_-]?key|client_secret|secret|password|passwd|auth|sig|signature|session|code|key)=)[^&#\s]*",
            )
            .expect("a fixed URL credential-query pattern"),
        )
    })
}

/// Extracts a clean human-readable `error.message` from single-line JSON error payloads
/// (or `status prefix: {...}` wrappers), unwrapping up to two nested JSON layers.
fn extract_json_error_message(text: &str) -> Option<String> {
    let mut current = text.trim().to_owned();
    let mut extracted = false;
    for _ in 0..2 {
        let trimmed = current.trim();
        let json_slice = if trimmed.starts_with('{') && trimmed.ends_with('}') {
            trimmed
        } else if trimmed.ends_with('}')
            && let Some(start) = trimmed.find('{')
        {
            let prefix = trimmed[..start].trim();
            if prefix.contains('\n') || !prefix.ends_with(':') {
                break;
            }
            &trimmed[start..]
        } else {
            break;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(json_slice) else {
            break;
        };
        let Some(message) = value
            .pointer("/error/message")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|m| !m.is_empty())
        else {
            break;
        };
        current = message.to_owned();
        extracted = true;
    }
    extracted.then_some(current)
}

/// Engine or endpoint error text fit to show: [`clean`] plus the login and credential values a URL in it
/// carries are removed, so an endpoint that answers with its own address cannot leak one.
pub fn outward(text: &str) -> String {
    let plain = strip_ansi(text);
    let body = extract_json_error_message(&plain).unwrap_or(plain);
    let (userinfo, query) = outward_patterns();
    let without_login = userinfo.replace_all(&body, "$1");
    let without_tokens = query.replace_all(&without_login, "$1[hidden]");
    clean(&without_tokens)
}

/// Prefix shared with the web client (`runFailures.ts`) so transient transport failures
/// show an actionable message and 1-click Resend.
pub const NETWORK_FAILURE_PREFIX: &str = "Could not reach the model provider";

/// True when engine error text indicates a transient network or provider transport failure.
pub fn is_network_failure(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "econnrefused",
        "enotfound",
        "econnreset",
        "etimedout",
        "ehostunreach",
        "enetunreach",
        "provider.transport",
        "connection refused",
        "connection reset",
        "fetch failed",
        "getaddrinfo",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

/// Formats a transport or network failure into a concise, actionable sentence without
/// exposing raw JSON-RPC boilerplate, URLs or credentials.
pub fn network_failure_message(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.starts_with(NETWORK_FAILURE_PREFIX) {
        return trimmed.to_owned();
    }
    let lower = trimmed.to_lowercase();
    let detail = if lower.contains("econnrefused") || lower.contains("connection refused") {
        "connection refused"
    } else if lower.contains("enotfound") || lower.contains("getaddrinfo") {
        "host not found"
    } else if lower.contains("econnreset") || lower.contains("connection reset") {
        "connection reset"
    } else if lower.contains("etimedout") {
        "connection timed out"
    } else if lower.contains("ehostunreach") || lower.contains("enetunreach") {
        "network unreachable"
    } else {
        "network error"
    };
    format!(
        "{NETWORK_FAILURE_PREFIX} ({detail}). Check your connection and send your message again."
    )
}

/// The message for a failed run: clean, and pointing at the vendor's own sign-in when
/// that is the cause, or an actionable network sentence on transient transport errors.
/// Orbyn never runs a sign-in command for anyone.
pub fn failure_message(text: &str, sign_in: Option<&str>) -> String {
    failure_message_for(text, sign_in, None)
}

/// Engine-aware variant of [`failure_message`]: DeepSeek points to connection
/// settings instead of generic CLI sign-in advice.
pub fn failure_message_for(text: &str, sign_in: Option<&str>, engine_id: Option<&str>) -> String {
    let cleaned = outward(text);
    if is_sign_in_failure(&cleaned) {
        if engine_id.is_some_and(is_bundled_engine) {
            return BUNDLED_DEEPSEEK_AUTH_MESSAGE.to_owned();
        }
        return match sign_in {
            Some(command) => {
                format!("This engine is not signed in. Run `{command}`, then try again.")
            }
            None => "This engine is not signed in. Sign in through its own CLI, then try again."
                .to_owned(),
        };
    }
    if is_network_failure(&cleaned) {
        return network_failure_message(&cleaned);
    }
    cleaned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_endpoint_error_loses_its_url_login_and_query_credentials() {
        // A login in a URL is stripped and the rest of the line stays readable.
        let login = outward("Could not reach https://user:pass@agent.test/run: denied");
        assert!(!login.contains("user:pass"), "{login}");
        assert!(
            login.contains("https://agent.test/run") && login.contains("denied"),
            "{login}"
        );

        // A credential-named query has its value replaced where it stands. `?code=` is not a line-level key, so
        // clean() keeps this line and only the query pattern can hide the value: the assertion below fails if
        // that pattern stops matching or stops replacing.
        let code = outward("Could not reach https://agent.test/run?code=abc&x=1: denied");
        assert!(!code.contains("abc"), "{code}");
        assert_eq!(
            code, "Could not reach https://agent.test/run?code=[hidden]&x=1: denied",
            "{code}"
        );
    }

    #[test]
    fn terminal_codes_are_removed() {
        assert_eq!(
            clean("\u{1b}[31merror\u{1b}[0m: \u{1b}]0;title\u{7}boom"),
            "error: boom"
        );
        assert_eq!(clean("cut off \u{1b}"), "cut off");
    }

    #[test]
    fn credential_lines_go_whole_and_the_rest_stay() {
        let dump = [
            "request failed",
            "Authorization: Bearer abc",
            "x-api-key: sk-ant-12345",
            "url=https://x.test/?token=abc123",
            "password: hunter2",
            "the end",
        ]
        .join("\n");
        let shown = clean(&dump);
        for secret in ["abc", "sk-ant", "hunter2"] {
            assert!(!shown.contains(secret), "{shown}");
        }
        assert_eq!(
            shown,
            format!("request failed\n{HIDDEN_LINE}\nthe end"),
            "neighbouring hidden lines fold into one"
        );
    }

    #[test]
    fn bare_tokens_are_caught_by_their_shape() {
        for line in [
            "ghp_0123456789abcdefghijklmnopqrstuvwxyz",
            "key eyJhbGciOiJIUzI1NiJ9.e30.sig",
            "value=\"AbCd0123EfGh4567IjKl8901MnOp2345QrSt\"",
        ] {
            assert_eq!(clean(line), HIDDEN_LINE, "{line}");
        }
    }

    #[test]
    fn ordinary_failures_are_left_readable() {
        for line in [
            "Maximum tokens exceeded for this model",
            "cannot open /usr/local/lib/node_modules/@openai/codex/bin/codex.js",
            "No conversation found with session ID: 550e8400-e29b-41d4-a716-446655440000",
            "invalid api key",
            "The engine exited with code 1",
        ] {
            assert_eq!(clean(line), line);
        }
    }

    #[test]
    fn a_login_failure_names_the_vendors_command_and_nothing_else_does() {
        assert_eq!(
            failure_message(
                "Not logged in · Please run /login",
                Some("claude auth login")
            ),
            "This engine is not signed in. Run `claude auth login`, then try again."
        );
        assert!(failure_message("401 Unauthorized", None).contains("its own CLI"));
        assert!(is_sign_in_failure(
            "fx needs access to Vercel AI Gateway. Run fx login to sign in"
        ));
        assert!(!is_sign_in_failure("fx needs access to the project folder"));
        assert_eq!(failure_message("disk full", Some("x login")), "disk full");
    }

    #[test]
    fn a_secret_in_a_login_failure_does_not_survive() {
        let shown = failure_message("Unauthorized\ntoken=abc", Some("codex login"));
        assert!(!shown.contains("abc"), "{shown}");
    }

    #[test]
    fn outward_extracts_codex_invalid_encrypted_content_json_message() {
        let raw = r#"{ "error": { "code": "invalid_encrypted_content", "message": "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed.", "param": null, "type": "invalid_request_error" } }"#;
        let shown = outward(raw);
        assert_eq!(
            shown,
            "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed."
        );
        assert!(!shown.contains('{'));
        assert!(!shown.contains("invalid_request_error"));
    }

    #[test]
    fn outward_extracts_single_line_status_prefixed_json_error() {
        let raw = r#"unexpected status 400 Bad Request: {"error":{"code":"bad_request","message":"Model unsupported."}}"#;
        assert_eq!(outward(raw), "Model unsupported.");
    }

    #[test]
    fn outward_unwraps_ansi_wrapped_and_nested_json_errors() {
        let ansi_wrapped = "\u{1b}[31m{\"error\":{\"message\":\"ANSI error message.\"}}\u{1b}[0m";
        assert_eq!(outward(ansi_wrapped), "ANSI error message.");

        let nested =
            r#"{"error":{"message":"{\"error\":{\"message\":\"Inner extracted message.\"}}"}}"#;
        assert_eq!(outward(nested), "Inner extracted message.");
    }

    #[test]
    fn outward_leaves_multiline_prose_and_json_without_error_message_unchanged() {
        let multiline =
            "first line failed\nunexpected status 400: {\"error\":{\"message\":\"not extracted\"}}";
        assert_eq!(outward(multiline), multiline);

        let no_message = r#"{"error":{"code":"bad_request","detail":"something"}}"#;
        assert_eq!(outward(no_message), no_message);
    }

    #[test]
    fn outward_keeps_redacting_secrets_inside_extracted_json_error_messages() {
        let with_url_secret = r#"{"error":{"message":"Failed calling https://user:pass@api.example.com/v1?code=supersecret"}}"#;
        let shown_url = outward(with_url_secret);
        assert!(!shown_url.contains("user:pass"), "{shown_url}");
        assert!(!shown_url.contains("supersecret"), "{shown_url}");
        assert_eq!(
            shown_url,
            "Failed calling https://api.example.com/v1?code=[hidden]"
        );

        let with_key = r#"{"error":{"message":"Rejected key sk-proj-1234567890abcdef"}}"#;
        let shown_key = outward(with_key);
        assert!(!shown_key.contains("sk-proj-"), "{shown_key}");
        assert_eq!(shown_key, HIDDEN_LINE);
    }

    #[test]
    fn transport_errors_are_classified_with_clean_actionable_network_messages() {
        for (raw, expected_detail) in [
            (
                "Internal error: fetch failed: ECONNREFUSED 127.0.0.1:443",
                "connection refused",
            ),
            ("getaddrinfo ENOTFOUND api.anthropic.com", "host not found"),
            ("provider.transport: upstream disconnected", "network error"),
            ("read ECONNRESET", "connection reset"),
            ("connect ETIMEDOUT 192.0.2.1:443", "connection timed out"),
        ] {
            assert!(is_network_failure(raw), "{raw}");
            let msg = failure_message(raw, None);
            assert!(msg.starts_with(NETWORK_FAILURE_PREFIX), "{msg}");
            assert!(msg.contains(expected_detail), "{msg}");
            // Idempotent when passed through failure_message a second time.
            assert_eq!(failure_message(&msg, None), msg);
        }
        assert!(!is_network_failure("invalid api key"));
        assert!(!is_network_failure("overloaded"));
        assert!(!is_network_failure("disk full"));
    }

    #[test]
    fn bundled_deepseek_auth_failures_direct_to_connection_settings() {
        for engine in ["deepseek", "deepseek:work"] {
            let msg = failure_message_for("401 Unauthorized", Some("dsh login"), Some(engine));
            assert_eq!(msg, BUNDLED_DEEPSEEK_AUTH_MESSAGE);
            assert!(!msg.contains("its own CLI"));
            assert!(!msg.contains("dsh login"));
            assert!(is_sign_in_failure(&msg));
        }

        // Exact raw dsh missing-credential errors must classify as sign-in failures.
        for raw in [
            r#"no API key for provider route "deepseek-official""#,
            "missing api key for deepseek",
            "error: missing_credential",
        ] {
            assert!(is_sign_in_failure(raw), "{raw}");
            assert_eq!(
                failure_message_for(raw, None, Some("deepseek")),
                BUNDLED_DEEPSEEK_AUTH_MESSAGE,
                "{raw}"
            );
        }
        assert!(!is_sign_in_failure("no api key required for local model"));

        // External CLI engines keep their command or CLI wording.
        assert_eq!(
            failure_message_for(
                "401 Unauthorized",
                Some("claude auth login"),
                Some("claude")
            ),
            "This engine is not signed in. Run `claude auth login`, then try again."
        );
        assert_eq!(
            failure_message_for("authentication required", None, Some("opencode")),
            "This engine is not signed in. Sign in through its own CLI, then try again."
        );
    }
}
