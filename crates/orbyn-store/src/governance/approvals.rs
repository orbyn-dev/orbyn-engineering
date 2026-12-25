//! Approval writes. The first decision wins by compare-and-set; losers get the
//! existing outcome. The audit row is committed with the decision and therefore
//! before the engine hears about it.

use orbyn_contracts::{
    ActionKind, AgUiEvent, Approval, ApprovalState, ApprovalVia, PolicyDecision, PolicyEffect,
    RunState,
};
use rusqlite::{OptionalExtension, Row, params};
use serde_json::{Value, json};

use crate::error::{CoreError, Result};
use crate::runs::{guard_active, set_state};
use crate::util::{new_id, now};
use crate::{AuditRecord, Store, insert_audit, insert_event, parse_json, parse_wire, wire_name};

pub struct NewApproval {
    /// Chosen by the caller so its waiter is registered before the row exists.
    pub id: String,
    pub run_id: String,
    pub engine: String,
    pub kind: ActionKind,
    pub target: String,
    pub summary: String,
    pub detail: Value,
    pub decision: PolicyDecision,
    pub via: Option<ApprovalVia>,
}

/// The allow rule stored by a `remember` decision.
pub struct RememberRule {
    pub kind: ActionKind,
    pub target: String,
    pub engine: String,
}

/// What a decision stores beside the approval row itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Remember {
    Nothing,
    /// The global policy rule `remember` writes.
    PolicyRule,
    /// The thread-scoped device grant a `thread` answer writes.
    ThreadGrant,
    /// A request answered by a grant that already stands: the allowed outcome is
    /// recorded and the grant keeps its original owner, mode and time.
    ThreadReuse,
}

pub(crate) fn activity_event(approval: &Approval) -> Result<AgUiEvent> {
    Ok(AgUiEvent::ActivitySnapshot {
        message_id: approval.id.clone(),
        activity_type: "approval".into(),
        content: serde_json::to_value(approval)?,
        replace: Some(true),
    })
}

/// An approval with its stored target.
pub(crate) fn approval_row(row: &Row<'_>) -> rusqlite::Result<(Approval, String)> {
    let detail: String = row.get("detail")?;
    Ok((
        Approval {
            id: row.get("id")?,
            thread_id: row.get("thread_id")?,
            run_id: row.get("run_id")?,
            kind: parse_wire(4, row.get("kind")?)?,
            summary: row.get("summary")?,
            detail: parse_json(7, &detail)?,
            state: parse_wire(8, row.get("state")?)?,
            decided_by: row.get("decided_by")?,
            decided_at: row.get("decided_at")?,
            created_at: row.get("created_at")?,
            via: row
                .get::<_, Option<String>>("via")?
                .and_then(|text| serde_json::from_str(&text).ok()),
        },
        row.get("target")?,
    ))
}

/// Adds the exact wait for this approval to the Code Mode run that asked it, from the approval's
/// creation to its decision or expiry. A direct approval (no `via`) counts nothing, and a row created
/// before waits were recorded (no `created_at_ms`) or a run stored before them (NULL `waited_ms`)
/// stays without a number. This is a derived metric: a failure here is logged and never rolls back the
/// decision that is being committed.
pub(crate) fn add_run_wait(tx: &rusqlite::Transaction<'_>, approval: &Approval) {
    if let Err(error) = add_run_wait_in(tx, approval) {
        tracing::warn!(%error, approval = %approval.id, "could not add a Code Mode wait");
    }
}

fn add_run_wait_in(tx: &rusqlite::Transaction<'_>, approval: &Approval) -> Result<()> {
    let Some(via) = &approval.via else {
        return Ok(());
    };
    let started: Option<i64> = tx.query_row(
        "SELECT created_at_ms FROM approvals WHERE id = ?1",
        [&approval.id],
        |row| row.get(0),
    )?;
    let Some(started) = started else {
        return Ok(());
    };
    // Cap the column below i64::MAX so SQLite never promotes the sum to REAL.
    const MAX_WAITED: i64 = i64::MAX / 2;
    let waited = crate::util::unix_now_ms().saturating_sub(started).max(0);
    tx.execute(
        "UPDATE code_runs SET waited_ms = CASE
                WHEN waited_ms > ?3 - ?2 THEN ?3
                ELSE waited_ms + ?2
            END
         WHERE run_id = ?1 AND waited_ms IS NOT NULL",
        params![via.code_run, waited, MAX_WAITED],
    )?;
    Ok(())
}

impl Store {
    /// Creates a pending approval and moves the run to `awaiting_approval`.
    /// Fails for a finished run, which the caller must treat as a denial.
    pub fn create_approval(&self, new: NewApproval) -> Result<Approval> {
        self.commit(|tx, appended| {
            let guard = guard_active(tx, &self.epoch, &new.run_id)?;
            let created_at_ms = crate::util::unix_now_ms();
            let approval = Approval {
                id: new.id,
                thread_id: guard.thread_id.clone(),
                run_id: new.run_id.clone(),
                kind: new.kind,
                summary: new.summary,
                detail: new.detail,
                state: ApprovalState::Pending,
                decided_by: None,
                decided_at: None,
                created_at: now(),
                via: new.via.clone(),
            };
            let device = new.kind == ActionKind::Device;
            let action = if device {
                "device.agent.request".to_owned()
            } else {
                "approval.request".to_owned()
            };
            let source = if device {
                "device".to_owned()
            } else {
                new.decision.source.clone()
            };
            let detail = if device {
                json!({
                    "approval_id": approval.id,
                    "agent": approval
                        .detail
                        .get("agent")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                })
            } else {
                json!({ "approval_id": approval.id, "reason": new.decision.reason })
            };
            insert_audit(
                tx,
                &AuditRecord {
                    actor: format!("engine:{}", new.engine),
                    action,
                    target: new.target.clone(),
                    decision: Some(new.decision.effect),
                    source,
                    thread_id: Some(guard.thread_id.clone()),
                    run_id: Some(new.run_id.clone()),
                    detail,
                },
            )?;
            tx.execute(
                "INSERT INTO approvals (id, thread_id, run_id, engine, kind, target, summary,
                    detail, state, created_at, via, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9, ?10, ?11)",
                params![
                    approval.id,
                    approval.thread_id,
                    approval.run_id,
                    new.engine,
                    wire_name(approval.kind)?,
                    new.target,
                    approval.summary,
                    serde_json::to_string(&approval.detail)?,
                    approval.created_at,
                    approval
                        .via
                        .as_ref()
                        .map(serde_json::to_string)
                        .transpose()?,
                    created_at_ms
                ],
            )?;
            // A question for you ends a snooze early.
            crate::threads::wake_early(tx, &guard.thread_id)?;
            match guard.state {
                RunState::Starting => set_state(
                    tx,
                    &new.run_id,
                    RunState::Starting,
                    RunState::AwaitingApproval,
                )?,
                RunState::Running => set_state(
                    tx,
                    &new.run_id,
                    RunState::Running,
                    RunState::AwaitingApproval,
                )?,
                _ => {}
            }
            let record = insert_event(
                tx,
                appended,
                &guard.thread_id,
                Some(&new.run_id),
                &activity_event(&approval)?,
            )?;
            tx.execute(
                "UPDATE approvals SET event_seq = ?2 WHERE id = ?1",
                params![approval.id, record.seq],
            )?;
            Ok(approval)
        })
    }

    /// Records the first decision. A later decision fails with `AlreadyDecided`
    /// carrying the outcome that stands.
    pub fn decide_approval(
        &self,
        id: &str,
        allow: bool,
        remember: bool,
        actor: &str,
    ) -> Result<Approval> {
        let state = if allow {
            ApprovalState::Allowed
        } else {
            ApprovalState::Denied
        };
        let remember = if remember && allow {
            Remember::PolicyRule
        } else {
            Remember::Nothing
        };
        self.resolve(id, state, remember, actor)
    }

    /// Records the answer to a device request. A `thread` answer stores the
    /// grant in this same transaction, so an allowed row and its grant cannot
    /// disagree.
    pub fn decide_device_approval(
        &self,
        id: &str,
        allow: bool,
        thread: bool,
        reuse: bool,
        actor: &str,
    ) -> Result<Approval> {
        let state = if allow {
            ApprovalState::Allowed
        } else {
            ApprovalState::Denied
        };
        let remember = if allow && thread && reuse {
            Remember::ThreadReuse
        } else if allow && thread {
            Remember::ThreadGrant
        } else {
            Remember::Nothing
        };
        self.resolve(id, state, remember, actor)
    }

    /// Expires one approval, leaving an existing decision untouched. Returns the
    /// outcome that stands either way.
    pub fn expire_approval(&self, id: &str, actor: &str) -> Result<Approval> {
        match self.resolve(id, ApprovalState::Expired, Remember::Nothing, actor) {
            Err(CoreError::AlreadyDecided(existing)) => Ok(*existing),
            other => other,
        }
    }

    fn resolve(
        &self,
        id: &str,
        state: ApprovalState,
        remember: Remember,
        actor: &str,
    ) -> Result<Approval> {
        self.commit(|tx, appended| {
            let row = tx
                .query_row("SELECT * FROM approvals WHERE id = ?1", [id], approval_row)
                .optional()?;
            let (mut approval, target) =
                row.ok_or_else(|| CoreError::NotFound("approval".into()))?;
            if approval.state != ApprovalState::Pending {
                return Err(CoreError::AlreadyDecided(Box::new(approval)));
            }
            match (approval.kind, remember) {
                (ActionKind::Device, Remember::PolicyRule) => {
                    return Err(CoreError::Invalid(
                        "A device request cannot store a global rule.".into(),
                    ));
                }
                (kind, Remember::ThreadGrant | Remember::ThreadReuse)
                    if kind != ActionKind::Device =>
                {
                    return Err(CoreError::Invalid(
                        "Only a device request can store a thread grant.".into(),
                    ));
                }
                _ => {}
            }
            let guard = guard_active(tx, &self.epoch, &approval.run_id)?;
            let engine: String =
                tx.query_row("SELECT engine FROM approvals WHERE id = ?1", [id], |row| {
                    row.get(0)
                })?;
            let effect = if state == ApprovalState::Allowed {
                PolicyEffect::Allow
            } else {
                PolicyEffect::Deny
            };
            let device = approval.kind == ActionKind::Device;
            let device_agent = approval
                .detail
                .get("agent")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let action = match (device, state) {
                (true, ApprovalState::Allowed) => "device.agent.grant".to_owned(),
                (true, ApprovalState::Denied) => "device.agent.deny".to_owned(),
                _ => format!("approval.{}", wire_name(state)?),
            };
            let answer = if device {
                match (state, remember) {
                    (ApprovalState::Allowed, Remember::ThreadGrant | Remember::ThreadReuse) => {
                        Some("thread")
                    }
                    (ApprovalState::Allowed, _) => Some("once"),
                    (ApprovalState::Denied, _) => Some("deny"),
                    _ => None,
                }
            } else {
                None
            };
            let detail = if device {
                let mut detail = json!({ "approval_id": id, "agent": &device_agent });
                if let Some(answer) = answer {
                    detail["answer"] = json!(answer);
                }
                if actor == "lead" {
                    detail["by"] = json!("lead");
                }
                detail
            } else {
                json!({ "approval_id": id, "remember": remember == Remember::PolicyRule })
            };
            insert_audit(
                tx,
                &AuditRecord {
                    actor: actor.to_owned(),
                    action,
                    target: target.clone(),
                    decision: Some(effect),
                    source: "user".into(),
                    thread_id: Some(guard.thread_id.clone()),
                    run_id: Some(approval.run_id.clone()),
                    detail,
                },
            )?;
            let stamp = now();
            if let Some(answer) = answer {
                approval.detail["answer"] = json!(answer);
            }
            let changed = tx.execute(
                "UPDATE approvals SET state = ?2, decided_by = ?3, decided_at = ?4,
                    detail = ?5
                 WHERE id = ?1 AND state = 'pending'",
                params![
                    id,
                    wire_name(state)?,
                    actor,
                    stamp,
                    serde_json::to_string(&approval.detail)?
                ],
            )?;
            if changed == 0 {
                return Err(CoreError::Internal(
                    "approval changed in transaction".into(),
                ));
            }
            approval.state = state;
            approval.decided_by = Some(actor.to_owned());
            approval.decided_at = Some(stamp.clone());
            add_run_wait(tx, &approval);
            match remember {
                Remember::PolicyRule => self.remember_rule(
                    tx,
                    &RememberRule {
                        kind: approval.kind,
                        target,
                        engine,
                    },
                    actor,
                    &stamp,
                )?,
                Remember::ThreadGrant | Remember::ThreadReuse => {
                    let facts = crate::device_grants::DeviceGrantFacts {
                        platform: approval
                            .detail
                            .get("platform")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        name: approval
                            .detail
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        by: (actor == "lead").then(|| "lead".to_owned()),
                        mode: approval
                            .detail
                            .get("mode")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    };
                    crate::device_grants::grant_in(
                        tx,
                        &guard.thread_id,
                        &target,
                        &device_agent,
                        &facts,
                        &stamp,
                        remember == Remember::ThreadReuse,
                    )?
                }
                Remember::Nothing => {}
            }
            let remaining = crate::questions::open_requests(tx, &approval.run_id)?;
            if remaining == 0 && guard.state == RunState::AwaitingApproval {
                set_state(
                    tx,
                    &approval.run_id,
                    RunState::AwaitingApproval,
                    RunState::Running,
                )?;
            }
            insert_event(
                tx,
                appended,
                &guard.thread_id,
                Some(&approval.run_id),
                &activity_event(&approval)?,
            )?;
            Ok(approval)
        })
    }

    fn remember_rule(
        &self,
        tx: &rusqlite::Transaction<'_>,
        rule: &RememberRule,
        actor: &str,
        stamp: &str,
    ) -> Result<()> {
        // `=` keeps a target such as `rm *` from becoming a wildcard grant.
        let pattern = format!("={}", rule.target);
        insert_audit(
            tx,
            &AuditRecord {
                actor: actor.to_owned(),
                action: "policy.remember".into(),
                target: pattern.clone(),
                decision: Some(PolicyEffect::Allow),
                source: "user".into(),
                thread_id: None,
                run_id: None,
                detail: json!({ "engine": rule.engine }),
            },
        )?;
        tx.execute(
            "INSERT INTO policy_rules (id, effect, kind, pattern, engine, note, created_at)
             VALUES (?1, 'allow', ?2, ?3, ?4, 'Remembered from an approval', ?5)",
            params![new_id(), wire_name(rule.kind)?, pattern, rule.engine, stamp],
        )?;
        Ok(())
    }

    pub fn approval(&self, id: &str) -> Result<Approval> {
        self.reader()
            .query_row("SELECT * FROM approvals WHERE id = ?1", [id], approval_row)
            .optional()?
            .map(|(approval, _)| approval)
            .ok_or_else(|| CoreError::NotFound("approval".into()))
    }

    /// The target an approval was requested for, and the log position of its
    /// request, which is where an external resume continues from.
    pub fn approval_position(&self, id: &str) -> Result<(String, i64)> {
        self.reader()
            .query_row(
                "SELECT target, event_seq FROM approvals WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("approval".into()))
    }

    pub fn list_approvals(&self, state: Option<ApprovalState>) -> Result<Vec<Approval>> {
        let conn = self.reader();
        let state = state.map(wire_name).transpose()?;
        let mut statement = conn.prepare_cached(
            "SELECT * FROM approvals WHERE (?1 IS NULL OR state = ?1)
             ORDER BY created_at DESC LIMIT 500",
        )?;
        let rows = statement.query_map([state], approval_row)?;
        rows.map(|row| Ok(row?.0)).collect()
    }

    /// Every approval recorded on one thread, newest first. Used by recorded-context candidates so a
    /// worker only ever sees decisions from its own thread, bounded to a scan cap.
    pub fn approvals_for_thread(&self, thread_id: &str) -> Result<Vec<Approval>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT * FROM approvals WHERE thread_id = ?1
             ORDER BY created_at DESC, rowid DESC LIMIT 200",
        )?;
        let rows = statement.query_map([thread_id], approval_row)?;
        rows.map(|row| Ok(row?.0)).collect()
    }

    pub fn pending_for_thread(&self, thread_id: &str) -> Result<Vec<Approval>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT * FROM approvals WHERE thread_id = ?1 AND state = 'pending'
             ORDER BY created_at",
        )?;
        let rows = statement.query_map([thread_id], approval_row)?;
        rows.map(|row| Ok(row?.0)).collect()
    }

    /// Expires every waiting device request. Turning the agent-access switch
    /// off drops the requests it made, as it drops its grants.
    pub fn expire_pending_device_requests(&self, actor: &str) -> Result<usize> {
        let ids: Vec<String> = {
            let conn = self.reader();
            let mut statement = conn.prepare_cached(
                "SELECT id FROM approvals WHERE kind = 'device' AND state = 'pending'",
            )?;
            let rows = statement.query_map([], |row| row.get(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut expired = 0;
        for id in ids {
            match self.expire_approval(&id, actor) {
                Ok(_) => expired += 1,
                Err(CoreError::AlreadyDecided(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(expired)
    }

    /// Every device request waiting for a person in one project, or on this
    /// computer, oldest first, for the agent-access state read.
    pub fn pending_device_requests(&self, project_id: Option<&str>) -> Result<Vec<Approval>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT a.* FROM approvals a JOIN threads t ON t.id = a.thread_id
             WHERE a.kind = 'device' AND a.state = 'pending'
               AND (?1 IS NULL OR t.project_id = ?1)
             ORDER BY a.created_at ASC, a.rowid ASC",
        )?;
        let rows = statement.query_map([project_id], approval_row)?;
        rows.map(|row| Ok(row?.0)).collect()
    }

    /// The newest device request waiting for a person in one project, or on
    /// this computer, for the agent-access state read.
    pub fn latest_pending_device_request(
        &self,
        project_id: Option<&str>,
    ) -> Result<Option<Approval>> {
        let conn = self.reader();
        Ok(conn
            .query_row(
                "SELECT a.* FROM approvals a JOIN threads t ON t.id = a.thread_id
                 WHERE a.kind = 'device' AND a.state = 'pending'
                   AND (?1 IS NULL OR t.project_id = ?1)
                 ORDER BY a.created_at DESC, a.rowid DESC LIMIT 1",
                [project_id],
                |row| approval_row(row).map(|(approval, _)| approval),
            )
            .optional()?)
    }
}
