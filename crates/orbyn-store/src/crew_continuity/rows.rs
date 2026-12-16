use super::*;

pub(super) fn check_trusted(tx: &Transaction<'_>, project_id: &str) -> Result<()> {
    let owner = tx
        .query_row(
            "SELECT * FROM projects WHERE id = ?1",
            [project_id],
            project_row,
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("project".into()))?;
    ensure_live(tx, &owner)?;
    if !owner.trusted {
        return Err(CoreError::FolderUntrusted);
    }
    Ok(())
}

pub(super) fn check_trusted_conn(conn: &Connection, project_id: &str) -> Result<()> {
    let owner = conn
        .query_row(
            "SELECT * FROM projects WHERE id = ?1",
            [project_id],
            project_row,
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("project".into()))?;
    ensure_live(conn, &owner)?;
    if !owner.trusted {
        return Err(CoreError::FolderUntrusted);
    }
    Ok(())
}

pub(super) fn audit(
    tx: &Transaction<'_>,
    project_id: &str,
    action: &str,
    actor: &str,
    thread_id: Option<String>,
    run_id: Option<String>,
    detail: serde_json::Value,
) -> Result<()> {
    insert_audit(
        tx,
        &AuditRecord {
            actor: actor.to_owned(),
            action: format!("crew.continuity.{action}"),
            target: project_id.to_owned(),
            decision: None,
            source: "crew".into(),
            thread_id,
            run_id,
            detail,
        },
    )?;
    Ok(())
}

pub(super) fn decode_string_vec(raw: &str, field: &str) -> Result<Vec<String>> {
    serde_json::from_str(raw)
        .map_err(|error| CoreError::Internal(format!("invalid {field} json: {error}")))
}

pub(super) fn checkpoint_from_row(row: &rusqlite::Row<'_>) -> Result<CrewWorkerCheckpoint> {
    let id: String = row.get(0)?;
    let project_id: String = row.get(1)?;
    let run_id: String = row.get(2)?;
    let bot_id: String = row.get(3)?;
    let thread_id: Option<String> = row.get(4)?;
    let objective: String = row.get(5)?;
    let completed_steps_json: String = row.get(6)?;
    let changed_files_json: String = row.get(7)?;
    let assumptions_json: String = row.get(8)?;
    let remaining_tasks_json: String = row.get(9)?;
    let verified_evidence_json: String = row.get(10)?;
    let checkpoint_ref: Option<String> = row.get(11)?;
    let replay_safety_raw: String = row.get(12)?;
    let interruption_reason: Option<String> = row.get(13)?;
    let status_raw: String = row.get(14)?;
    let created_at: String = row.get(15)?;
    let updated_at: String = row.get(16)?;

    let replay_safety = ReplaySafetyClass::parse_str(&replay_safety_raw).ok_or_else(|| {
        CoreError::Internal(format!("invalid replay_safety: {replay_safety_raw}"))
    })?;
    let status = CheckpointStatus::parse_str(&status_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid checkpoint status: {status_raw}")))?;

    Ok(CrewWorkerCheckpoint {
        id,
        project_id,
        run_id,
        bot_id,
        thread_id,
        objective,
        completed_steps: decode_string_vec(&completed_steps_json, "completed_steps")?,
        changed_files: decode_string_vec(&changed_files_json, "changed_files")?,
        assumptions: decode_string_vec(&assumptions_json, "assumptions")?,
        remaining_tasks: decode_string_vec(&remaining_tasks_json, "remaining_tasks")?,
        verified_evidence: decode_string_vec(&verified_evidence_json, "verified_evidence")?,
        checkpoint_ref,
        replay_safety,
        interruption_reason,
        status,
        created_at,
        updated_at,
    })
}

pub(super) fn hold_from_row(row: &rusqlite::Row<'_>) -> Result<CrewProviderHold> {
    let id: String = row.get(0)?;
    let project_id: String = row.get(1)?;
    let provider: String = row.get(2)?;
    let model: String = row.get(3)?;
    let reason_raw: String = row.get(4)?;
    let held_until: String = row.get(5)?;
    let created_at: String = row.get(6)?;
    let cleared_at: Option<String> = row.get(7)?;
    let reason = ProviderHoldReason::parse_str(&reason_raw).ok_or_else(|| {
        CoreError::Internal(format!("invalid provider hold reason: {reason_raw}"))
    })?;
    Ok(CrewProviderHold {
        id,
        project_id,
        provider,
        model,
        reason,
        held_until,
        created_at,
        cleared_at,
    })
}

pub(super) fn policy_from_row(row: &rusqlite::Row<'_>) -> Result<CrewFallbackPolicy> {
    let project_id: String = row.get(0)?;
    let bot_id: String = row.get(1)?;
    let mode_raw: String = row.get(2)?;
    let ordered_targets_json: String = row.get(3)?;
    let require_capability_parity_int: i64 = row.get(4)?;
    let updated_by: String = row.get(5)?;
    let updated_at: String = row.get(6)?;

    let mode = FallbackPolicyMode::parse_str(&mode_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid fallback policy mode: {mode_raw}")))?;
    let ordered_targets: Vec<FallbackTarget> = serde_json::from_str(&ordered_targets_json)
        .map_err(|error| CoreError::Internal(format!("invalid ordered_targets json: {error}")))?;

    Ok(CrewFallbackPolicy {
        project_id,
        bot_id,
        mode,
        ordered_targets,
        require_capability_parity: require_capability_parity_int != 0,
        updated_by,
        updated_at,
    })
}

pub(super) fn load_checkpoint(
    conn: &Connection,
    project_id: &str,
    checkpoint_id: &str,
) -> Result<CrewWorkerCheckpoint> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, run_id, bot_id, thread_id, objective,
                completed_steps_json, changed_files_json, assumptions_json,
                remaining_tasks_json, verified_evidence_json, checkpoint_ref,
                replay_safety, interruption_reason, status, created_at, updated_at
         FROM crew_worker_checkpoints
         WHERE project_id = ?1 AND id = ?2",
    )?;
    let mut rows = stmt.query(params![project_id, checkpoint_id])?;
    let Some(row) = rows.next()? else {
        return Err(CoreError::NotFound("checkpoint".into()));
    };
    checkpoint_from_row(row)
}
