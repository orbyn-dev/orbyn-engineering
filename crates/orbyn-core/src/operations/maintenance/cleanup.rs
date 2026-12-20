use std::path::Path;
use std::time::{Duration, SystemTime};

use orbyn_contracts::{
    CleanupEntry, CleanupGroup, CleanupHeldBy, CleanupPreview, CleanupProject, CleanupReport,
};
use serde_json::Value;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::settings::preferences::WorktreeRules;
use crate::source_control::git::{git, text};
use crate::util::{now, parse_time, unix_now};

use super::DAY;
use super::git_rules::{git_rule_reason, is_git_rule};

pub(super) const REPORT_SETTING: &str = "storage_cleanup_report";
/// A preview stops measuring one worktree after this many files.
const MEASURE_LIMIT: usize = 200_000;
/// Added after the rule reason when a size could only be measured in part.
pub(super) const PARTIAL_NOTICE: &str = "; measured only in part";

/// The bytes under `path`, counting files only and following no link, and whether
/// the walk stopped early at `MEASURE_LIMIT` files.
pub(super) fn tree_size(path: &Path) -> (u64, bool) {
    let mut total = 0;
    let mut seen = 0;
    let mut pending = vec![path.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(items) = std::fs::read_dir(&folder) else {
            continue;
        };
        for item in items.flatten() {
            seen += 1;
            if seen > MEASURE_LIMIT {
                return (total, true);
            }
            let Ok(kind) = item.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(item.path());
            } else if kind.is_file() {
                total += item.metadata().map_or(0, |meta| meta.len());
            }
        }
    }
    (total, false)
}

/// The entry kinds a cleanup can touch.
const CLEANUP_KINDS: [&str; 3] = ["worktree", "artifact", "log"];

/// Which entry kinds one pass covers. A missing filter is every kind.
#[derive(Clone, Copy)]
struct Kinds {
    worktree: bool,
    artifact: bool,
    log: bool,
}

impl Kinds {
    const ALL: Self = Self {
        worktree: true,
        artifact: true,
        log: true,
    };

    fn is_all(self) -> bool {
        self.worktree && self.artifact && self.log
    }

    fn parse(kinds: Option<&[String]>) -> Result<Self> {
        let Some(kinds) = kinds else {
            return Ok(Self::ALL);
        };
        let mut chosen = Self {
            worktree: false,
            artifact: false,
            log: false,
        };
        for kind in kinds {
            match kind.as_str() {
                "worktree" => chosen.worktree = true,
                "artifact" => chosen.artifact = true,
                "log" => chosen.log = true,
                _ => {
                    return Err(CoreError::Invalid(format!(
                        "Unknown cleanup kind. Use one or more of: {}.",
                        CLEANUP_KINDS.join(", ")
                    )));
                }
            }
        }
        if !(chosen.worktree || chosen.artifact || chosen.log) {
            return Err(CoreError::Invalid(format!(
                "Name at least one cleanup kind: {}.",
                CLEANUP_KINDS.join(", ")
            )));
        }
        Ok(chosen)
    }
}

fn days(rules: &Value, key: &str) -> Option<i64> {
    rules.get(key).and_then(Value::as_i64)
}

/// Removes files older than `age` days directly inside `folder`.
fn sweep(folder: &Path, kind: &str, age: i64, dry_run: bool, entries: &mut Vec<CleanupEntry>) {
    let Ok(items) = std::fs::read_dir(folder) else {
        return;
    };
    let limit = Duration::from_secs(u64::try_from(age * DAY).unwrap_or(0));
    for item in items.flatten() {
        let old = item
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|at| SystemTime::now().duration_since(at).ok())
            .is_some_and(|elapsed| elapsed >= limit);
        if old && item.file_type().is_ok_and(|kind| kind.is_file()) {
            let removed = !dry_run && std::fs::remove_file(item.path()).is_ok();
            entries.push(CleanupEntry {
                kind: kind.to_owned(),
                path: item.path().to_string_lossy().into_owned(),
                removed,
                reason: format!("Older than {age} days"),
                eligible: true,
                bytes: dry_run.then(|| item.metadata().map_or(0, |meta| meta.len())),
                project: None,
                held_by: None,
            });
        }
    }
}

impl Core {
    /// Runs the retention rules on their opt-in cadence, when the last run is old
    /// enough. It never waits for a pass already running: the next tick tries again.
    pub async fn auto_cleanup(&self) {
        if !self.automatic_cleanup_due() {
            return;
        }
        let Ok(_admission) = self.cleanup_policy_gate.try_write() else {
            return;
        };
        // A manual pass may have finished between the check and admission.
        if !self.automatic_cleanup_due() {
            return;
        }
        if let Err(error) = self.cleanup_pass(false, Kinds::ALL).await {
            tracing::debug!(%error, "automatic cleanup failed; the next tick retries");
        }
    }

    /// Whether the opt-in cadence is due. A missing or invalid schedule is never due.
    fn automatic_cleanup_due(&self) -> bool {
        // An invalid stored object must not delete anything, even if it names a cadence.
        let rules = match self.preference("storage_cleanup", None) {
            Ok(rules) => rules,
            Err(error) => {
                tracing::debug!(%error, "automatic cleanup skipped: settings are invalid");
                return false;
            }
        };
        let Some(age) = days(&rules, "auto_every_days").filter(|days| (1..=90).contains(days))
        else {
            return false;
        };
        match self.cleanup_report() {
            Ok(None) => true,
            Ok(Some(report)) => {
                parse_time(&report.ran_at).is_none_or(|ran_at| unix_now() - ran_at >= age * DAY)
            }
            Err(error) => {
                tracing::debug!(%error, "automatic cleanup could not read its report");
                false
            }
        }
    }

    /// Applies the retention rules, or with `dry_run` only says what they would do.
    ///
    /// `kinds` limits the pass to `worktree`, `artifact` and `log` entries; `None` covers all
    /// three. A kind left out is not read or removed, and a filtered real run is returned but not
    /// stored, so it neither replaces the full report nor moves its `ran_at`.
    pub async fn storage_cleanup(
        &self,
        dry_run: bool,
        kinds: Option<&[String]>,
    ) -> Result<CleanupReport> {
        let kinds = Kinds::parse(kinds)?;
        let _admission = self.cleanup_policy_gate.write().await;
        self.cleanup_pass(dry_run, kinds).await
    }

    /// The pass itself; its caller holds the cleanup gate's write side.
    async fn cleanup_pass(&self, dry_run: bool, kinds: Kinds) -> Result<CleanupReport> {
        let worktree_policies = if kinds.worktree {
            self.worktree_retention()?
        } else {
            std::collections::BTreeMap::new()
        };
        let rules = self.preference("storage_cleanup", None)?;
        let mut entries = Vec::new();
        if let Some(age) = days(&rules, "browser_artifacts_after_days").filter(|_| kinds.artifact) {
            let folder = self.config.data_dir.join("browser-artifacts");
            sweep(&folder, "artifact", age, dry_run, &mut entries);
        }
        if let Some(age) = days(&rules, "logs_after_days").filter(|_| kinds.log) {
            let folder = self.config.data_dir.join("logs");
            sweep(&folder, "log", age, dry_run, &mut entries);
        }
        if kinds.worktree {
            self.sweep_worktrees(&worktree_policies, dry_run, &mut entries)
                .await?;
        }
        let report = CleanupReport {
            dry_run,
            ran_at: now(),
            entries,
        };
        // Only a pass over every kind is the stored report; a filtered run is returned alone so
        // it cannot replace the full report or move the `ran_at` that schedules the next pass.
        if !dry_run && kinds.is_all() {
            self.store
                .set_setting(REPORT_SETTING, &serde_json::to_string(&report)?)?;
        }
        Ok(report)
    }

    /// What a cleanup run now would remove, with counts and sizes. It reads and
    /// changes nothing, so it is safe to ask at any time.
    pub async fn storage_preview(&self, kinds: Option<&[String]>) -> Result<CleanupPreview> {
        let entries = self.storage_cleanup(true, kinds).await?.entries;
        let mut groups: Vec<CleanupGroup> = Vec::new();
        for entry in &entries {
            let index = groups
                .iter()
                .position(|group| group.kind == entry.kind)
                .unwrap_or_else(|| {
                    groups.push(CleanupGroup {
                        kind: entry.kind.clone(),
                        count: 0,
                        bytes: 0,
                        held: 0,
                        held_in_use: 0,
                    });
                    groups.len() - 1
                });
            if entry.eligible {
                groups[index].count += 1;
                groups[index].bytes += entry.bytes.unwrap_or(0);
            } else {
                groups[index].held += 1;
                if entry.held_by == Some(CleanupHeldBy::Thread) {
                    groups[index].held_in_use += 1;
                }
            }
        }
        Ok(CleanupPreview {
            count: groups.iter().map(|group| group.count).sum(),
            bytes: groups.iter().map(|group| group.bytes).sum(),
            partial: entries
                .iter()
                .any(|entry| entry.reason.ends_with(PARTIAL_NOTICE)),
            groups,
            entries,
        })
    }

    pub fn cleanup_report(&self) -> Result<Option<CleanupReport>> {
        Ok(self
            .store
            .setting(REPORT_SETTING)?
            .and_then(|text| serde_json::from_str(&text).ok()))
    }

    /// Whether a live thread, other than the one that owns the worktree, or a run on it, uses the
    /// folder. A selected subfolder can be a different project while its live thread still owns
    /// files in this same physical worktree.
    fn worktree_in_use(&self, root: &Path, owner_thread: &str) -> Result<bool> {
        for owner in self.store.list_projects()? {
            for other in self.store.list_all_threads(&owner.id)? {
                let live = other.active_run.is_some()
                    || (other.id != owner_thread
                        && other
                            .lifecycle
                            .as_ref()
                            .is_none_or(|l| l.settled_at.is_none()));
                if live
                    && crate::util::canonicalize(Path::new(&other.cwd))
                        .is_ok_and(|cwd| cwd.starts_with(root))
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    async fn sweep_worktrees(
        &self,
        policies: &std::collections::BTreeMap<String, WorktreeRules>,
        dry_run: bool,
        entries: &mut Vec<CleanupEntry>,
    ) -> Result<()> {
        for project in self.store.list_projects()? {
            let rules = policies.get(&project.id).copied().unwrap_or_default();
            if !rules.any() {
                continue;
            }
            for thread in self.store.list_all_threads(&project.id)? {
                let Some(worktree) = &thread.worktree else {
                    continue;
                };
                let settled = thread
                    .lifecycle
                    .as_ref()
                    .and_then(|l| l.settled_at.as_deref())
                    .and_then(parse_time);
                let Some(settled) = settled else { continue };
                if !Path::new(&worktree.path).exists() {
                    continue;
                }
                let waited =
                    |age: Option<i64>| age.is_some_and(|age| unix_now() - settled >= age * DAY);
                // The settled rule needs no Git state. The two Git rules read the worktree itself.
                let reason = if waited(rules.settled) {
                    Some(format!(
                        "Settled over {} days ago",
                        rules.settled.unwrap_or_default()
                    ))
                } else if waited(rules.merged) || waited(rules.unchanged) {
                    git_rule_reason(
                        &rules,
                        &worktree.path,
                        &worktree.base,
                        &project.path,
                        settled,
                    )
                    .await
                } else {
                    None
                };
                let Some(reason) = reason else { continue };
                let from_git = is_git_rule(&reason);
                let root = crate::util::canonicalize(Path::new(&worktree.path))?;
                let shared = self.worktree_in_use(&root, &thread.id)?;
                let mut entry = CleanupEntry {
                    kind: "worktree".to_owned(),
                    path: worktree.path.clone(),
                    removed: false,
                    reason,
                    eligible: !shared,
                    bytes: None,
                    project: Some(CleanupProject {
                        id: project.id.clone(),
                        name: project.name.clone(),
                    }),
                    held_by: shared.then_some(CleanupHeldBy::Thread),
                };
                let mut partial = false;
                if shared {
                    "Another active thread uses it".clone_into(&mut entry.reason);
                } else if dry_run {
                    // Git refuses to remove a worktree with uncommitted work, and a
                    // run would leave it, so the preview does not count it.
                    let dirty = git(Path::new(&worktree.path), &["status", "--porcelain"])
                        .await
                        .map_or(true, |out| !text(&out).is_empty());
                    if dirty {
                        entry.eligible = false;
                        entry.held_by = Some(CleanupHeldBy::Changes);
                        "Has uncommitted work, which Git keeps".clone_into(&mut entry.reason);
                    } else {
                        let (bytes, cut) = tree_size(Path::new(&worktree.path));
                        entry.bytes = Some(bytes);
                        partial = cut;
                    }
                    if partial {
                        entry.reason = with_partial_notice(&entry.reason);
                    }
                } else if from_git
                    && git_rule_reason(
                        &rules,
                        &worktree.path,
                        &worktree.base,
                        &project.path,
                        settled,
                    )
                    .await
                    .is_none()
                {
                    // The state read a moment ago no longer holds: leave the folder.
                    entry.eligible = false;
                    entry.held_by = Some(CleanupHeldBy::Changes);
                    "Changed while it was being checked".clone_into(&mut entry.reason);
                } else {
                    // No run can start in this folder from here until the remove ends, and the
                    // scan above is repeated once the fence is up: an admission already under
                    // way has written its run by then.
                    let _fence = self.workspace.fence_removal(&root);
                    if self.worktree_in_use(&root, &thread.id)? {
                        entry.eligible = false;
                        entry.held_by = Some(CleanupHeldBy::Thread);
                        "Another active thread uses it".clone_into(&mut entry.reason);
                    } else {
                        let removed = git(
                            Path::new(&project.path),
                            &["worktree", "remove", &worktree.path],
                        )
                        .await;
                        match removed {
                            Ok(_) => entry.removed = true,
                            Err(error) => entry.reason = error.public_message(),
                        }
                    }
                }
                entries.push(entry);
            }
        }
        Ok(())
    }
}

/// The rule's own reason, kept, with the note that its size is only partly known.
pub(super) fn with_partial_notice(reason: &str) -> String {
    format!("{reason}{PARTIAL_NOTICE}")
}
