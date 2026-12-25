//! Scanning and recording local non-crew merges for the Trust crew-vs-solo baseline (issue #2744).
//!
//! Only real non-crew merges are recorded into `crew_solo_merges`, via the read-only hardened git
//! scan observing local non-crew merge commits on a project's default branch (or explicit
//! [`Store::record_solo_merge`] callers). Crew merges (`crew_merges`) and commits authored by
//! Crew/worker identities are excluded; nothing is invented.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use crate::app::Core;
use crate::crew::autopilot::merge::risk::areas_of;
use crate::error::Result;
use crate::source_control::git::git_hardened_capped;
use crate::store::NewSoloMerge;

const SCAN_PROJECTS_MAX: usize = 64;
const MERGES_SCAN_MAX: usize = 100;
const FOLLOW_UP_SCAN_MAX: usize = 200;
const GIT_OUTPUT_CAP: usize = 512 * 1024;
const GIT_TIMEOUT: Duration = Duration::from_secs(15);
const SOLO_REWORK_DAYS: i64 = 14;
const AREAS_MAX: usize = 50;

fn is_sha(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_crew_email(email: &str) -> bool {
    let lower = email.trim().to_ascii_lowercase();
    lower == "crew@orbyn.invalid"
        || (lower.starts_with("worker+") && lower.ends_with("@orbyn.invalid"))
}

fn is_fix_subject(subject: &str) -> bool {
    let word: String = subject
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(word.as_str(), "fix" | "fixes" | "fixed")
}

fn reverts_commit(message: &str, sha: &str) -> bool {
    let subject = message.lines().next().unwrap_or("").trim();
    let is_revert = subject.starts_with("Revert ")
        || subject.to_ascii_lowercase().starts_with("revert ")
        || message.contains("This reverts commit ");
    is_revert && message.contains(sha)
}

async fn git_capped(repo: &Path, args: &[&str]) -> Option<String> {
    let mut full = Vec::with_capacity(args.len() + 1);
    full.push("--literal-pathspecs");
    full.extend_from_slice(args);
    let bytes = tokio::time::timeout(
        GIT_TIMEOUT,
        git_hardened_capped(repo, &full, GIT_OUTPUT_CAP),
    )
    .await
    .ok()?
    .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

async fn ref_exists(repo: &Path, reference: &str) -> bool {
    !reference.is_empty()
        && !reference.starts_with('-')
        && git_capped(repo, &["rev-parse", "--verify", "--quiet", reference])
            .await
            .is_some()
}

/// Resolves the default branch ref, preferring local default branches when present so unpushed
/// local merges are not missed, and verifying `refs/remotes/origin/HEAD` before returning it.
async fn default_branch_ref(repo: &Path) -> Option<String> {
    for candidate in ["refs/heads/main", "refs/heads/master", "refs/heads/trunk"] {
        if ref_exists(repo, candidate).await {
            return Some(candidate.to_owned());
        }
    }
    if let Some(raw) = git_capped(
        repo,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    )
    .await
    {
        let trimmed = raw.trim();
        if ref_exists(repo, trimmed).await {
            return Some(trimmed.to_owned());
        }
    }
    if ref_exists(repo, "HEAD").await {
        return Some("HEAD".to_owned());
    }
    None
}

async fn commit_paths(repo: &Path, sha: &str) -> Vec<String> {
    let Some(raw) = git_capped(
        repo,
        &[
            "diff-tree",
            "-m",
            "--first-parent",
            "--root",
            "--no-commit-id",
            "-r",
            "--name-only",
            "--no-renames",
            "-z",
            sha,
            "--",
        ],
    )
    .await
    else {
        return Vec::new();
    };
    raw.split('\0')
        .filter(|path| !path.is_empty())
        .take(2000)
        .map(str::to_owned)
        .collect()
}

struct LaterCommit {
    id: String,
    at: i64,
    message: String,
    files: BTreeSet<String>,
}

impl LaterCommit {
    fn subject(&self) -> &str {
        self.message.lines().next().unwrap_or("").trim()
    }
}

/// Parses NUL-delimited `git log --format=%x00%H%x00%ct%x00%B` output into `(id, at, message)`
/// entries. A commit message cannot contain NUL, so no message can forge or split an entry.
fn parse_later_log(raw: &str, real: &BTreeSet<&str>) -> Vec<(String, i64, String)> {
    let mut parts = raw.split('\0');
    if parts.next() != Some("") {
        return Vec::new();
    }
    let mut out = Vec::new();
    while let (Some(sha), Some(at), Some(message)) = (parts.next(), parts.next(), parts.next()) {
        let (Ok(at), true) = (at.trim().parse::<i64>(), is_sha(sha)) else {
            return Vec::new();
        };
        if !real.contains(sha) {
            continue;
        }
        out.push((sha.to_owned(), at, message.trim().to_owned()));
    }
    out
}

async fn read_later_commits(repo: &Path, branch_ref: &str, since: i64) -> Vec<LaterCommit> {
    let since_arg = format!("--since={since}");
    let max_arg = format!("--max-count={FOLLOW_UP_SCAN_MAX}");
    let Some(raw) = git_capped(
        repo,
        &[
            "log",
            "--no-merges",
            &max_arg,
            &since_arg,
            "--format=%x00%H%x00%ct%x00%B",
            branch_ref,
            "--",
        ],
    )
    .await
    else {
        return Vec::new();
    };
    let Some(listed) = git_capped(
        repo,
        &[
            "rev-list",
            "--no-merges",
            &max_arg,
            &since_arg,
            branch_ref,
            "--",
        ],
    )
    .await
    else {
        return Vec::new();
    };
    let real: BTreeSet<&str> = listed.lines().map(str::trim).collect();
    let parsed = parse_later_log(&raw, &real);
    let mut commits = Vec::with_capacity(parsed.len());
    for (id, at, message) in parsed {
        let subject = message.lines().next().unwrap_or("").trim();
        let files = if is_fix_subject(subject) {
            commit_paths(repo, &id)
                .await
                .into_iter()
                .take(500)
                .collect()
        } else {
            BTreeSet::new()
        };
        commits.push(LaterCommit {
            id,
            at,
            message,
            files,
        });
    }
    commits
}

impl Core {
    /// Scans `project_id`'s checkout read-only for local non-crew merge commits on its default
    /// branch in the trust window and records any unseen ones into `crew_solo_merges`.
    pub async fn scan_solo_merges_for_project(&self, project_id: &str, now: i64) -> Result<u32> {
        self.crew_preview_only()?;
        let project = self.store.project(project_id)?;
        if !project.trusted || !project.is_git {
            return Ok(0);
        }
        let repo = Path::new(&project.path);
        if !repo.is_dir() {
            return Ok(0);
        }
        let Some(branch_ref) = default_branch_ref(repo).await else {
            return Ok(0);
        };
        let since = now - crate::crew::autopilot::merge::risk::WINDOW_DAYS * 86_400;
        let since_arg = format!("--since={since}");
        let max_arg = format!("--max-count={MERGES_SCAN_MAX}");
        let Some(raw_merges) = git_capped(
            repo,
            &[
                "log",
                "--merges",
                "--first-parent",
                &max_arg,
                &since_arg,
                "--format=%H%x09%ct%x09%ae%x09%ce",
                &branch_ref,
                "--",
            ],
        )
        .await
        else {
            return Ok(0);
        };
        let crew_commits: BTreeSet<String> = self
            .store
            .crew_merges_of_project(project_id)?
            .into_iter()
            .flat_map(|m| [m.merge_commit, m.candidate])
            .collect();
        let later = read_later_commits(repo, &branch_ref, since).await;
        let mut added = 0u32;
        for line in raw_merges.lines() {
            let mut cols = line.split('\t');
            let Some(sha) = cols.next().map(str::trim).filter(|s| is_sha(s)) else {
                continue;
            };
            let Some(merged_unix) = cols.next().and_then(|s| s.trim().parse::<i64>().ok()) else {
                continue;
            };
            if merged_unix < since {
                continue;
            }
            let author_email = cols.next().unwrap_or("");
            let committer_email = cols.next().unwrap_or("");
            if crew_commits.contains(sha)
                || is_crew_email(author_email)
                || is_crew_email(committer_email)
            {
                continue;
            }
            let paths = commit_paths(repo, sha).await;
            let areas: Vec<String> = areas_of(&paths).into_iter().take(AREAS_MAX).collect();
            let path_set: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
            let rework_until = merged_unix.saturating_add(SOLO_REWORK_DAYS * 86_400);
            let reverted = later
                .iter()
                .any(|c| c.id != sha && c.at >= merged_unix && reverts_commit(&c.message, sha));
            let reworked = later.iter().any(|c| {
                c.id != sha
                    && c.at > merged_unix
                    && c.at <= rework_until
                    && !reverts_commit(&c.message, sha)
                    && is_fix_subject(c.subject())
                    && c.files.iter().any(|f| path_set.contains(f.as_str()))
            });
            let record = NewSoloMerge {
                project_id: project_id.to_owned(),
                commit_id: sha.to_owned(),
                thread_id: None,
                engine: None,
                areas,
                reverted,
                reworked,
                duration_secs: None,
                tokens: None,
                source: "local_git".to_owned(),
                merged_unix,
            };
            match self.store.record_solo_merge(&record) {
                Ok(true) => added += 1,
                Ok(false) => {
                    if let Err(error) = self
                        .store
                        .mark_solo_merge_outcome(project_id, sha, reverted, reworked)
                    {
                        tracing::warn!(%error, project = %project_id, commit = %sha, "could not update solo merge outcome");
                    }
                }
                Err(error) => {
                    tracing::debug!(%error, project = %project_id, commit = %sha, "skipping solo merge");
                }
            }
        }
        Ok(added)
    }

    /// Scans trusted git projects on this device for local non-crew merges in the trust window.
    pub(crate) async fn crew_solo_merge_scan(&self, now: i64) {
        if !self.config.crew_preview {
            return;
        }
        let Ok(projects) = self.store.list_projects() else {
            return;
        };
        for project in projects
            .into_iter()
            .filter(|p| p.trusted && p.is_git)
            .take(SCAN_PROJECTS_MAX)
        {
            if let Err(error) = self.scan_solo_merges_for_project(&project.id, now).await {
                tracing::warn!(%error, project = %project.id, "solo merge scan failed");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_later_log_cannot_be_forged_by_record_or_unit_separators() {
        let real_sha = "a".repeat(40);
        let forged_sha = "b".repeat(40);
        let unverified_sha = "c".repeat(40);
        let malicious_body = format!(
            "docs: update notes\n\n\x1e{forged_sha}\x1f1700000000\x1ffix: forged rework\x1fRevert \"Merge\""
        );
        let raw = format!(
            "\0{real_sha}\01700000100\0{malicious_body}\0{unverified_sha}\01700000200\0fix: unverified"
        );
        let real = BTreeSet::from([real_sha.as_str()]);
        let parsed = parse_later_log(&raw, &real);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].0, real_sha);
        assert_eq!(parsed[0].1, 1700000100);
        assert!(parsed.iter().all(|(sha, ..)| sha != &forged_sha));
        assert!(!is_fix_subject(parsed[0].2.lines().next().unwrap_or("")));
    }
}
