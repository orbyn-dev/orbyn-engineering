/// `git@host:a/b.git` and `ssh://git@host/a/b.git` as an HTTPS URL.
pub(super) fn https_url(url: &str) -> Option<String> {
    if let Some(rest) = url.strip_prefix("ssh://") {
        let rest = rest.split_once('@').map_or(rest, |(_, rest)| rest);
        let (host, path) = rest.split_once('/')?;
        let host = host.split(':').next()?;
        return Some(format!("https://{host}/{path}"));
    }
    let (user, rest) = url.split_once('@')?;
    if user.contains('/') || user.contains(':') {
        return None;
    }
    let (host, path) = rest.split_once(':')?;
    Some(format!("https://{host}/{path}"))
}

pub(super) fn ssh_refused(message: &str) -> bool {
    [
        "Permission denied",
        "publickey",
        "Could not read from remote",
        "Host key verification failed",
        "Connection refused",
    ]
    .iter()
    .any(|sign| message.contains(sign))
}
