use std::collections::BTreeMap;

use crate::util::sha256_hex;

pub(super) const MAX_REMOTE_BYTES: usize = 8 * 1024;

pub(super) fn opaque(namespace: &str, pieces: &[&str]) -> String {
    let mut bytes = Vec::new();
    for piece in pieces {
        bytes.extend_from_slice(&(piece.len() as u64).to_be_bytes());
        bytes.extend_from_slice(piece.as_bytes());
    }
    format!("{namespace}_{}", sha256_hex(&bytes))
}

#[derive(Clone)]
pub(super) struct Repository {
    pub(super) canonical: String,
    pub(super) label: String,
}

/// Equivalence is deliberately limited to ordinary HTTPS/SSH/SCP locators.
/// Keep path case and explicit ports; discard userinfo, query and fragment.
pub(super) fn remote_repository(raw: &str) -> Option<Repository> {
    if raw.is_empty()
        || raw.len() > MAX_REMOTE_BYTES
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let (authority, path) = if let Some((scheme, rest)) = raw.split_once("://") {
        if !matches!(scheme.to_ascii_lowercase().as_str(), "https" | "ssh") {
            return None;
        }
        let parsed = reqwest::Url::parse(raw).ok()?;
        parsed.host_str()?;
        let boundary = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        (
            &rest[..boundary],
            rest.get(boundary..)?.trim_start_matches('/'),
        )
    } else {
        if raw.contains("::") || raw.contains('\\') {
            return None;
        }
        let (host, path) = raw.split_once(':')?;
        if host.contains('/')
            || host.len() == 1
            || matches!(host, "http" | "https" | "ssh" | "file" | "git" | "ext")
        {
            return None;
        }
        (host, path)
    };
    let endpoint = authority.rsplit('@').next()?;
    // Validate the endpoint without retaining or returning any userinfo.
    reqwest::Url::parse(&format!("ssh://{endpoint}/"))
        .ok()?
        .host_str()?;
    let path = path.split(['?', '#']).next()?.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if path.is_empty()
        || path.contains('\\')
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return None;
    }
    let lowered = path.to_ascii_lowercase();
    if lowered.contains("%2f") || lowered.contains("%5c") || lowered.contains("%2e") {
        return None;
    }
    Some(Repository {
        canonical: format!("{}/{path}", endpoint.to_ascii_lowercase()),
        label: path.to_owned(),
    })
}

fn local_remote(raw: &str) -> bool {
    if raw.to_ascii_lowercase().starts_with("file:") {
        return true;
    }
    if raw.contains("://") {
        return false;
    }
    let Some(colon) = raw.find(':') else {
        return true;
    };
    (colon == 1 && raw.as_bytes().first().is_some_and(u8::is_ascii_alphabetic))
        || raw[..colon].contains(['/', '\\'])
}

pub(super) fn repository_from_config(bytes: &[u8]) -> std::result::Result<Option<Repository>, ()> {
    let mut remotes = BTreeMap::new();
    for entry in bytes
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let entry = std::str::from_utf8(entry).map_err(|_| ())?;
        let (key, value) = entry.split_once('\n').ok_or(())?;
        // Do not follow arbitrary include files or guess Git URL rewrites.
        if key.starts_with("include.") || key.starts_with("includeif.") || key.starts_with("url.") {
            return Err(());
        }
        let name = key
            .strip_prefix("remote.")
            .and_then(|key| key.strip_suffix(".url"))
            .ok_or(())?;
        if name.is_empty() || value.len() > MAX_REMOTE_BYTES {
            return Err(());
        }
        // Git fetch uses the first URL, including across common/worktree config.
        remotes.entry(name).or_insert(value);
    }
    for name in ["origin", "upstream"] {
        if let Some(raw) = remotes.get(name)
            && !local_remote(raw)
        {
            return Ok(remote_repository(raw));
        }
    }
    Ok(remotes
        .values()
        .filter(|raw| !local_remote(raw))
        .find_map(|raw| remote_repository(raw)))
}
