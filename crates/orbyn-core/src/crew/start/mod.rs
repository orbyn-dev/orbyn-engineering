//! `crew_start`: the lead hands the crew a brief and an answer key. The core checks both
//! against the protocol (shape, secrets, protected paths, the key's text in the brief),
//! routes the brief, stores the task, grants the leases and runs the worker through
//! `delegate`. The worker is sent only what `WorkerObject` allows (H1).

mod budget;
mod candidate;
mod disk;
mod launch;
mod protocol;
mod repo_checks;
#[cfg(test)]
mod tests;
mod worker;

pub(super) use disk::low_disk_check;
#[cfg(test)]
pub(super) use disk::{free_text, low_disk_reason};
pub(crate) use protocol::{ProtocolLaunch, reconcile_route};
#[cfg(test)]
pub(super) use repo_checks::needs_repo_checks;

use std::sync::Arc;

use orbyn_contracts::{
    AnswerKey, Brief, CrewError, CrewHash, CrewId, CrewMember, CrewToken, ErrorCode,
};
use serde_json::Value;

use super::capacity::PausedTrigger;
use super::guard::refuse_secret;
use super::leases::internal;
use super::stamp::Stamper;
use super::tool::{LEAD_MEMBER, invalid, stamp_now};
use crate::app::Core;
use crate::tools::mcp::McpBinding;

/// What a launch adds to a plain start: the rows that make the task a review run or a fix.
#[derive(Default)]
pub(super) struct Links {
    pub review: Option<crate::store::CrewReview>,
    pub fix: Option<crate::store::CrewFix>,
    /// Crew began this task itself (a review fix, a merge-comment fix), so it is Low priority and can be paused.
    pub crew_started: bool,
    /// Which trigger started it, with its own stable key, for the list of refused starts. Every Crew-started launch must
    /// set it; one that does not is recorded as `unknown` and logged. A person's start has none.
    pub trigger: Option<PausedTrigger>,
    /// Only a recorded correction review may select its retained candidate checkout.
    pub correction_subject: Option<String>,
    /// Version 2 selection for a protocol start (scheduled/background or person-started task).
    pub protocol: ProtocolLaunch,
}

/// A person-selected plan step and a lead's formal goal candidate are
/// separate authorities. A launch cannot silently combine or discard either.
enum TaskBinding<'a> {
    Unbound,
    PlanStep(&'a orbyn_contracts::CrewPlanStepRef),
    Goal(&'a candidate::Candidate<'a>),
}

/// One task to start. `prompt` is the whole first prompt when the caller writes it (a reviewer's);
/// without it the worker is sent the brief.
pub(super) struct Launch<'a> {
    pub lead: &'a orbyn_contracts::Thread,
    pub now: orbyn_contracts::CrewTimestamp,
    pub brief: Brief,
    pub key: orbyn_contracts::AnswerKey,
    pub role: Option<orbyn_contracts::RouteRole>,
    pub lane: Option<CrewToken>,
    /// The lane keeps the lead tier (locked by a repository rule, or owed to a merge). Only a review lane reads it.
    pub lane_keeps_lead: bool,
    pub author_engine: Option<CrewToken>,
    pub prefix: &'static str,
    pub prompt: Option<String>,
    pub links: Links,
}

/// The member id a task's worker has: its prefix and the start of the brief's hash.
pub(super) fn member_of(prefix: &str, brief: &Brief) -> Result<CrewMember, CrewError> {
    CrewMember::new(format!("{prefix}-{}", &brief.id.as_str()[7..15])).map_err(invalid)
}

/// Who is calling a Crew tool.
pub(super) enum Caller {
    Lead,
    Worker {
        task: Box<crate::store::CrewTask>,
        run: Box<crate::store::CrewRun>,
    },
    /// A channel-delegated Crew bot thread (`crew_delegate` / `@Bot` session).
    /// Treated as a worker (never `Caller::Lead`) so `StrictDepthOne` cannot be bypassed via
    /// legacy `crew_start` / `crew_review` / `crew_merge_*` / `crew_route` tools.
    ChannelBot,
}

impl Core {
    /// The caller is a worker when its thread works a Crew task, or a channel bot when its thread
    /// is owned by a channel-delegated Crew bot session. Neither is ever treated as `Caller::Lead`.
    pub(super) fn crew_caller(&self, binding: &McpBinding) -> Result<Caller, CrewError> {
        if let Some((task, run)) = self
            .store
            .crew_task_for_worker(&binding.scope.thread_id)
            .map_err(internal)?
        {
            return Ok(Caller::Worker {
                task: Box::new(task),
                run: Box::new(run),
            });
        }
        if self.is_channel_bot_thread(&binding.scope.thread_id) {
            return Ok(Caller::ChannelBot);
        }
        Ok(Caller::Lead)
    }

    /// `crew_start`. Only the lead starts a task (H3); a worker's call is `depth_exceeded`,
    /// or `run_ended` when its own run is over (H7).
    pub async fn crew_start_tool(
        self: &Arc<Self>,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        if !self.crew_enabled() {
            return Err(CrewError::new(ErrorCode::UnknownTool, "crew_start"));
        }
        match self.crew_caller(binding)? {
            Caller::Lead => {}
            Caller::Worker { task, .. } => {
                return Err(if crate::crew::lifecycle::is_final(&task.state) {
                    CrewError::new(ErrorCode::RunEnded, "this run has ended")
                } else {
                    CrewError::new(ErrorCode::DepthExceeded, "only the lead starts a task")
                });
            }
            Caller::ChannelBot => {
                return Err(CrewError::new(
                    ErrorCode::DepthExceeded,
                    "StrictDepthOne: channel bots cannot call crew_start",
                ));
            }
        }
        let Some(fields) = args.as_object() else {
            return Err(invalid("arguments: an object"));
        };
        let thread = self
            .store
            .thread(&binding.scope.thread_id)
            .map_err(|e| invalid(e.public_message()))?;
        let stamper = Stamper {
            crew_id: CrewId::new(thread.id.clone()).map_err(invalid)?,
            engine: CrewToken::new(binding.scope.family.clone())
                .map_err(|why| invalid(format!("engine: {why}")))?,
            member: CrewMember::new(LEAD_MEMBER).map_err(invalid)?,
            now: stamp_now()?,
        };
        if fields.contains_key("goal_id") || fields.contains_key("head") {
            // Holds the whole goal-candidate start chain; boxed to keep it off this tool's stack.
            return Box::pin(self.start_goal_candidate(binding, &thread, &stamper, args)).await;
        }
        if let Some(extra) = fields
            .keys()
            .find(|key| !["brief", "answer_key"].contains(&key.as_str()))
        {
            return Err(invalid(format!("{extra}: not an argument of crew_start")));
        }
        let brief_draft = fields
            .get("brief")
            .ok_or_else(|| invalid("brief: required"))?;
        let key_draft = fields
            .get("answer_key")
            .ok_or_else(|| invalid("answer_key: required"))?;
        if self
            .store
            .crew_goal(&thread.id)
            .map_err(internal)?
            .is_some_and(|goal| matches!(goal.state.as_str(), "active" | "planning" | "paused"))
        {
            return Err(invalid(
                "Use the current Crew goal's steps or its formal verification task.",
            ));
        }
        let (brief, key) = self.crew_drafts(&stamper, brief_draft, key_draft)?;
        // H2, after the shape: nothing the lead sent holds a secret.
        refuse_secret(args)?;
        // Holds the whole task-start chain; boxed to keep it off this tool's stack.
        Box::pin(self.launch_crew_task(Launch {
            lead: &thread,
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
        }))
        .await
    }

    /// Both drafts as objects. When either fails to parse the lead gets one error that lists every
    /// problem in both, not serde's first.
    fn crew_drafts(
        &self,
        stamper: &Stamper,
        brief_draft: &Value,
        key_draft: &Value,
    ) -> Result<(Brief, AnswerKey), CrewError> {
        let brief = stamper.brief(brief_draft);
        let placeholder = CrewHash::new(format!("sha256:{}", "0".repeat(64))).map_err(invalid)?;
        let key = stamper.answer_key(
            key_draft,
            brief.as_ref().map_or(&placeholder, |brief| &brief.id),
        );
        match (brief, key) {
            (Ok(brief), Ok(key)) => Ok((brief, key)),
            (brief, key) => {
                let all = super::draft::problems(brief_draft, key_draft);
                if all.is_empty() {
                    return Err(brief.err().or(key.err()).expect("one of the two failed"));
                }
                Err(invalid(format!(
                    "{} problem(s) in the drafts: {}",
                    all.len(),
                    all.join("; ")
                )))
            }
        }
    }
}
