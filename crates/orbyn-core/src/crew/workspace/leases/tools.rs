use orbyn_contracts::{
    CrewError, CrewId, CrewObject, CrewPathPattern, ErrorCode, Lease, LeaseMode, LeaseState,
};
use serde_json::{Value, json};

use super::{
    Grant, LEASE_RELEASE_TOOL, LEASE_REQUEST_TOOL, MAX_LIVE_LEASES_PER_MEMBER, covers,
    draft_expiry, draft_mode, draft_paths, internal, invalid, is_reviewer, lease_draft,
    refuse_protected, timestamp, utc_seconds,
};
use crate::app::Core;
use crate::crew::guard::refuse_secret;
use crate::error::CoreError;
use crate::tools::mcp::McpBinding;

impl Core {
    /// Runs a member lease tool for the MCP service.
    /// Runs a member lease tool for the MCP service.
    pub(in crate::crew) async fn crew_lease_tool(
        self: &std::sync::Arc<Self>,
        binding: &McpBinding,
        tool: &str,
        args: &Value,
    ) -> Result<Value, CrewError> {
        if !self.crew_enabled() {
            return Err(CrewError::new(ErrorCode::UnknownTool, tool));
        }
        if tool == LEASE_REQUEST_TOOL {
            self.crew_lease_request_tool(binding, args).await
        } else {
            self.crew_lease_release_tool(binding, args).await
        }
    }

    /// `crew_lease_request`: a member asks for a lease it is allowed (H10, H11). The member is the
    /// caller, never the draft; a write lease must lie inside the brief, off the protected paths, and
    /// a lease overlapping another member's is refused and the lead is told.
    async fn crew_lease_request_tool(
        self: &std::sync::Arc<Self>,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        let who = self.bus_sender(binding, LEASE_REQUEST_TOOL)?;
        let Some(task_id) = who.task.clone() else {
            return Err(CrewError::new(
                ErrorCode::NotAuthorized,
                "only a member working a task requests a lease",
            ));
        };
        let fields = lease_draft(LEASE_REQUEST_TOOL, args, &["paths", "mode", "expires_at"])?;
        let paths = draft_paths(fields)?;
        let mode = draft_mode(fields)?;
        let expires_at = draft_expiry(fields)?;
        let now = crate::util::unix_now();
        // H10: expires_at is later than the request itself. Whole seconds compare as text.
        if expires_at.as_str() <= timestamp(now)?.as_str() {
            return Err(CrewError::new(
                ErrorCode::LeaseExpired,
                "expires_at is not later than the request",
            ));
        }
        let task = self
            .store
            .crew_task(&task_id)
            .map_err(internal)?
            .ok_or_else(|| invalid("no such task"))?;
        let brief = self
            .store
            .crew_brief(&task_id)
            .map_err(internal)?
            .ok_or_else(|| invalid("no such brief"))?;
        if mode == LeaseMode::Write {
            // H10: a reviewer reads and reports, so it takes no write lease.
            if is_reviewer(&brief) {
                return Err(CrewError::new(
                    ErrorCode::NotAuthorized,
                    "a reviewer is never given a write lease",
                ));
            }
            // H11: a write lease never reaches a path the checks use.
            if let Some(key) = self.store.crew_answer_key(&task_id).map_err(internal)? {
                let asked: Vec<&CrewPathPattern> = paths.iter().collect();
                refuse_protected(&asked, &key.protected_paths)?;
            }
            // H10: a write lease lies inside the brief's write files, never wider.
            let granted: Vec<&CrewPathPattern> = brief
                .files
                .iter()
                .filter(|file| file.mode == LeaseMode::Write)
                .map(|file| &file.path)
                .collect();
            if let Some(path) = paths
                .iter()
                .find(|wanted| !granted.iter().any(|held| covers(held, wanted)))
            {
                return Err(CrewError::new(
                    ErrorCode::NotAuthorized,
                    format!("{path} is outside the files the brief asked for"),
                ));
            }
        }
        // A lease outlives nothing: it cannot be asked to run past the minutes the run itself may take.
        let started = crate::util::parse_time(&task.created_at).unwrap_or(now);
        let run_limit = started.saturating_add(i64::from(brief.budget.minutes) * 60);
        if expires_at.as_str() > utc_seconds(run_limit)?.as_str() {
            return Err(CrewError::new(
                ErrorCode::NotAuthorized,
                "expires_at is later than the run's own limit",
            ));
        }
        let run_id = CrewId::new(task.run_id.clone()).map_err(invalid)?;
        // H10: the live read, the conflict check and the insert are one step. A start and a
        // correction take the same lock for their check and grants, so no two grants can both pass.
        let _granting = self.crew.lease_grants.lock().await;
        // H10: the request can wait here for a grant in flight, so the clock is read again: the
        // grant is stamped and its expiry checked after the wait, never before it, and a request
        // whose expiry passed meanwhile is refused rather than stored already lapsed.
        let now = crate::util::unix_now();
        if expires_at.as_str() <= timestamp(now)?.as_str() {
            return Err(CrewError::new(
                ErrorCode::LeaseExpired,
                "expires_at is not later than the request",
            ));
        }
        let grant = Grant {
            brief: &brief,
            run_id: &run_id,
            holder: &who.member,
            now,
        };
        let lease = grant.lease(paths, mode, LeaseState::Granted, expires_at, None)?;
        // H2: nothing an object holds is a secret, a path included.
        refuse_secret(&CrewObject::Lease(lease.clone()).to_value())?;
        let live = self.live_crew_leases(who.crew_id.as_str(), now)?;
        // One member cannot fill the crew's lease table: at most MAX_LIVE_LEASES_PER_MEMBER live at a time.
        if live
            .iter()
            .filter(|(_, held)| held.holder == who.member)
            .count()
            >= MAX_LIVE_LEASES_PER_MEMBER
        {
            return Err(CrewError::new(
                ErrorCode::NotAuthorized,
                format!(
                    "a member holds at most {MAX_LIVE_LEASES_PER_MEMBER} live leases; release one first"
                ),
            ));
        }
        if let Some((_, held)) = live.iter().find(|(_, held)| lease.conflicts_with(held)) {
            let error = CrewError::new(
                ErrorCode::LeaseConflict,
                format!(
                    "the lease overlaps one held by {}; the lead decides who goes first",
                    held.holder
                ),
            );
            self.tell_lead_of(&who, &error);
            return Err(error);
        }
        // H10: the run can end while the request waits, and the run-end cleanup reads the live
        // leases after the task moved to its final state. The grant is stored only if that state
        // still stands when its own transaction reads it, so a waiting request cannot store a
        // grant the cleanup has already passed.
        let lease =
            self.store
                .add_crew_lease_grant(&task.id, &lease)
                .map_err(|error| match error {
                    CoreError::RunClosed => {
                        CrewError::new(ErrorCode::RunEnded, "this run has ended")
                    }
                    other => internal(other),
                })?;
        Ok(json!({ "id": lease.id, "state": lease.state }))
    }

    /// `crew_lease_release`: a member releases its own leases on exactly `paths`. A path it does not
    /// hold is `lease_not_held`; a release writes a new object, so the object table stays append-only.
    async fn crew_lease_release_tool(
        &self,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        let who = self.bus_sender(binding, LEASE_RELEASE_TOOL)?;
        let Some(task_id) = who.task.clone() else {
            return Err(CrewError::new(
                ErrorCode::NotAuthorized,
                "only a member working a task releases a lease",
            ));
        };
        let fields = lease_draft(LEASE_RELEASE_TOOL, args, &["paths"])?;
        let paths = draft_paths(fields)?;
        let now = crate::util::unix_now();
        let brief = self
            .store
            .crew_brief(&task_id)
            .map_err(internal)?
            .ok_or_else(|| invalid("no such brief"))?;
        // H10: the live read and the terminal objects it writes are one step with every grant, so a
        // release cannot read past a grant that lands before its write and then hide that grant.
        let _granting = self.crew.lease_grants.lock().await;
        let live = self.live_crew_leases(who.crew_id.as_str(), now)?;
        let mine: Vec<(String, Lease)> = live
            .into_iter()
            .filter(|(owner, lease)| {
                owner == &task_id && lease.holder == who.member && lease.paths == paths
            })
            .collect();
        if mine.is_empty() {
            return Err(CrewError::new(
                ErrorCode::LeaseNotHeld,
                "no such lease is held",
            ));
        }
        for (owner, lease) in mine {
            let grant = Grant {
                brief: &brief,
                run_id: &lease.run_id,
                holder: &lease.holder,
                now,
            };
            let ended = grant.ended(&lease, LeaseState::Released, "The member released it.")?;
            self.store
                .end_crew_lease_snapshot(&owner, &lease, &ended)
                .map_err(internal)?;
        }
        Ok(json!({ "ok": true }))
    }
}
