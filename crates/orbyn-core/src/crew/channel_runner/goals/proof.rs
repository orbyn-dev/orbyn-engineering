//! Record driver outcomes rather than trusting a claim in an assistant response.
//! A failed or missing result cannot become a pass merely because the turn completed.

use std::collections::HashMap;
use std::path::Path;

use orbyn_contracts::{AgUiEvent, CrewGoal, ProjectCrewProfile, Thread};
use serde_json::Value;

use crate::app::Core;
use crate::crew::{channel_runner::ActiveChannelBotRun, goal::CrewGoalStore, tool::invalid};
use crate::error::{CoreError, Result};
use crate::source_control::git::{git_hardened, git_hardened_capped, text};

mod handoff;
#[cfg(test)]
mod tests;

const MAX_CALLS: usize = 512;
const MAX_ARGS: usize = 8192;

#[derive(Default)]
struct ObservedCall {
    args: String,
    succeeded: bool,
    shell: bool,
}

pub(in crate::crew::channel_runner) struct GoalProof {
    kind: String,
    head: Option<String>,
    writer_base: Option<String>,
    checks: Vec<String>,
    cwd: String,
    baseline: String,
    failed: bool,
    calls: HashMap<String, ObservedCall>,
}

impl GoalProof {
    pub(in crate::crew::channel_runner) fn observe(&mut self, event: &AgUiEvent) {
        match event {
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } => {
                if self.calls.len() >= MAX_CALLS {
                    self.failed = true;
                    return;
                }
                let name = tool_call_name.to_ascii_lowercase();
                let call = self.calls.entry(tool_call_id.clone()).or_default();
                call.shell = matches!(
                    name.as_str(),
                    "bash" | "command" | "shell" | "exec_command" | "execute" | "terminal"
                );
            }
            AgUiEvent::ToolCallArgs {
                tool_call_id,
                delta,
            } => {
                if let Some(call) = self.calls.get_mut(tool_call_id)
                    && call.shell
                {
                    if call.args.len().saturating_add(delta.len()) > MAX_ARGS {
                        self.failed = true;
                        return;
                    }
                    call.args.push_str(delta);
                }
            }
            AgUiEvent::Custom { name, value }
                if matches!(name.as_str(), "tool.finished" | "tool.outcome") =>
            {
                let Some(id) = value["toolCallId"].as_str() else {
                    return;
                };
                let failed = value["outcome"] == "failure"
                    || value["exitCode"].as_i64().is_some_and(|code| code != 0);
                self.failed |= failed;
                if let Some(call) = self.calls.get_mut(id) {
                    call.succeeded |=
                        value["outcome"] == "success" || value["exitCode"].as_i64() == Some(0);
                }
            }
            _ => {}
        }
    }

    // Only credit exact, read-only Git commands issued from this worker's checkout.
    // Metadata, shell chains, alternate directories and unrelated files do not qualify.
    fn inspection(&self, args: &str) -> bool {
        let Ok(data) = serde_json::from_str::<Value>(args) else {
            return false;
        };
        let Some(head) = self.head.as_deref() else {
            return false;
        };
        if self.baseline.is_empty() || !in_checkout(&data, &self.cwd) {
            return false;
        }
        let Some(command) = data
            .get("command")
            .or_else(|| data.get("cmd"))
            .and_then(Value::as_str)
        else {
            return false;
        };
        let Some(command) = inspection_command(command.trim()) else {
            return false;
        };
        let Some(range) = command.strip_prefix("git diff ") else {
            return false;
        };
        let Some((base, tip)) = range.split_once("...").or_else(|| range.split_once(' ')) else {
            return false;
        };
        (tip == "HEAD" || tip == head) && base == self.baseline
    }

    fn verify(&self, summary: &str) -> std::result::Result<(), &'static str> {
        if summary.trim().is_empty() {
            return Err("The worker returned no result.");
        }
        if self.kind == "work" {
            return if summary
                .lines()
                .last()
                .is_some_and(|s| s.trim() == "RESULT: DONE")
            {
                Ok(())
            } else {
                Err("The worker did not confirm completion. Inspect its result before retrying.")
            };
        }
        if self.failed {
            return Err(
                "A tool failed during verification. Diagnose the failure and rerun the step.",
            );
        }
        let verdict = summary.lines().last().unwrap_or_default().trim();
        if summary
            .lines()
            .filter(|line| line.trim().starts_with("VERDICT:"))
            .count()
            != 1
        {
            return Err("Verification requires one unambiguous final verdict.");
        }
        if self.kind == "review" {
            if verdict != "VERDICT: APPROVE" || requests_changes(summary) {
                return Err("The reviewer did not approve this revision.");
            }
            if !self
                .calls
                .values()
                .any(|call| call.succeeded && call.shell && self.inspection(&call.args))
            {
                return Err("Review requires observed successful inspection of this revision.");
            }
        } else if self.kind == "check" {
            if verdict != "VERDICT: PASS" {
                return Err("The Tester did not report a passing result.");
            }
            if self.checks.is_empty()
                || !self.checks.iter().all(|check| {
                    self.calls.values().any(|call| {
                        call.succeeded && call.shell && matches_check(&call.args, check, &self.cwd)
                    })
                })
            {
                return Err(
                    "One or more project checks lack a successful command result on this run.",
                );
            }
        }
        Ok(())
    }
}

// Goal reviews require an explicit verdict and observed inspection. Also
// reject a contradictory request for changes elsewhere in the response.
fn requests_changes(summary: &str) -> bool {
    summary.lines().any(|line| {
        let upper = line.trim().to_ascii_uppercase();
        if upper.contains("NO CHANGES REQUESTED")
            || upper.contains("NO REQUEST_CHANGES")
            || upper.contains("0 CHANGES REQUESTED")
            || upper.contains("WITHOUT REQUEST_CHANGES")
        {
            return false;
        }
        upper.contains("REQUEST_CHANGES")
            || upper.contains("CHANGES_REQUESTED")
            || upper.contains("VERDICT: REQUEST CHANGES")
            || upper.contains("VERDICT: CHANGES REQUESTED")
            || upper.contains("VERDICT: REJECT")
    })
}

fn in_checkout(data: &Value, cwd: &str) -> bool {
    let mut matched = false;
    for key in ["cwd", "workdir", "working_directory"] {
        if let Some(value) = data.get(key) {
            if value.as_str().map(Path::new) != Some(Path::new(cwd)) {
                return false;
            }
            matched = true;
        }
    }
    matched
}

fn inspection_command(command: &str) -> Option<&str> {
    let inner = if command.starts_with("git ") {
        command
    } else {
        let (shell, rest) = command.split_once(' ')?;
        if !matches!(
            shell,
            "sh" | "bash"
                | "zsh"
                | "/bin/sh"
                | "/bin/bash"
                | "/bin/zsh"
                | "/usr/bin/bash"
                | "/usr/bin/zsh"
        ) {
            return None;
        }
        let (flag, quoted) = rest.split_once(' ')?;
        if !matches!(flag, "-lc" | "-c") {
            return None;
        }
        quoted.strip_prefix('\'')?.strip_suffix('\'')?
    };
    inner
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b" ._/-:^~".contains(&b))
        .then_some(inner)
}

fn matches_check(args: &str, check: &str, cwd: &str) -> bool {
    let Ok(data) = serde_json::from_str::<Value>(args) else {
        return false;
    };
    if !in_checkout(&data, cwd) {
        return false;
    }
    let Some(command) = data
        .get("command")
        .or_else(|| data.get("cmd"))
        .and_then(Value::as_str)
    else {
        return false;
    };
    let check = check.trim();
    if check.is_empty() {
        return false;
    }
    if command.trim() == check {
        return true;
    }
    // Codex records the shell invocation rather than the inner command.
    let Some((shell, args)) = command.trim().split_once(' ') else {
        return false;
    };
    let name = shell.rsplit(['/', '\\']).next().unwrap_or_default();
    if !matches!(
        name,
        "sh" | "bash" | "zsh" | "pwsh" | "powershell" | "powershell.exe" | "pwsh.exe"
    ) {
        return false;
    }
    let Some((flag, inner)) = args.split_once(' ') else {
        return false;
    };
    matches!(flag, "-lc" | "-c" | "-Command")
        && (inner == format!("'{check}'") || inner == format!("\"{check}\""))
}

pub(super) async fn require_visible_index(root: &Path) -> Result<()> {
    // A clean status can still be mid-merge or mid-rebase. Never bypass Git's
    // normal sequencer by advancing the branch under such an operation.
    let admin = text(&git_hardened(root, &["rev-parse", "--absolute-git-dir"]).await?);
    for marker in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-apply",
        "rebase-merge",
        "sequencer",
    ] {
        if tokio::fs::try_exists(Path::new(&admin).join(marker)).await? {
            return Err(CoreError::Invalid(
                "Finish the current Git operation before proceeding with Crew work.".into(),
            ));
        }
    }
    if !crate::crew::index_flags::flagged(root).await?.is_empty() {
        return Err(CoreError::Invalid(
            "Inspect hidden Git index entries before proceeding with Crew work.".into(),
        ));
    }
    Ok(())
}

pub(super) async fn clean_head(cwd: &str) -> std::result::Result<String, &'static str> {
    let path = Path::new(cwd);
    let status = git_hardened_capped(
        path,
        &[
            "status",
            "--porcelain",
            "--untracked-files=normal",
            "--ignore-submodules=none",
        ],
        1024 * 1024,
    )
    .await
    .map_err(|_| "Cannot read the goal's Git checkout.")?;
    if !status.is_empty() {
        return Err(
            "Integrate the work into a clean local commit before verification. Preserve unrelated changes.",
        );
    }
    crate::crew::verify::head(path)
        .await
        .map(|head| head.as_str().to_owned())
        .ok_or("Cannot identify the goal's current commit.")
}

fn writer_heads(goal: &CrewGoal) -> impl Iterator<Item = &str> {
    goal.attempts
        .iter()
        .filter(|a| a.state == "succeeded" && a.superseded_at.is_none())
        .filter_map(|a| a.writer_head.as_deref())
}

async fn ancestor(cwd: &str, base: &str, head: &str) -> bool {
    use crate::source_control::forge::crew::is_commit;
    is_commit(base)
        && is_commit(head)
        && git_hardened(Path::new(cwd), &["merge-base", "--is-ancestor", base, head])
            .await
            .is_ok()
}

async fn dedicated_writer(
    parent: &str,
    worker: &str,
    branch: &str,
    base: &str,
) -> Result<std::path::PathBuf> {
    use crate::source_control::git::{checkout_root, worktree_records_hardened};
    let lead = checkout_root(Path::new(parent)).await?;
    let root = crate::util::canonicalize(Path::new(worker))?;
    let records = worktree_records_hardened(Path::new(parent)).await?;
    let mut holders = records
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.branch.as_deref() == Some(branch));
    let dedicated = holders.next().is_some_and(|(index, entry)| {
        index != 0
            && root != lead
            && !entry.locked
            && !entry.prunable
            && !entry.bare
            && !entry.detached
            && entry.revision == base
            && crate::util::canonicalize(&entry.path).is_ok_and(|path| path == root)
    }) && holders.next().is_none();
    if !dedicated {
        return Err(CoreError::Invalid(
            "Cannot confirm the dedicated writer checkout and branch.".into(),
        ));
    }
    Ok(root)
}

/// A persisted writer branch can lag behind a later goal after the lead merged
/// it. Update only this bot's unique linked checkout, never the lead or primary
/// checkout. The hardened command disables hooks, filters and external helpers.
async fn advance_writer(
    parent: &str,
    worker: &str,
    branch: &str,
    base: &str,
    baseline: &str,
) -> Result<()> {
    let root = dedicated_writer(parent, worker, branch, base).await?;
    if clean_head(worker).await.as_deref() != Ok(base) {
        return Err(CoreError::Invalid(
            "Cannot confirm the clean, dedicated writer checkout. Preserve it and inspect the branch before retrying.".into()
        ));
    }
    git_hardened(&root, &[
        "-c", &format!("branch.{branch}.mergeOptions=--ff-only"),
        "-c", "submodule.recurse=false",
        "-c", "maintenance.auto=false",
        "merge", "--ff-only", "--no-autostash", "--no-overwrite-ignore", baseline,
    ]).await.map_err(|_| CoreError::Invalid(
        "The writer checkout could not advance safely to this goal. Inspect it before retrying.".into()
    ))?;
    if clean_head(worker).await.as_deref() != Ok(baseline) {
        return Err(CoreError::Invalid(
            "The writer checkout changed while advancing to the goal commit.".into(),
        ));
    }
    Ok(())
}

/// A rejected commit stays in its checkout for inspection. It must not become
/// an implicit baseline just because the next attempt reused the same worker.
async fn writer_start(parent: &str, worker: &str, goal: &CrewGoal, branch: &str) -> Result<String> {
    same_repository(parent, worker).await?;
    let base = clean_head(worker)
        .await
        .map_err(|s| CoreError::Invalid(s.into()))?;
    let parent_head = crate::crew::verify::head(Path::new(parent))
        .await
        .ok_or_else(|| CoreError::Invalid("Cannot identify the lead checkout.".into()))?;
    if base != goal.baseline_head
        && ancestor(worker, &base, &goal.baseline_head).await
        && ancestor(parent, &goal.baseline_head, parent_head.as_str()).await
    {
        advance_writer(parent, worker, branch, &base, &goal.baseline_head).await?;
        return Ok(goal.baseline_head.clone());
    }
    if !ancestor(worker, &goal.baseline_head, &base).await
        || !(writer_heads(goal).any(|tip| tip == base)
            || ancestor(parent, &base, parent_head.as_str()).await)
    {
        return Err(CoreError::Invalid(
            "The writer checkout contains unaccepted history. Preserve it for inspection and retry from the goal checkout or an accepted writer commit.".into()
        ));
    }
    Ok(base)
}

/// A candidate must contain every current scoped writer contribution. Only
/// service-recorded tips count, even if a summary contains a plausible Git ID.
pub(super) async fn require_writer_history(cwd: &str, goal: &CrewGoal, head: &str) -> Result<()> {
    for tip in writer_heads(goal) {
        if !ancestor(cwd, tip, head).await {
            return Err(CoreError::Invalid(format!(
                "The candidate is missing writer commit {tip}. Merge the accepted commits with their history before verification."
            )));
        }
    }
    Ok(())
}

#[derive(Debug)]
struct WriterEvidence {
    tip: Option<String>,
    report: String,
}

/// A scoped writer must leave a clean, descendant commit. Read both sides of a
/// rename as deletion and addition, without relying on the worker’s summary or
/// resolving deleted files against the current filesystem.
async fn writer_evidence(
    cwd: &str,
    base: &str,
    owned: &[String],
    summary: &str,
) -> Result<WriterEvidence> {
    let tip = clean_head(cwd)
        .await
        .map_err(|s| CoreError::Invalid(s.into()))?;
    if tip == base {
        // Keep successful no-op work valid without letting a worker fabricate a
        // receipt that looks like a service-observed commit.
        return Ok(WriterEvidence {
            tip: None,
            report: if summary.trim_start().starts_with("Commit ") {
                format!("No new commit at {base}\n{summary}")
            } else {
                summary.to_owned()
            },
        });
    }
    let root = Path::new(cwd);
    git_hardened(root, &["merge-base", "--is-ancestor", base, &tip])
        .await
        .map_err(|_| {
            CoreError::Invalid(
                "The worker commit no longer descends from its starting checkout.".into(),
            )
        })?;
    let grants = owned
        .iter()
        .map(|raw| {
            crate::crew::autopilot::validate_channel_owned_path(raw).map_err(CoreError::Invalid)
        })
        .collect::<Result<Vec<_>>>()?;
    let names = git_hardened_capped(
        root,
        &[
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--ignore-submodules=none",
            base,
            &tip,
            "--",
        ],
        1024 * 1024,
    )
    .await?;
    for bytes in names.split(|b| *b == 0).filter(|name| !name.is_empty()) {
        let path = std::str::from_utf8(bytes).map_err(|_| CoreError::Invalid(
            "The worker commit contains a file name that cannot be checked against owned_paths.".into()
        ))?;
        if !grants.iter().any(|grant| grant.covers_git_path(path)) {
            return Err(CoreError::Invalid(
                "The worker commit changed files outside its assigned owned_paths. Inspect the commit before integration.".into()
            ));
        }
    }
    let report = summary
        .strip_prefix(&format!("Commit {tip}\n"))
        .unwrap_or(summary);
    Ok(WriterEvidence {
        report: format!("Commit {tip}\nBase {base}\n{report}"),
        tip: Some(tip),
    })
}

async fn same_repository(parent: &str, worker: &str) -> Result<()> {
    let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let repo = text(&git_hardened(Path::new(parent), &args).await?);
    let worker_repo = text(&git_hardened(Path::new(worker), &args).await?);
    if repo.is_empty() || worker_repo != repo {
        return Err(CoreError::Invalid(
            "The goal worker is in another repository.".into(),
        ));
    }
    Ok(())
}

async fn verify_checkout(parent: &str, worker: &str) -> Result<String> {
    same_repository(parent, worker).await?;
    let head = clean_head(parent)
        .await
        .map_err(|msg| CoreError::Invalid(msg.into()))?;
    if clean_head(worker)
        .await
        .map_err(|msg| CoreError::Invalid(msg.into()))?
        != head
    {
        return Err(CoreError::Invalid(
            "Bring the verification checkout to the integrated goal commit before retrying.".into(),
        ));
    }
    Ok(head)
}

pub(super) fn require_verified(
    goal: &CrewGoal,
    head: &str,
    final_result: bool,
) -> super::Result<()> {
    let marker = format!("Verified HEAD {head}");
    for step in &goal.plan.steps {
        if step.kind == "work" || (!final_result && step.kind == "delivery") {
            continue;
        }
        let verified = goal.attempts.iter().any(|a| {
            a.step_id == step.id
                && a.state == "succeeded"
                && a.superseded_at.is_none()
                && a.evidence.as_deref().and_then(|s| s.lines().next()) == Some(marker.as_str())
        });
        if !verified {
            return Err(invalid(format!(
                "Step {} needs fresh evidence for the current commit.",
                step.id
            )));
        }
    }
    Ok(())
}

impl Core {
    pub(in crate::crew::channel_runner) async fn start_goal_attempt(
        &self,
        parent: &Thread,
        active: &ActiveChannelBotRun,
        cwd: &str,
        profile: &ProjectCrewProfile,
        selection: (&str, &orbyn_contracts::ModelSelection),
        prompt: &mut String,
    ) -> Result<()> {
        let Some(goal) = self.store.crew_goal(&parent.id)? else {
            return Ok(());
        };
        let Some(attempt) = goal.attempts.iter().find(|a| a.task_id == active.task_id) else {
            if matches!(goal.state.as_str(), "planning" | "active" | "paused") {
                return Err(CoreError::CrewTaskBusy(
                    "Only claimed work can start during a Crew goal.".into(),
                ));
            }
            // The durable store also rejects a late start from a retired goal.
            return self
                .store
                .mark_crew_goal_attempt(&parent.id, &active.task_id, "running", None);
        };
        if !self.goal_lead_allowed(parent)
            || attempt.state != "queued"
            || attempt.superseded_at.is_some()
        {
            return Err(CoreError::Invalid(
                "This goal attempt is no longer eligible to run.".into(),
            ));
        }
        let step = goal
            .plan
            .steps
            .iter()
            .find(|s| s.id == attempt.step_id)
            .ok_or_else(|| CoreError::Invalid("Unknown goal step.".into()))?;
        super::ensure_role(&step.kind, active.role)
            .map_err(|_| CoreError::Invalid("The worker role changed after delegation.".into()))?;
        let head = if matches!(step.kind.as_str(), "review" | "check") {
            Some(verify_checkout(&parent.cwd, cwd).await?)
        } else {
            None
        };
        self.validate_goal_checks(parent, &goal)?;
        let writer_base = if step.kind == "work"
            && active.worktree_isolated
            && active.worktree.is_some()
            && !active.owned_paths.is_empty()
            && !crate::crew::channel_runner::is_read_only_bot_role(active.role)
        {
            let branch = crate::crew::worktree::bot_worktree_purpose(&parent.id, &active.bot_id)
                .map_err(CoreError::Invalid)?;
            let base = writer_start(&parent.cwd, cwd, &goal, &branch).await?;
            if selection.0 == "codex" && handoff::eligible(active, cwd) {
                dedicated_writer(&parent.cwd, cwd, &branch, &base).await?;
                handoff::require_clean_start(Path::new(cwd)).await?;
            }
            Some(base)
        } else {
            None
        };
        if let Some(revision) = &head {
            if selection.0 != "codex" || revision == &goal.baseline_head {
                return Err(CoreError::Invalid(
                    "Use a Codex verifier on the integrated changes.".into(),
                ));
            }
            git_hardened(
                Path::new(cwd),
                &["merge-base", "--is-ancestor", &goal.baseline_head, revision],
            )
            .await
            .map_err(|_| {
                CoreError::Invalid(
                    "The integrated revision must descend from the original goal commit.".into(),
                )
            })?;
            require_writer_history(cwd, &goal, revision).await?;
            if git_hardened(
                Path::new(cwd),
                &[
                    "diff",
                    "--name-only",
                    "--no-ext-diff",
                    &goal.baseline_head,
                    revision,
                ],
            )
            .await?
            .is_empty()
            {
                return Err(CoreError::Invalid(
                    "The integrated goal diff is empty.".into(),
                ));
            }
        }
        let instruction = match step.kind.as_str() {
            "check" => format!("Run each configured check separately and exactly as listed here: {}. End with VERDICT: PASS only when all passed, otherwise VERDICT: FAIL.", serde_json::json!(profile.checks)),
            "review" => format!("Run exactly git diff {}...HEAD from the worker checkout. Inspect the entire goal diff. Name any issues. End with VERDICT: APPROVE or VERDICT: REQUEST_CHANGES.",goal.baseline_head),
            "work" if selection.0 == "codex" && writer_base.is_some() && handoff::eligible(active, cwd) => {
                "Do not run git add or git commit. Leave only your assigned changes unstaged in this checkout. Run focused tests without leaving generated files (use python3 -B for Python). Report the test results. Orbyn will validate and commit your edits locally. End with RESULT: DONE only if the work and tests succeeded, otherwise RESULT: BLOCKED.".into()
            }
            _ => "Report evidence and your local commit for integration. End with RESULT: DONE only if the work succeeded, otherwise RESULT: BLOCKED.".into(),
        };
        prompt.push_str(&format!(
            "\n\nGoal step {}. Do not publish, merge or delegate. {instruction}",
            step.id
        ));
        self.store.start_crew_goal_bot(
            &parent.id,
            &active.task_id,
            head.as_deref().or(writer_base.as_deref()),
            selection.0,
            selection.1,
        )?;
        let proof = GoalProof {
            kind: step.kind.clone(),
            head,
            writer_base,
            checks: profile.checks.clone(),
            cwd: cwd.to_owned(),
            baseline: goal.baseline_head.clone(),
            failed: false,
            calls: HashMap::new(),
        };
        self.crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .goal_proofs
            .insert(active.task_id.clone(), proof);
        self.crew.channels.notify_goal(&parent.id);
        Ok(())
    }

    pub(in crate::crew::channel_runner) async fn finish_goal_attempt(
        &self,
        active: &ActiveChannelBotRun,
        child_thread_id: &str,
        proof: &GoalProof,
        summary: &str,
    ) -> Result<()> {
        proof
            .verify(summary)
            .map_err(|s| CoreError::Invalid(s.into()))?;
        let evidence = if let Some(head) = &proof.head {
            let parent = self.store.thread(&active.parent_thread_id)?;
            let worker = self.store.thread(child_thread_id)?;
            let goal = self
                .store
                .crew_goal(&parent.id)?
                .ok_or_else(|| CoreError::Invalid("Missing active goal.".into()))?;
            self.validate_goal_checks(&parent, &goal)?;
            if verify_checkout(&parent.cwd, &worker.cwd).await? != *head {
                return Err(CoreError::Invalid(
                    "The revision changed during verification. Verify again.".into(),
                ));
            }
            require_writer_history(&parent.cwd, &goal, head).await?;
            format!("Verified HEAD {head}\n{summary}")
        } else if let Some(base) = &proof.writer_base {
            if handoff::eligible(active, &proof.cwd) {
                handoff::commit_if_pending(self, active, child_thread_id, proof, base, summary)
                    .await?;
            }
            let receipt = writer_evidence(&proof.cwd, base, &active.owned_paths, summary).await?;
            if let Some(tip) = receipt.tip {
                self.store.finish_crew_goal_writer(
                    &active.parent_thread_id,
                    &active.task_id,
                    &tip,
                    &receipt.report,
                )?;
                self.crew.channels.notify_goal(&active.parent_thread_id);
                return Ok(());
            }
            receipt.report
        } else {
            summary.to_owned()
        };
        self.store.mark_crew_goal_attempt(
            &active.parent_thread_id,
            &active.task_id,
            "succeeded",
            Some(&evidence),
        )?;
        self.crew.channels.notify_goal(&active.parent_thread_id);
        Ok(())
    }
}
