use crate::error::{CoreError, Result};
use crate::issues::MAX_SCOPE_BYTES;

/// One connection's collection base: the host without a `dev.azure.com/{org}` path, which organisation it names,
/// and whether it is a `{org}.visualstudio.com` host.
pub(super) fn host_shape(host: &str) -> Result<(String, Option<String>, bool)> {
    let rest = host.strip_prefix("https://").ok_or_else(host_refused)?;
    let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
    // The cloud-host allowlist names bare hosts (`dev.azure.com`, `{org}.visualstudio.com`); a port would send the
    // PAT to `host:port`, which it does not name. (GitLab and Forgejo accept a port for self-managed hosts by
    // design; Linear's fixed host is the one other reader that refuses one.)
    if authority.contains(':') {
        return Err(host_refused());
    }
    let authority = authority.to_ascii_lowercase();
    let name = authority.as_str();
    let path = path.trim_matches('/');
    if name == "dev.azure.com" {
        if path.is_empty() {
            return Ok((format!("https://{authority}"), None, false));
        }
        if !path.contains('/') && plain_segment(path) {
            return Ok((format!("https://{authority}"), Some(path.to_owned()), false));
        }
        return Err(host_refused());
    }
    let Some(org) = name.strip_suffix(".visualstudio.com") else {
        return Err(host_refused());
    };
    if path.is_empty() && plain_segment(org) {
        return Ok((format!("https://{authority}"), Some(org.to_owned()), true));
    }
    Err(host_refused())
}

pub(super) fn host_refused() -> CoreError {
    CoreError::Invalid(
        "An Azure DevOps host is https://dev.azure.com, https://dev.azure.com/<organization> or https://<organization>.visualstudio.com."
            .into(),
    )
}

/// One organisation or project name: plain enough that a request cannot be steered with it. Azure DevOps
/// project names may contain a space; each name is percent-encoded before it becomes a path segment.
pub(super) fn plain_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 128
        && !segment.starts_with(['-', '.', ' '])
        && !segment.ends_with(' ')
        && segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-'))
}

/// The `organization` and `project` of a scope. Azure DevOps work items live per project.
pub(super) fn scope_parts(scope: &str) -> Result<(String, String)> {
    let refused = || CoreError::Invalid("An Azure DevOps scope is organization/project.".into());
    if scope.len() > MAX_SCOPE_BYTES {
        return Err(refused());
    }
    let (org, project) = scope.split_once('/').ok_or_else(refused)?;
    if project.contains('/') || !plain_segment(org) || !plain_segment(project) {
        return Err(refused());
    }
    Ok((org.to_owned(), project.to_owned()))
}

/// A path segment as RFC 3986 allows it, with every byte outside the unreserved set percent-encoded. Names are
/// validated ASCII, so this only ever adds `%20` today, but it is a complete encoder rather than a substitution.
pub(super) fn encode_segment(segment: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0xf) as usize] as char);
        }
    }
    out
}

/// One percent-encoded path segment as text. A segment that is not valid UTF-8 after decoding is refused.
pub(super) fn decode_segment(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = bytes.get(at + 1..at + 3)?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The authority (user and port dropped, lower case) and the raw path segments of a git remote.
pub(super) fn remote_parts(url: &str) -> Option<(String, Vec<String>)> {
    let url = url.trim().trim_end_matches('/');
    let (authority, path) = if let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("ssh://"))
    {
        let (authority, path) = rest.split_once('/')?;
        (authority, path.to_owned())
    } else if url.contains("://") {
        return None;
    } else {
        let (authority, path) = url.split_once(':')?;
        (authority, path.to_owned())
    };
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let authority = authority
        .rsplit_once(':')
        .map_or(authority, |(host, _)| host);
    let segments = path
        .trim_matches('/')
        .split('/')
        .map(str::to_owned)
        .collect();
    Some((authority.to_ascii_lowercase(), segments))
}

/// The organisation and project of an Azure DevOps remote, when the remote is on the connection's host
/// (docs/issues.md, "Scope"). `host` is the stored connection host. Accepted forms are
/// `https://dev.azure.com/{org}/{project}/_git/{repo}` (user info dropped),
/// `git@ssh.dev.azure.com:v3/{org}/{project}/{repo}` (and its `ssh://` twin), and
/// `https://{org}.visualstudio.com/{project}/_git/{repo}` only when the connection host is that same
/// `{org}.visualstudio.com` host. The organisation is then the subdomain. A `.git` ending and a trailing slash
/// are dropped, percent-encoded names are decoded, and exactly the documented segments must remain: anything
/// else, including a remote of another host, is `None`.
pub(crate) fn azure_scope_of_remote(url: &str, host: &str) -> Option<String> {
    let host = host.trim();
    if !host.starts_with("https://") {
        return None;
    }
    let rest = host.strip_prefix("https://")?;
    let (host_authority, host_path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
    let host_authority = host_authority.to_ascii_lowercase();
    let host_name = host_authority
        .rsplit_once(':')
        .map_or(host_authority.as_str(), |(name, _)| name);
    let host_path = host_path.trim_matches('/');
    enum Kind {
        Cloud { org: Option<String> },
        Visual { org: String, authority: String },
    }
    let kind = if host_name == "dev.azure.com" {
        if host_path.is_empty() {
            Kind::Cloud { org: None }
        } else if !host_path.contains('/') && plain_segment(host_path) {
            Kind::Cloud {
                org: Some(host_path.to_owned()),
            }
        } else {
            return None;
        }
    } else {
        let org = host_name.strip_suffix(".visualstudio.com")?;
        if !host_path.is_empty() || !plain_segment(org) {
            return None;
        }
        Kind::Visual {
            org: org.to_owned(),
            authority: host_name.to_owned(),
        }
    };
    let (authority, raw) = remote_parts(url)?;
    let mut segments: Vec<String> = raw
        .iter()
        .map(|segment| decode_segment(segment))
        .collect::<Option<_>>()?;
    if let Some(last) = segments.last_mut()
        && let Some(stripped) = last.strip_suffix(".git")
    {
        *last = stripped.to_owned();
    }
    if segments.last().is_none_or(String::is_empty) {
        return None;
    }
    match kind {
        Kind::Cloud { org } => {
            let (org_segment, project) = if authority == "dev.azure.com" {
                if segments.len() != 4 || segments[2] != "_git" {
                    return None;
                }
                (&segments[0], &segments[1])
            } else if authority == "ssh.dev.azure.com" {
                if segments.len() != 4 || segments[0] != "v3" {
                    return None;
                }
                (&segments[1], &segments[2])
            } else {
                return None;
            };
            if !plain_segment(org_segment) || !plain_segment(project) {
                return None;
            }
            if let Some(host_org) = org
                && !host_org.eq_ignore_ascii_case(org_segment)
            {
                return None;
            }
            Some(format!("{org_segment}/{project}"))
        }
        Kind::Visual {
            org,
            authority: wanted,
        } => {
            if authority != wanted || segments.len() != 3 || segments[1] != "_git" {
                return None;
            }
            let project = &segments[0];
            if !plain_segment(project) {
                return None;
            }
            Some(format!("{org}/{project}"))
        }
    }
}

/// An Azure DevOps comment id: a 64-bit numeric id, up to 19 digits, because that number is what its reaction
/// path takes.
pub(super) fn comment_id_ok(comment: &str) -> Result<()> {
    if comment.is_empty()
        || comment.len() > 19
        || !comment.chars().all(|c| c.is_ascii_digit())
        || comment.parse::<u64>().is_err()
    {
        return Err(CoreError::Invalid(
            "That comment id is not an Azure DevOps comment.".into(),
        ));
    }
    Ok(())
}

/// The host shape `connect_issue_tracker` checks before it saves an Azure DevOps connection.
pub(crate) fn check_connect_host(host: &str) -> Result<()> {
    host_shape(host).map(|_| ())
}

/// The scope shape `connect_issue_tracker` checks before it saves a scope on an Azure DevOps connection.
pub(crate) fn check_connect_scope(scope: &str) -> Result<()> {
    scope_parts(scope).map(|_| ())
}

pub(super) fn key_ok(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 10 || !key.chars().all(|c| c.is_ascii_digit()) {
        return Err(CoreError::Invalid(
            "An Azure DevOps work item key is a number.".into(),
        ));
    }
    Ok(())
}
