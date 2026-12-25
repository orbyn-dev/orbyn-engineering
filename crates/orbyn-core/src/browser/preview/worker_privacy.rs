//! Pre-transmission privacy classifier for worker preview surfaces.
//!
//! Fails closed (`PrivacyDecision::Suppress`) on password focus, non-HTTP(S) schemes,
//! private/auth hosts (both apex and subdomains), encoded/SPA-hash auth routes, and
//! sensitive page titles.

/// Maximum recursive unwrapping depth for `view-source:` / `blob:` wrappers.
const MAX_SCHEME_UNWRAP_DEPTH: usize = 4;

/// Outcome of evaluating whether a surface may transmit live pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrivacyDecision {
    Allow,
    Suppress { reason: String },
}

impl PrivacyDecision {
    pub fn is_suppressed(&self) -> bool {
        matches!(self, Self::Suppress { .. })
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Allow => None,
            Self::Suppress { reason } => Some(reason.as_str()),
        }
    }
}

/// Private/auth hosts (matched both as bare apex and as `*.<host>`).
const PRIVATE_HOSTS: &[&str] = &[
    "accounts.google.com",
    "login.microsoftonline.com",
    "login.live.com",
    "appleid.apple.com",
    "idmsa.apple.com",
    "signin.aws.amazon.com",
    "login.salesforce.com",
    "vault.bitwarden.com",
    "1password.com",
    "auth0.com",
    "okta.com",
    "onelogin.com",
    "duosecurity.com",
];

/// Auth/secret path segment tokens matched at `/`, `.`, `-`, `_`, or end boundaries.
const PRIVATE_PATH_TOKENS: &[&str] = &[
    "oauth",
    "oauth2",
    "authorize",
    "signin",
    "sign-in",
    "login",
    "log-in",
    "sso",
    "saml",
    "mfa",
    "2fa",
    "two-factor",
    "two_factor",
    "passkey",
    "webauthn",
    "reset-password",
    "forgot-password",
    "password",
    "passwords",
    "keychain",
    "secrets",
];

/// Page title fragments indicating auth, secret dialogs, or 2FA prompts.
const PRIVATE_TITLE_MARKERS: &[&str] = &[
    "sign in",
    "log in",
    "login",
    "password",
    "passkey",
    "two-factor",
    "2fa",
    "authenticator",
    "verification code",
    "one-time code",
    "keychain",
    "secret key",
    "security key",
    "authorize application",
    "oauth",
];

/// Pre-transmission privacy classifier.
pub fn classify_private_surface(
    url: &str,
    title: &str,
    has_password_focus: bool,
) -> PrivacyDecision {
    if has_password_focus {
        return PrivacyDecision::Suppress {
            reason: "Password field focused".into(),
        };
    }

    let Some(unwrapped) = unwrap_nested_schemes(url.trim()) else {
        return PrivacyDecision::Suppress {
            reason: "Private origin hidden (nested or unknown scheme)".into(),
        };
    };

    if unwrapped.is_empty() {
        return PrivacyDecision::Suppress {
            reason: "Private origin hidden (unknown surface)".into(),
        };
    }

    let lower_url = unwrapped.to_ascii_lowercase();
    let Some((host, remainder)) = split_http_host_and_remainder(&lower_url) else {
        return PrivacyDecision::Suppress {
            reason: "Non-HTTP surface hidden".into(),
        };
    };

    if host.is_empty() {
        return PrivacyDecision::Suppress {
            reason: "Private origin hidden (missing host)".into(),
        };
    }

    if is_private_host(host) {
        return PrivacyDecision::Suppress {
            reason: "Private auth origin hidden".into(),
        };
    }

    let (raw_path, raw_fragment) = split_path_and_fragment(remainder);
    let decoded_path = normalize_route_for_matching(raw_path);

    if (host == "github.com" || host.ends_with(".github.com"))
        && (route_has_auth_token(&decoded_path, "login")
            || route_has_auth_token(&decoded_path, "session")
            || route_has_auth_token(&decoded_path, "sessions"))
    {
        return PrivacyDecision::Suppress {
            reason: "Private auth origin hidden".into(),
        };
    }

    if route_matches_any_private_token(&decoded_path) {
        return PrivacyDecision::Suppress {
            reason: "Authentication surface hidden".into(),
        };
    }

    if let Some(fragment) = raw_fragment {
        let decoded_fragment = normalize_route_for_matching(fragment);
        if route_matches_any_private_token(&decoded_fragment) {
            return PrivacyDecision::Suppress {
                reason: "Authentication surface hidden".into(),
            };
        }
    }

    let lower_title = title.trim().to_ascii_lowercase();
    if !lower_title.is_empty()
        && PRIVATE_TITLE_MARKERS
            .iter()
            .any(|marker| lower_title.contains(marker))
    {
        return PrivacyDecision::Suppress {
            reason: "Sensitive dialog or auth page hidden".into(),
        };
    }

    PrivacyDecision::Allow
}

fn unwrap_nested_schemes(mut input: &str) -> Option<&str> {
    for _ in 0..MAX_SCHEME_UNWRAP_DEPTH {
        let lower = input.to_ascii_lowercase();
        if lower.starts_with("view-source:") {
            input = input["view-source:".len()..].trim();
        } else if lower.starts_with("blob:") {
            input = input["blob:".len()..].trim();
        } else {
            return Some(input);
        }
    }
    None
}

fn split_http_host_and_remainder(lower_url: &str) -> Option<(&str, &str)> {
    let rest = lower_url
        .strip_prefix("https://")
        .or_else(|| lower_url.strip_prefix("http://"))?;
    let (authority, remainder) = match rest.find(['/', '\\', '?', '#']) {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let raw_host = if let Some(stripped) = host_port.strip_prefix('[') {
        stripped.split(']').next().unwrap_or(host_port)
    } else {
        host_port.split(':').next().unwrap_or(host_port)
    };
    let host = raw_host.trim_end_matches('.');
    Some((host, remainder))
}

fn is_private_host(host: &str) -> bool {
    PRIVATE_HOSTS.iter().any(|entry| {
        host == *entry
            || (host.len() > entry.len()
                && host.ends_with(entry)
                && host.as_bytes()[host.len() - entry.len() - 1] == b'.')
    })
}

fn split_path_and_fragment(remainder: &str) -> (&str, Option<&str>) {
    let (before_hash, fragment) = match remainder.find('#') {
        Some(idx) => (&remainder[..idx], Some(&remainder[idx + 1..])),
        None => (remainder, None),
    };
    let path_only = before_hash.split('?').next().unwrap_or(before_hash);
    (path_only, fragment)
}

fn percent_decode_once(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn normalize_route_for_matching(raw: &str) -> String {
    let once = percent_decode_once(raw);
    let twice = percent_decode_once(&once);
    twice.replace('\\', "/").to_ascii_lowercase()
}

fn route_matches_any_private_token(route: &str) -> bool {
    PRIVATE_PATH_TOKENS
        .iter()
        .any(|token| route_has_auth_token(route, token))
}

fn is_token_boundary(byte: u8) -> bool {
    matches!(byte, b'/' | b'.' | b'-' | b'_' | b'?' | b'!' | b'=')
}

fn route_has_auth_token(route: &str, token: &str) -> bool {
    let bytes = route.as_bytes();
    let t_bytes = token.as_bytes();
    if t_bytes.is_empty() || bytes.len() < t_bytes.len() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = route[start..].find(token) {
        let idx = start + rel;
        let end = idx + t_bytes.len();
        let left_ok = idx == 0 || is_token_boundary(bytes[idx - 1]);
        let right_ok = end == bytes.len() || is_token_boundary(bytes[end]);
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}
