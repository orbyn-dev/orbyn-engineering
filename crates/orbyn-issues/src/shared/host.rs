//! A tracker host as a person types it: https only, nothing a request could be steered with.

use std::sync::OnceLock;

use orbyn_util::error::{CoreError, Result};
use reqwest::{Client, Url, redirect};

const MAX_REDIRECTS: usize = 3;

pub(crate) fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

/// No proxy, no referer and no redirect to another origin: the token header would follow it.
pub(crate) fn build_client(https_only: bool, unavailable: fn() -> CoreError) -> Result<Client> {
    Client::builder()
        .https_only(https_only)
        .no_proxy()
        .referer(false)
        .redirect(redirect::Policy::custom(|attempt| {
            let same = attempt
                .previous()
                .first()
                .is_some_and(|first| same_origin(first, attempt.url()));
            if same && attempt.previous().len() <= MAX_REDIRECTS {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| unavailable())
}

pub(crate) fn shared_client(unavailable: fn() -> CoreError) -> Result<Client> {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    let client = build_client(true, unavailable)?;
    Ok(CLIENT.get_or_init(|| client).clone())
}

fn refuse(why: &str) -> CoreError {
    CoreError::Invalid(format!("That host is not allowed: {why}."))
}

/// The host normalized (lowercase host, no trailing slash), or why it is refused. It must be `https://`,
/// with no user info, query or fragment, no spaces or control characters, and a path of plain characters.
pub fn validate_host(input: &str) -> Result<String> {
    let text = input.trim();
    if text.chars().any(|c| c.is_whitespace() || c.is_control()) || text.len() > 253 {
        return Err(refuse(
            "it has spaces or control characters, or is too long",
        ));
    }
    let rest = text
        .strip_prefix("https://")
        .ok_or_else(|| refuse("it must start with https://"))?;
    if rest.contains(['?', '#', '\\']) {
        return Err(refuse("it has a query or fragment"));
    }
    let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
    if authority.contains('@') {
        return Err(refuse("it has a user name or password in it"));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    if host.is_empty()
        || host.starts_with(['.', '-'])
        || host.ends_with(['.', '-'])
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        || !host.contains('.') && host != "localhost"
    {
        return Err(refuse("it is not a host name"));
    }
    if let Some(port) = port
        && (port.is_empty() || port.len() > 5 || !port.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(refuse("its port is not a number"));
    }
    let path = path.trim_matches('/');
    if path.split('/').any(|part| part == ".." || part == ".")
        || !path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._~/-".contains(c))
    {
        return Err(refuse("its path has unusual characters"));
    }
    let mut out = format!("https://{}", authority.to_ascii_lowercase());
    if !path.is_empty() {
        out.push('/');
        out.push_str(path);
    }
    Ok(out)
}

/// The one loopback `http` origin a debug build may send a tracker's requests to, so a real-service run can
/// stand in for Linear, Azure DevOps, Forgejo or GitLab: `ORBYN_E2E_TRACKER_ORIGIN_<LINEAR|AZURE|FORGEJO|GITLAB>`. A release
/// build never reads the variable: this function is compiled to `None` there.
#[cfg(debug_assertions)]
pub(crate) fn tracker_origin_override(kind: &str) -> Option<String> {
    let name = format!("ORBYN_E2E_TRACKER_ORIGIN_{}", kind.to_ascii_uppercase());
    loopback_origin(&std::env::var(name).ok()?)
}

#[cfg(not(debug_assertions))]
pub(crate) fn tracker_origin_override(_kind: &str) -> Option<String> {
    None
}

/// `http://127.0.0.1:<port>`, `http://localhost:<port>` or `http://[::1]:<port>` and nothing else: no path, user
/// info, query, other host or other scheme. Anything else is not an origin this override accepts.
#[cfg(any(debug_assertions, test))]
fn loopback_origin(text: &str) -> Option<String> {
    let rest = text.trim().strip_prefix("http://")?;
    let (host, port) = rest.rsplit_once(':')?;
    let loopback = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    let port_ok = !port.is_empty()
        && port.len() <= 5
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port
            .parse::<u32>()
            .is_ok_and(|port| (1..=65535).contains(&port));
    (loopback && port_ok).then(|| format!("http://{host}:{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_https_host_is_normalized() {
        assert_eq!(
            validate_host("https://GitLab.Example.com/").unwrap(),
            "https://gitlab.example.com"
        );
        assert_eq!(
            validate_host(" https://code.example.org:8443/forge/ ").unwrap(),
            "https://code.example.org:8443/forge"
        );
        assert_eq!(
            validate_host("https://dev.azure.com/acme").unwrap(),
            "https://dev.azure.com/acme"
        );
    }

    #[test]
    fn anything_else_is_refused() {
        for bad in [
            "http://gitlab.com",
            "gitlab.com",
            "https://user:pw@gitlab.com",
            "https://gitlab.com?x=1",
            "https://gitlab.com/#frag",
            "https://git lab.com",
            "https://gitlab.com/a/../b",
            "https://gitlab.com/a b",
            "https://-bad.com",
            "https://nodots",
            "https://gitlab.com:abc",
            "https://gitlab.com\\evil.com",
            "ftp://gitlab.com",
            "https://",
            "",
        ] {
            assert!(
                matches!(
                    validate_host(bad),
                    Err(CoreError::Invalid(ref msg)) if msg.contains("not allowed")
                ),
                "{bad:?} must be refused"
            );
        }
    }

    #[test]
    fn only_a_loopback_http_origin_with_a_port_is_an_override() {
        for good in [
            "http://127.0.0.1:8080",
            "http://localhost:9",
            " http://[::1]:65535 ",
        ] {
            assert!(loopback_origin(good).is_some(), "{good:?}");
        }
        for bad in [
            "http://example.com:8080",
            "https://127.0.0.1:8080",
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "http://127.0.0.1:70000",
            "http://127.0.0.1:80/path",
            "http://127.0.0.1:80?x=1",
            "http://user@127.0.0.1:80",
            "http://127.0.0.1.evil.com:80",
            "http://evil.com:80@127.0.0.1:80",
            "http://0.0.0.0:80",
            "ftp://127.0.0.1:80",
            "",
        ] {
            assert!(loopback_origin(bad).is_none(), "{bad:?}");
        }
    }

    #[cfg(not(debug_assertions))]
    #[test]
    fn a_release_build_ignores_the_override_variable() {
        // SAFETY: a single-threaded read of one variable this test sets itself.
        unsafe { std::env::set_var("ORBYN_E2E_TRACKER_ORIGIN_LINEAR", "http://127.0.0.1:1") };
        assert!(tracker_origin_override("linear").is_none());
    }
}
