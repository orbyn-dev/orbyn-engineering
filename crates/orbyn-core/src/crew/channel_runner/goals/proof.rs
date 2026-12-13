//! Record driver outcomes rather than trusting a claim in an assistant response.
//! A failed or missing result cannot become a pass merely because the turn completed.

use std::collections::HashMap;
use std::path::Path;

use orbyn_contracts::{AgUiEvent, CrewGoal, ProjectCrewProfile, Thread};
use serde_json::Value;

use crate::app::Core;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::crew::tool::invalid;
use crate::error::{CoreError, Result};
use crate::source_control::git::{git_hardened, text};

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

pub(super) async fn clean_head(cwd: &str) -> std::result::Result<String, &'static str> {
    let path = Path::new(cwd);
    let status = git_hardened(path, &["status", "--porcelain"])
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

async fn verify_checkout(parent: &str, worker: &str) -> Result<String> {
    let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let repo = text(&git_hardened(Path::new(parent), &args).await?);
    let worker_repo = text(&git_hardened(Path::new(worker), &args).await?);
    if repo.is_empty() || worker_repo != repo {
        return Err(CoreError::Invalid(
            "The verification worker is in another repository.".into(),
        ));
    }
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
            _ => "Report evidence and your local commit for integration. End with RESULT: DONE only if the work succeeded, otherwise RESULT: BLOCKED.".into(),
        };
        prompt.push_str(&format!(
            "\n\nGoal step {}. Do not publish, merge or delegate. {instruction}",
            step.id
        ));
        self.store.start_crew_goal_bot(
            &parent.id,
            &active.task_id,
            head.as_deref(),
            selection.0,
            selection.1,
        )?;
        let proof = GoalProof {
            kind: step.kind.clone(),
            head,
            checks: profile.checks.clone(),
            cwd: cwd.to_owned(),
            baseline: goal.baseline_head.clone(),
            failed: false,
            calls: HashMap::new(),
        };
        self.crew_channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .goal_proofs
            .insert(active.task_id.clone(), proof);
        self.crew_channels.notify_goal(&parent.id);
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
            format!("Verified HEAD {head}\n{summary}")
        } else {
            summary.to_owned()
        };
        self.store.mark_crew_goal_attempt(
            &active.parent_thread_id,
            &active.task_id,
            "succeeded",
            Some(&evidence),
        )?;
        self.crew_channels.notify_goal(&active.parent_thread_id);
        Ok(())
    }
}
