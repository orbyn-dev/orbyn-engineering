//! Markdown review-record renderer for `orbyn-harness` upstream monitoring.

use std::fmt::Write as _;

use super::{FetchFailure, MonitorReport, UpstreamCheckStatus};

const MAX_RENDERED_PATHS: usize = 25;

/// Renders one actionable Markdown review record for human reviewers.
///
/// Never advances pins automatically; documents pinned vs observed SHAs, compare links,
/// affected paths, license drift alerts, failures, and a reviewer checklist.
pub fn render_review_record(report: &MonitorReport) -> String {
    let mut out = String::new();
    let changed_count = report
        .results
        .iter()
        .filter(|r| matches!(r.status, UpstreamCheckStatus::Changed { .. }))
        .count();
    let unchanged_count = report
        .results
        .iter()
        .filter(|r| matches!(r.status, UpstreamCheckStatus::Unchanged))
        .count();
    let failed_count = report
        .results
        .iter()
        .filter(|r| matches!(r.status, UpstreamCheckStatus::Failed(_)))
        .count();

    let _ = writeln!(out, "# Harness Upstream Review Record\n");
    let _ = writeln!(
        out,
        "- **Summary:** {changed_count} changed, {unchanged_count} unchanged, {failed_count} failed"
    );
    let _ = writeln!(
        out,
        "- **New alert required:** {}",
        if report.alert_required {
            "yes"
        } else {
            "no (deduplicated or unchanged)"
        }
    );
    if report.license_drift_detected {
        let _ = writeln!(
            out,
            "- **WARNING — LICENSE DRIFT DETECTED:** One or more upstreams changed license. Review licensing compatibility before adapting any concepts."
        );
    }
    if report.has_failures {
        let _ = writeln!(
            out,
            "- **Partial failures:** One or more upstream checks failed; other upstreams were still evaluated."
        );
    }

    let _ = writeln!(
        out,
        "\n| Upstream | Repository | Pinned | Observed | License | Status |\n| --- | --- | --- | --- | --- | --- |"
    );

    for item in &report.results {
        let pinned_short = short_sha(&item.entry.reviewed_commit);
        let observed_short = item
            .observed
            .as_ref()
            .map(|o| sanitize_inline(short_sha(&o.observed_commit)))
            .unwrap_or_else(|| "n/a".to_owned());
        let license_cell = match item
            .observed
            .as_ref()
            .and_then(|o| o.observed_license.as_deref())
        {
            Some(obs) if !obs.eq_ignore_ascii_case(&item.entry.pinned_license) => {
                let safe_obs = sanitize_inline(obs);
                format!("**DRIFT: `{}` -> `{safe_obs}`**", item.entry.pinned_license)
            }
            Some(obs) => format!("`{}`", sanitize_inline(obs)),
            None => format!("`{}` (observed unknown)", item.entry.pinned_license),
        };
        let status_cell = match &item.status {
            UpstreamCheckStatus::Unchanged => "Unchanged".to_owned(),
            UpstreamCheckStatus::Changed {
                commits_ahead,
                license_changed,
                release_changed,
                ..
            } => {
                let mut tags = vec![format!("+{commits_ahead} commits")];
                if *release_changed {
                    tags.push("release changed".to_owned());
                }
                if *license_changed {
                    tags.push("LICENSE DRIFT".to_owned());
                }
                if item.already_alerted {
                    tags.push("deduplicated".to_owned());
                }
                format!("Changed ({})", tags.join(", "))
            }
            UpstreamCheckStatus::Failed(_) => "Failed".to_owned(),
        };

        let _ = writeln!(
            out,
            "| {} | `{}` | `{}` | `{}` | {} | {} |",
            item.entry.name,
            item.entry.repo_slug,
            pinned_short,
            observed_short,
            license_cell,
            status_cell
        );
    }

    for item in &report.results {
        match &item.status {
            UpstreamCheckStatus::Unchanged => {}
            UpstreamCheckStatus::Changed {
                commits_ahead,
                changed_paths,
                release_changed,
                license_changed,
            } => {
                let _ = writeln!(out, "\n## {} (`{}`)", item.entry.name, item.entry.repo_slug);
                if let Some(obs) = &item.observed {
                    let safe_commit = sanitize_inline(&obs.observed_commit);
                    let safe_branch = sanitize_inline(&obs.default_branch);
                    let compare_url = format!(
                        "https://github.com/{}/compare/{}...{}",
                        item.entry.repo_slug, item.entry.reviewed_commit, safe_commit
                    );
                    let _ = writeln!(out, "- **Pinned commit:** `{}`", item.entry.reviewed_commit);
                    let _ = writeln!(out, "- **Observed commit:** `{safe_commit}`");
                    let _ = writeln!(out, "- **Default branch:** `{safe_branch}`");
                    let _ = writeln!(out, "- **Commits ahead:** {commits_ahead}");
                    let _ = writeln!(out, "- **Compare:** {compare_url}");
                    if let Some(tag) = &obs.latest_release_tag {
                        let suffix = if *release_changed { " (changed)" } else { "" };
                        let _ = writeln!(
                            out,
                            "- **Latest release:** `{}`{suffix}",
                            sanitize_inline(tag)
                        );
                    }
                    if *license_changed {
                        let obs_lic = obs
                            .observed_license
                            .as_deref()
                            .map(sanitize_inline)
                            .unwrap_or_else(|| "unknown".to_owned());
                        let _ = writeln!(
                            out,
                            "- **LICENSE DRIFT ALERT:** pinned `{}` -> observed `{obs_lic}`",
                            item.entry.pinned_license
                        );
                    }
                    if obs.truncated_pagination {
                        let _ = writeln!(
                            out,
                            "- **Pagination warning:** GitHub compare response was truncated; inspect the full compare link above for remaining files."
                        );
                    }
                }
                let _ = writeln!(out, "- **Next comparison:** {}", item.entry.next_comparison);
                if !changed_paths.is_empty() {
                    let _ = writeln!(out, "- **Affected paths:**");
                    for path in changed_paths.iter().take(MAX_RENDERED_PATHS) {
                        let _ = writeln!(out, "  - `{}`", sanitize_inline(path));
                    }
                    if changed_paths.len() > MAX_RENDERED_PATHS {
                        let remaining = changed_paths.len() - MAX_RENDERED_PATHS;
                        let _ = writeln!(out, "  - _(+{remaining} more paths; see compare link)_");
                    }
                }
            }
            UpstreamCheckStatus::Failed(failure) => {
                let _ = writeln!(
                    out,
                    "\n## {} (`{}`) — Check Failed",
                    item.entry.name, item.entry.repo_slug
                );
                let _ = writeln!(out, "- **Diagnostic:** {}", format_failure(failure));
                let _ = writeln!(out, "- **Pinned commit:** `{}`", item.entry.reviewed_commit);
            }
        }
    }

    let _ = writeln!(out, "\n## Reviewer checklist");
    let _ = writeln!(
        out,
        "- [ ] Inspect upstream diffs via the compare links above (never execute upstream code or copy upstream source)."
    );
    let _ = writeln!(
        out,
        "- [ ] Verify license compatibility if any license drift was flagged."
    );
    let _ = writeln!(
        out,
        "- [ ] Selectively adapt any proven ideas behind Orbyn's own crate boundaries and governance rules."
    );
    let _ = writeln!(
        out,
        "- [ ] Run `cargo test -p orbyn-harness` and `cargo test -p orbyn-core harness` before advancing a reviewed commit pin in `crates/orbyn-harness/UPSTREAM.md`."
    );

    out
}

fn short_sha(sha: &str) -> &str {
    sha.get(..12).unwrap_or(sha)
}

fn sanitize_inline(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '\r' | '\n' => ' ',
            '`' => '\'',
            '|' => '/',
            other => other,
        })
        .collect()
}

fn format_failure(failure: &FetchFailure) -> String {
    match failure {
        FetchFailure::RateLimited {
            retry_after_secs: Some(secs),
        } => format!("GitHub API rate limited (retry after {secs}s)"),
        FetchFailure::RateLimited {
            retry_after_secs: None,
        } => "GitHub API rate limited".to_owned(),
        FetchFailure::MissingRef(detail) => {
            format!("missing ref or repository: {}", sanitize_inline(detail))
        }
        FetchFailure::ApiError { status, message } => {
            format!("GitHub API HTTP {status}: {}", sanitize_inline(message))
        }
        FetchFailure::NetworkError(detail) => format!("network error: {}", sanitize_inline(detail)),
    }
}
