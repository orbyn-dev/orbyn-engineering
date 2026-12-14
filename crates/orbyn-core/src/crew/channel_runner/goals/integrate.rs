//! Build the entire integration in unreachable objects before advancing the lead once.
use std::path::Path;

use super::{
    Core, CrewGoal, McpBinding, Result, Thread, Value, current_goal, invalid, json, proof,
    public_error,
};
use crate::crew::goal::CrewGoalStore;
use crate::source_control::{
    forge::crew::is_commit,
    git::{git_hardened_capped, git_hardened_output_capped, text},
};

#[cfg(test)]
mod tests;

const SUBJECT: &str = "Integrate Crew goal work";
const CHANGED: &str =
    "The goal or checkout changed. Read status and inspect the checkout before retrying.";
const UNSAFE: &str =
    "Cannot safely integrate these writer commits. Inspect the goal and its Git history.";

// Serialize the final recheck and fast-forward across simultaneous tool calls.
static ADVANCE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) async fn apply(
    core: &Core,
    binding: &McpBinding,
    thread: &Thread,
    id: &str,
) -> Result<Value> {
    let goal = current_goal(core, &thread.id, id)?;
    let project = core
        .store
        .project(&thread.project_id)
        .map_err(public_error)?;
    let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let repo = git(Path::new(&project.path), &common).await?;
    if !project.is_git || repo.is_empty() || git(Path::new(&thread.cwd), &common).await? != repo {
        return Err(invalid(UNSAFE));
    }
    let plan = prepare(&thread.cwd, &goal).await?;
    let _guard = ADVANCE.lock().await;
    if git(Path::new(&thread.cwd), &common).await? != repo {
        return Err(invalid(CHANGED));
    }
    let head = plan
        .advance(&thread.cwd, || {
            let latest = core.store.thread(&thread.id).map_err(public_error)?;
            core.require_goal_lead(binding, &latest)?;
            if latest.cwd != thread.cwd
                || core
                    .store
                    .project(&latest.project_id)
                    .map_err(public_error)?
                    .path
                    != project.path
                || current_goal(core, &thread.id, id)? != goal
            {
                return Err(invalid(CHANGED));
            }
            Ok(())
        })
        .await?;
    core.store
        .invalidate_crew_goal_revision(&thread.id, id, &head)
        .map_err(public_error)?;
    core.crew_channels.notify_goal(&thread.id);
    Ok(json!({"goal":current_goal(core,&thread.id,id)?, "head":head}))
}

async fn git(root: &Path, args: &[&str]) -> Result<String> {
    git_hardened_capped(root, args, 65536)
        .await
        .map(|out| text(&out).trim().to_owned())
        .map_err(|_| invalid(UNSAFE))
}

async fn merged_tree(root: &Path, left: &str, right: &str) -> Result<String> {
    let tree = git(root, &["merge-tree", "--write-tree", "--no-messages", left, right]).await
        .map_err(|_| invalid("Writer changes conflict or Git cannot merge them safely. Inspect the separate checkouts before retrying."))?;
    if !is_commit(&tree) {
        return Err(invalid(UNSAFE));
    }
    Ok(tree)
}

async fn branch(root: &Path) -> Result<String> {
    let raw = git_hardened_capped(root, &["symbolic-ref", "--quiet", "HEAD"], 65536)
        .await
        .map_err(|_| {
            invalid("Check out a local branch before starting or integrating a Crew goal.")
        })?;
    let reference = std::str::from_utf8(&raw)
        .map_err(|_| invalid(UNSAFE))?
        .trim_end_matches(['\r', '\n']);
    let name = reference
        .strip_prefix("refs/heads/")
        .ok_or_else(|| invalid(UNSAFE))?;
    if name.is_empty() || name.contains('=') {
        return Err(invalid(UNSAFE));
    }
    Ok(name.to_owned())
}

// Accept only a chain of prior local integrations rooted at this goal's
// baseline. A repaired step may supersede a writer already in that history.
// Recompute each tree so an unrelated edit cannot hide in a merge resolution.
async fn accepted_parent(root: &Path, head: &str, baseline: &str, recorded: &[&str]) -> Result<()> {
    let mut cursor = head.to_owned();
    for _ in 0..recorded.len() {
        if cursor == baseline {
            return Ok(());
        }
        let line = git(
            root,
            &[
                "show",
                "-s",
                "--no-show-signature",
                "--format=%P %T %s",
                &cursor,
            ],
        )
        .await?;
        let mut fields = line.splitn(4, ' ');
        let (Some(left), Some(right), Some(tree), Some(subject)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(invalid(UNSAFE));
        };
        if subject != SUBJECT
            || !is_commit(left)
            || !recorded.contains(&right)
            || merged_tree(root, left, right).await? != tree
        {
            return Err(invalid(UNSAFE));
        }
        cursor = left.to_owned();
    }
    if cursor != baseline {
        return Err(invalid(UNSAFE));
    }
    Ok(())
}

struct Plan {
    branch: String,
    original: String,
    candidate: String,
}

async fn clean_parent(cwd: &str) -> Result<String> {
    proof::require_visible_index(Path::new(cwd))
        .await
        .map_err(public_error)?;
    proof::clean_head(cwd).await.map_err(invalid)
}

pub(super) async fn pin_checkout(cwd: &str) -> Result<(String, String)> {
    let root = Path::new(cwd);
    let original = branch(root).await?;
    let head = clean_parent(cwd).await?;
    if branch(root).await? != original {
        return Err(invalid(CHANGED));
    }
    Ok((original, head))
}

async fn prepare(cwd: &str, goal: &CrewGoal) -> Result<Plan> {
    let root = Path::new(cwd);
    if !is_commit(&goal.baseline_head)
        || goal
            .attempts
            .iter()
            .any(|a| matches!(a.state.as_str(), "queued" | "running"))
    {
        return Err(invalid(
            "Wait for the current goal steps to settle before integration.",
        ));
    }
    let mut recorded = Vec::new();
    let mut current = Vec::new();
    for attempt in &goal.attempts {
        let Some(tip) = attempt.writer_head.as_deref() else {
            continue;
        };
        if !is_commit(tip)
            || attempt.state != "succeeded"
            || !goal
                .plan
                .steps
                .iter()
                .any(|s| s.id == attempt.step_id && s.kind == "work")
        {
            return Err(invalid(UNSAFE));
        }
        recorded.push(tip);
        if attempt.superseded_at.is_none() {
            current.push(tip);
        }
    }
    if current.is_empty() {
        return Err(invalid(
            "No current scoped worker commits are ready for integration.",
        ));
    }
    let (branch, original) = pin_checkout(cwd).await?;
    if goal.baseline_branch.as_ref() != Some(&branch) {
        return Err(invalid(
            "Return to the original goal branch before integration. Start a new goal if the original branch was not recorded.",
        ));
    }
    let (status, _) = git_hardened_output_capped(
        root,
        &["config", "--get-regexp", r"^merge\..*\.driver$"],
        65536,
    )
    .await
    .map_err(|_| invalid(UNSAFE))?;
    if status.code() != Some(1) {
        return Err(invalid("Crew does not run custom Git merge drivers."));
    }
    accepted_parent(root, &original, &goal.baseline_head, &recorded).await?;
    let mut candidate = original.clone();
    for tip in current {
        git(
            root,
            &["merge-base", "--is-ancestor", &goal.baseline_head, tip],
        )
        .await?;
        let (status, _) = git_hardened_output_capped(
            root,
            &["merge-base", "--is-ancestor", tip, &candidate],
            1024,
        )
        .await
        .map_err(|_| invalid(UNSAFE))?;
        match status.code() {
            Some(0) => continue,
            Some(1) => {}
            _ => return Err(invalid(UNSAFE)),
        }
        let tree = merged_tree(root, &candidate, tip).await?;
        candidate = git(
            root,
            &[
                "-c",
                "user.name=Orbyn",
                "-c",
                "user.email=orbyn@localhost",
                "-c",
                "commit.gpgSign=false",
                "commit-tree",
                &tree,
                "-p",
                &candidate,
                "-p",
                tip,
                "-m",
                SUBJECT,
            ],
        )
        .await?;
        if !is_commit(&candidate) {
            return Err(invalid(UNSAFE));
        }
    }
    proof::require_writer_history(cwd, goal, &candidate)
        .await
        .map_err(public_error)?;
    Ok(Plan {
        branch,
        original,
        candidate,
    })
}

impl Plan {
    async fn advance(self, cwd: &str, authorize: impl FnOnce() -> Result<()>) -> Result<String> {
        let root = Path::new(cwd);
        if clean_parent(cwd).await? != self.original || branch(root).await? != self.branch {
            return Err(invalid(CHANGED));
        }
        authorize()?;
        if self.original != self.candidate {
            git(
                root,
                &[
                    "-c",
                    &format!("branch.{}.mergeOptions=--ff-only", self.branch),
                    "-c",
                    "submodule.recurse=false",
                    "-c",
                    "maintenance.auto=false",
                    "merge",
                    "--ff-only",
                    "--no-autostash",
                    "--no-overwrite-ignore",
                    "--no-edit",
                    &self.candidate,
                ],
            )
            .await?;
        }
        if branch(root).await? != self.branch || clean_parent(cwd).await? != self.candidate {
            return Err(invalid(CHANGED));
        }
        Ok(self.candidate)
    }
}
