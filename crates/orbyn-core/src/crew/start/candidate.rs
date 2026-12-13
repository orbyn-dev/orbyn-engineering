//! Formal merge verification. The lead supplies identity, never policy or executable checks.

use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{CrewError, CrewGoal, Thread};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Core, Launch, Links, McpBinding, Stamper, internal, invalid, refuse_secret};
use crate::source_control::forge::crew::is_commit;
use crate::source_control::git::git_hardened;
use crate::store::CrewReview;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    goal_id: String,
    head: String,
}

pub(super) struct Candidate<'a> {
    pub(super) goal: CrewGoal,
    pub(super) head: &'a str,
    binding: &'a McpBinding,
}

// Name both sides of renames for routing. No wildcard grant or fallback to an empty scope.
async fn candidate_files(thread: &Thread, base: &str, head: &str) -> Result<Vec<Value>, CrewError> {
    let diff = git_hardened(
        Path::new(&thread.cwd),
        &[
            "diff-tree",
            "-r",
            "--name-only",
            "--no-renames",
            "--no-ext-diff",
            "-z",
            base,
            head,
        ],
    )
    .await
    .map_err(internal)?;
    let paths =
        std::str::from_utf8(&diff).map_err(|_| invalid("The formal task needs UTF-8 paths."))?;
    let files: Vec<_> = paths
        .split_terminator('\0')
        .map(|path| json!({"path":path,"mode":"read"}))
        .collect();
    if files.is_empty() {
        return Err(invalid("Formal verification needs a non-empty change."));
    }
    Ok(files)
}

fn drafts(head: &str, checks: &[String], files: Vec<Value>) -> (Value, Value) {
    let brief = json!({
        "kind":"test",
        "outcome":format!("Verify the integrated commit {head} without editing or publishing anything."),
        "inputs":[],
        "files":files,
        "allowed_effects":["read_repo"],
        "stop_when":[format!("Confirm the clean checkout is at {head}. Use crew_report with that commit and your findings. Do not change the checkout.")],
        "budget":{"turns":4,"minutes":30}
    });
    let checks: Vec<_> = checks
        .iter()
        .enumerate()
        .map(|(i, run)| {
            json!({
                "id":format!("goal-check-{}", i + 1),
                "kind":"command",
                "params":{"run":run},
                "proves":"The configured project check succeeds on the integrated revision."
            })
        })
        .collect();
    (brief, json!({"checks":checks,"protected_paths":[]}))
}

impl Core {
    pub(super) async fn start_goal_candidate(
        self: &Arc<Self>,
        binding: &McpBinding,
        thread: &Thread,
        stamper: &Stamper,
        args: &Value,
    ) -> Result<Value, CrewError> {
        let request: Request = serde_json::from_value(args.clone())
            .map_err(|_| invalid("Supply only goal_id and head for formal verification."))?;
        self.require_goal_lead(binding, thread)?;
        let goal = self
            .store
            .crew_goal(&thread.id)
            .map_err(internal)?
            .filter(|g| {
                g.id == request.goal_id && g.state == "active" && g.plan.delivery == "merge"
            })
            .ok_or_else(|| {
                invalid("Formal verification requires the current active merge goal.")
            })?;
        let candidate = Candidate {
            goal,
            head: &request.head,
            binding,
        };
        self.validate_goal_candidate_start(thread, &candidate)
            .await?;
        let files = candidate_files(thread, &candidate.goal.baseline_head, candidate.head).await?;
        let (draft, answer) = drafts(candidate.head, &candidate.goal.checks, files);
        refuse_secret(&draft)?;
        refuse_secret(&answer)?;
        let (brief, key) = self.crew_drafts(stamper, &draft, &answer)?;
        self.launch_bound_task(
            Launch {
                lead: thread,
                now: stamper.now.clone(),
                brief,
                key,
                role: None,
                lane: None,
                lane_keeps_lead: false,
                author_engine: None,
                prefix: "worker",
                prompt: None,
                links: Links::default(),
            },
            super::TaskBinding::Goal(&candidate),
        )
        .await
    }

    pub(super) async fn validate_goal_candidate_start(
        &self,
        thread: &Thread,
        candidate: &Candidate<'_>,
    ) -> Result<(), CrewError> {
        let current = self.store.thread(&thread.id).map_err(internal)?;
        self.require_goal_lead(candidate.binding, &current)?;
        let goal = &candidate.goal;
        let head = candidate.head;
        self.store
            .require_new_goal_candidate(&goal.id, head)
            .map_err(internal)?;
        self.validate_goal_checks(&current, goal)
            .map_err(internal)?;
        if current.cwd != thread.cwd
            || !is_commit(head)
            || !is_commit(&goal.baseline_head)
            || head == goal.baseline_head
            || self
                .clean_goal_delivery_head(&current)
                .await
                .map_err(internal)?
                != head
            || self
                .pin_crew_goal_origin(&current, &goal.plan.delivery)
                .await
                .map_err(internal)?
                .as_str()
                != goal.origin.as_deref().unwrap_or_default()
        {
            return Err(invalid(
                "Use the verified clean commit in the original goal checkout.",
            ));
        }
        self.require_delivery_proof(goal, head).map_err(internal)
    }

    pub(super) async fn goal_review_base(
        &self,
        thread: &Thread,
        review: Option<&CrewReview>,
    ) -> Result<Option<(String, String)>, CrewError> {
        let Some(review) = review else {
            return Ok(None);
        };
        let Some((id, base, head)) = self
            .store
            .crew_goal_subject(&review.subject_id)
            .map_err(internal)?
        else {
            return Ok(None);
        };
        let goal = self
            .store
            .crew_goal(&thread.id)
            .map_err(internal)?
            .filter(|g| {
                g.id == id
                    && g.state == "active"
                    && g.baseline_head == base
                    && g.plan.delivery == "merge"
            })
            .ok_or_else(|| invalid("The formal review no longer belongs to the active goal."))?;
        self.validate_goal_checks(thread, &goal).map_err(internal)?;
        self.require_delivery_proof(&goal, &head)
            .map_err(internal)?;
        self.require_goal_candidate(thread, &review.subject_id, &head)
            .map_err(internal)?;
        if review.commit != head
            || self
                .store
                .crew_goal_candidate_task(&goal.id)
                .map_err(internal)?
                .as_deref()
                != Some(review.subject_id.as_str())
            || !self.goal_lead_allowed(thread)
            || self
                .clean_goal_delivery_head(thread)
                .await
                .map_err(internal)?
                != head
        {
            return Err(invalid("The formal review requires the verified checkout."));
        }
        Ok(Some((base, head)))
    }
}
