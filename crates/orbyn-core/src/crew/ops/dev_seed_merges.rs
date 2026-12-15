//! The debug-only dev seed behind `POST /api/crew/dev/seed-merges` (M31): a web real-service spec can fill the after-merge
//! Review queue without a passed crew task. A merge row normally comes from a passed task whose worker ran, and workers
//! are refused off macOS, so a Linux box has no route that makes one.
//!
//! The module, its method and the route exist only in a debug build. The route is registered only when
//! `ORBYN_DEV_SEED_MERGES` is `1` or `true` at service start. The seed writes the rows the queue reads through the same
//! store writers a real merge uses (`create_crew_task`, `add_crew_run`, `add_crew_merge`, `set_merge_reverted_because`):
//! a briefed task and its run under a lead thread the caller names, one merge row, and a reverted state when the caller
//! gives the revert commit. It invents no commit: every sha must already be in the project's checkout (`git cat-file -e`),
//! so a typo fails loudly and a later Revert acts on real git. Every use leaves one audit row with counts only. Crew
//! Preview applies as it does to every Crew method.

use std::path::Path;

use serde::Deserialize;
use serde_json::json;

use crate::app::Core;
use crate::crew::Stamper;
use crate::error::{CoreError, Result};
use crate::store::{AuditRecord, MergeRecord};

/// How many merges one call may seed.
const MERGES_MAX: usize = 6;

/// One merge to seed. The shas name commits already in the project's checkout.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevSeedMerge {
    /// The branch the merge reached; a revert moves this branch.
    pub branch: String,
    pub before_commit: String,
    pub merge_commit: String,
    /// The merged candidate; the merge commit itself when absent.
    #[serde(default)]
    pub candidate: Option<String>,
    /// `low`, `medium` or `high`; `medium` when absent.
    #[serde(default)]
    pub risk: Option<String>,
    /// The reasons the card lists; one generic line when absent.
    #[serde(default)]
    pub reasons: Option<Vec<String>>,
    #[serde(default)]
    pub files: Option<u32>,
    #[serde(default)]
    pub lines: Option<u32>,
    /// A model of the lead's engine the task's brief pins (`assigned_by` the lead), so a later fix task of the row can be
    /// routed to an engine whose models are known (the fake engine lists `default`). The brief pins none when absent.
    #[serde(default)]
    pub pin_model: Option<String>,
    /// A real commit that reverted the merge: the row is stored as already reverted.
    #[serde(default)]
    pub reverted_commit: Option<String>,
    #[serde(default)]
    pub reverted_reason: Option<String>,
    /// Why the merge waits for the person: the row then reads as a `merge_waiting` item of the needs-you field (and so of
    /// the device notification claim). Absent, the merge only waits in the Review queue and raises nothing.
    #[serde(default)]
    pub needs_person: Option<String>,
}

/// What one seed wrote: the task id of each merge, in the order given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevSeedMerges {
    pub tasks: Vec<String>,
}

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::Invalid(message.into())
}

fn is_sha(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Fails unless `sha` is a commit of the checkout at `folder`.
async fn require_commit(folder: &Path, field: &str, sha: &str) -> Result<()> {
    if !is_sha(sha) {
        return Err(invalid(format!("{field} must be 40 lowercase hex digits")));
    }
    let mut command = tokio::process::Command::new("git");
    command
        .arg("-C")
        .arg(folder)
        .args(["cat-file", "-e", &format!("{sha}^{{commit}}")])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // Routed like every other Git Orbyn starts: the checkout is the person's own, and the service's account material must not
    // reach the Git that runs in it (docs/account-threat-model.md, control 2).
    crate::host::child_env::for_tool(command.as_std_mut());
    let found = command
        .status()
        .await
        .map_err(|error| CoreError::Git(format!("git did not run: {error}")))?;
    if found.success() {
        Ok(())
    } else {
        Err(invalid(format!(
            "{field} {sha} is not a commit in the project's checkout"
        )))
    }
}

#[cfg(debug_assertions)]
impl Core {
    /// The debug-only test seam: stores `merges` as Review queue rows of `repo`, led by thread `lead`, oldest first (so a
    /// later entry is a later merge of its branch). Everything is checked before anything is written.
    pub async fn dev_seed_merges(
        &self,
        repo: &str,
        lead: &str,
        merges: &[DevSeedMerge],
    ) -> Result<DevSeedMerges> {
        self.crew_preview_only()?;
        if !(1..=MERGES_MAX).contains(&merges.len()) {
            return Err(invalid(format!("merges must be 1 to {MERGES_MAX}")));
        }
        let project = self.store.project(repo)?;
        let thread = self.store.thread(lead)?;
        if thread.project_id != project.id {
            return Err(invalid("lead is a thread of another project"));
        }
        let folder = Path::new(&project.path);
        let existing = self.store.crew_all_merges()?;
        for (n, merge) in merges.iter().enumerate() {
            if merge.branch.trim().is_empty() {
                return Err(invalid(format!("merges[{n}].branch is empty")));
            }
            if let Some(risk) = merge.risk.as_deref()
                && !matches!(risk, "low" | "medium" | "high")
            {
                return Err(invalid(format!("merges[{n}].risk is low, medium or high")));
            }
            if merge.reverted_commit.is_none() && merge.reverted_reason.is_some() {
                return Err(invalid(format!(
                    "merges[{n}].reverted_reason needs reverted_commit"
                )));
            }
            let named = [
                ("before_commit", Some(&merge.before_commit)),
                ("merge_commit", Some(&merge.merge_commit)),
                ("candidate", merge.candidate.as_ref()),
                ("reverted_commit", merge.reverted_commit.as_ref()),
            ];
            for (field, sha) in named {
                if let Some(sha) = sha {
                    require_commit(folder, &format!("merges[{n}].{field}"), sha).await?;
                }
            }
            let twice = existing
                .iter()
                .any(|row| row.repo == project.path && row.merge_commit == merge.merge_commit)
                || merges[..n]
                    .iter()
                    .any(|earlier| earlier.merge_commit == merge.merge_commit);
            if twice {
                return Err(invalid(format!(
                    "merges[{n}].merge_commit is already a Review queue row"
                )));
            }
        }
        let stamp = crate::crew::tool::stamp_now().map_err(|error| invalid(error.message))?;
        let stamper = Stamper {
            crew_id: orbyn_contracts::CrewId::new(thread.id.clone())
                .map_err(|why| invalid(why.to_string()))?,
            engine: orbyn_contracts::CrewToken::new(thread.engine.clone())
                .map_err(|why| invalid(why.to_string()))?,
            member: orbyn_contracts::CrewMember::new("lead-01")
                .map_err(|why| invalid(why.to_string()))?,
            now: stamp,
        };
        let audit = AuditRecord {
            actor: "dev".to_owned(),
            action: "crew.dev.seed_merges".to_owned(),
            target: repo.to_owned(),
            decision: None,
            source: "dev".to_owned(),
            thread_id: None,
            run_id: None,
            detail: json!({
                "merges": merges.len(),
                "reverted": merges.iter().filter(|m| m.reverted_commit.is_some()).count(),
            }),
        };
        self.store.append_audit(&audit)?;
        let now = crate::util::unix_now();
        let count = i64::try_from(merges.len()).unwrap_or(0);
        let mut tasks = Vec::with_capacity(merges.len());
        for (n, merge) in merges.iter().enumerate() {
            let mut draft = json!({
                    "kind": "implement",
                    "outcome": format!("Dev seed merge {}.", merge.merge_commit),
                    "inputs": [],
                    "files": [{ "path": "src/**", "mode": "write" }],
                    "allowed_effects": ["read_repo", "write_leased", "run_checks"],
                    "stop_when": ["Done."],
                    "budget": { "turns": 20, "minutes": 30 }
            });
            if let Some(model) = merge.pin_model.as_deref() {
                draft["engine"] =
                    json!({ "id": thread.engine, "model": model, "assigned_by": "lead" });
            }
            let brief = stamper
                .brief(&draft)
                .map_err(|error| invalid(error.message))?;
            let key = stamper
                .answer_key(
                    &json!({
                        "checks": [{ "id": "chk-scope", "kind": "file_scope",
                            "params": { "only": ["src/**"] }, "proves": "Only leased paths changed." }],
                        "protected_paths": []
                    }),
                    &brief.id,
                )
                .map_err(|error| invalid(error.message))?;
            let task = self
                .store
                .create_crew_task(&brief, &key, &crate::util::new_id())?;
            self.store.add_crew_run(&task.id, &thread.id, "worker-01")?;
            let risk = merge.risk.clone().unwrap_or_else(|| "medium".to_owned());
            let merged_unix = now - (count - i64::try_from(n).unwrap_or(0)) * 60;
            let due_unix = match risk.as_str() {
                "high" => Some(merged_unix + 4 * 3600),
                "medium" => Some(merged_unix + 24 * 3600),
                _ => None,
            };
            let record = MergeRecord {
                id: 0,
                task_id: task.id.clone(),
                crew_id: thread.id.clone(),
                repo: project.path.clone(),
                branch: merge.branch.clone(),
                before_commit: merge.before_commit.clone(),
                merge_commit: merge.merge_commit.clone(),
                candidate: merge
                    .candidate
                    .clone()
                    .unwrap_or_else(|| merge.merge_commit.clone()),
                risk,
                reasons: json!(
                    merge
                        .reasons
                        .clone()
                        .unwrap_or_else(|| vec!["Seeded by the debug seam.".to_owned()])
                ),
                areas: vec!["src".to_owned()],
                engine: thread.engine.clone(),
                mode: "on".to_owned(),
                files: merge.files.unwrap_or(1),
                lines: merge.lines.unwrap_or(1),
                proof: json!({ "cost": null, "task_checks": [], "note": "Seeded by the debug seam." }),
                not_verified: json!(["Seeded by the debug seam, not merged by a crew task."]),
                merged_unix,
                due_unix,
                review_state: "waiting".to_owned(),
                comment: None,
                watch: "unknown".to_owned(),
                reverted_commit: None,
                reverted_reason: None,
                needs_person: merge
                    .needs_person
                    .as_deref()
                    .map(str::trim)
                    .filter(|why| !why.is_empty())
                    .map(str::to_owned),
            };
            self.store.add_crew_merge(&record)?;
            if let Some(commit) = merge.reverted_commit.as_deref() {
                self.store.set_merge_reverted_because(
                    &task.id,
                    commit,
                    merge.reverted_reason.as_deref(),
                )?;
            }
            tasks.push(task.id);
        }
        Ok(DevSeedMerges { tasks })
    }
}
