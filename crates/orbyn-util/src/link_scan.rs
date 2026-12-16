//! Pure forge PR / issue URL extraction shared across conversation, issues, and source control.

use std::collections::HashSet;

use orbyn_contracts::LinkSuggestionKind;

/// Maximum number of unique links recorded from a single turn.
pub const MAX_LINKS_PER_TURN: usize = 20;

/// One unambiguous PR or issue link extracted from turn output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedLink {
    pub kind: LinkSuggestionKind,
    pub target_key: String,
    pub url: String,
}

/// Extracts unambiguous forge PR and issue URLs from arbitrary text.
///
/// Recognizes:
/// - PRs:
///   - `https://<host>/<owner>/<repo>/pull/<num>` (GitHub)
///   - `https://<host>/<owner>/<repo>/pulls/<num>` (Forgejo / Gitea)
///   - `https://<host>/<group...>/<repo>/-/merge_requests/<num>` (GitLab)
///   - `https://<host>/<owner>/<repo>/pull-requests/<num>` (Bitbucket)
/// - Issues:
///   - `https://<host>/<owner>/<repo>/issues/<num>` (GitHub / Bitbucket / Forgejo)
///   - `https://<host>/<group...>/<repo>/-/issues/<num>` (GitLab)
///
/// Deduplicates per `(kind, target_key)` (case-insensitive) and caps at [`MAX_LINKS_PER_TURN`].
pub fn extract_forge_links(text: &str) -> Vec<DetectedLink> {
    let mut out = Vec::new();
    let mut seen: HashSet<(LinkSuggestionKind, String)> = HashSet::new();
    let mut rest = text;

    while let Some(idx) = rest.find("https://") {
        let candidate = &rest[idx..];
        let end = candidate
            .find(|ch: char| {
                ch.is_whitespace()
                    || matches!(
                        ch,
                        '"' | '\'' | '<' | '>' | '`' | '(' | ')' | '[' | ']' | '{' | '}'
                    )
            })
            .unwrap_or(candidate.len());
        let raw_url = &candidate[..end];
        let trimmed = raw_url.trim_end_matches(|ch: char| {
            matches!(
                ch,
                '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '\''
            )
        });

        if let Some(link) = parse_forge_url(trimmed) {
            let dedup_key = (link.kind, link.target_key.to_ascii_lowercase());
            if seen.insert(dedup_key) {
                out.push(link);
                if out.len() >= MAX_LINKS_PER_TURN {
                    break;
                }
            }
        }

        let advance = idx + end.max("https://".len());
        rest = &rest[advance..];
    }

    out
}

fn parse_forge_url(raw: &str) -> Option<DetectedLink> {
    let without_scheme = raw.strip_prefix("https://")?;
    let without_fragment = without_scheme.split('#').next().unwrap_or(without_scheme);
    let without_query = without_fragment
        .split('?')
        .next()
        .unwrap_or(without_fragment);
    let trimmed = without_query.trim_end_matches('/');
    let mut parts = trimmed.split('/');
    let host = parts.next()?;
    if host.is_empty() || !host.contains('.') || host.contains('@') {
        return None;
    }
    let segments: Vec<&str> = parts.collect();
    if segments.len() < 4 || segments.iter().any(|s| s.is_empty()) {
        return None;
    }

    // Check GitLab `/-/<kind>/<num>` (supports nested groups: `group/subgroup/repo/-/issues/12`).
    if let Some(dash_idx) = segments.iter().position(|&s| s == "-")
        && dash_idx >= 2
        && segments.len() >= dash_idx + 3
    {
        let kind = match segments[dash_idx + 1] {
            "merge_requests" => LinkSuggestionKind::Pull,
            "issues" => LinkSuggestionKind::Issue,
            _ => return None,
        };
        let num = parse_positive_number(segments[dash_idx + 2])?;
        let scope = segments[..dash_idx].join("/");
        let kind_seg = segments[dash_idx + 1];
        return Some(DetectedLink {
            kind,
            target_key: format!("{scope}#{num}"),
            url: format!("https://{host}/{scope}/-/{kind_seg}/{num}"),
        });
    }

    // Standard `<owner>/<repo>/<kind>/<num>` (GitHub, Forgejo/Gitea, Bitbucket).
    let owner = segments[0];
    let repo = segments[1];
    let kind_seg = segments[2];
    let num = parse_positive_number(segments[3])?;
    let kind = match kind_seg {
        "pull" | "pulls" | "pull-requests" => LinkSuggestionKind::Pull,
        "issues" => LinkSuggestionKind::Issue,
        _ => return None,
    };
    let scope = format!("{owner}/{repo}");
    Some(DetectedLink {
        kind,
        target_key: format!("{scope}#{num}"),
        url: format!("https://{host}/{scope}/{kind_seg}/{num}"),
    })
}

fn parse_positive_number(segment: &str) -> Option<u64> {
    if segment.is_empty() || !segment.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num: u64 = segment.parse().ok()?;
    (num > 0).then_some(num)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_and_gitlab_urls() {
        let links = extract_forge_links(
            "https://github.com/acme/app/pull/42 https://gitlab.com/g/s/r/-/issues/7",
        );
        assert_eq!(
            links,
            vec![
                DetectedLink {
                    kind: LinkSuggestionKind::Pull,
                    target_key: "acme/app#42".into(),
                    url: "https://github.com/acme/app/pull/42".into(),
                },
                DetectedLink {
                    kind: LinkSuggestionKind::Issue,
                    target_key: "g/s/r#7".into(),
                    url: "https://gitlab.com/g/s/r/-/issues/7".into(),
                },
            ]
        );
    }
}
