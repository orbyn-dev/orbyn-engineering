use super::*;

pub(super) fn record_one(
    tx: &Transaction<'_>,
    p: &RecordCandidateEvaluationParams<'_>,
) -> Result<CrewRealityRun> {
    check_trusted_conn(tx, p.project_id)?;
    let metrics_json = serde_json::to_string(p.metrics)?;

    let run = load_run(tx, p.project_id, p.run_id)?;
    if is_terminal_run(run.status) {
        return Err(CoreError::Invalid(format!(
            "cannot evaluate a finalized or cancelled reality run (status={})",
            run.status.as_str()
        )));
    }
    if run.base_revision != p.base_revision || run.fixture_digest != p.fixture_digest {
        return Err(CoreError::Invalid(
            "candidate evaluation must match the run's frozen baseRevision and fixtureDigest"
                .into(),
        ));
    }
    if run
        .candidates
        .iter()
        .any(|c| c.id == p.candidate_id && c.status.is_terminal())
    {
        return Err(CoreError::Stale("Candidate already evaluated.".into()));
    }
    if !run.candidates.iter().any(|c| c.id == p.candidate_id) {
        return Err(CoreError::NotFound("reality_candidate".into()));
    }

    audit(
        tx,
        p.project_id,
        "candidate_evaluated",
        p.actor,
        json!({
            "run_id": p.run_id,
            "candidate_id": p.candidate_id,
            "initiated_by": run.created_by,
            "evidence_uri": p.evidence_uri,
            "commit": p.measured_commit,
            "tree": p.measured_tree,
            "gate_digest": p.gate_digest,
            "status": p.status.as_str(),
            "functional_passed": p.functional_passed,
            "existing_tests_passed": p.existing_tests_passed,
            "migration_compatible": p.migration_compatible,
            "offline_compatible": p.offline_compatible,
            "accessibility_passed": p.accessibility_passed,
            "security_passed": p.security_passed,
        }),
    )?;

    tx.execute(
        "UPDATE crew_reality_candidates
         SET status = ?1,
             functional_passed = ?2,
             existing_tests_passed = ?3,
             latency_p95_ms = ?4,
             memory_peak_mb = ?5,
             migration_compatible = ?6,
             offline_compatible = ?7,
             accessibility_passed = ?8,
             security_passed = ?9,
             evidence_uri = ?10,
             metrics_json = ?11,
             offline_compatible_measured = ?12,
             accessibility_passed_measured = ?13,
             updated_at = ?14
         WHERE id = ?15 AND run_id = ?16 AND project_id = ?17",
        params![
            p.status.as_str(),
            i64::from(p.functional_passed),
            i64::from(p.existing_tests_passed),
            p.latency_p95_ms.map(i64::from),
            p.memory_peak_mb.map(i64::from),
            i64::from(p.migration_compatible),
            i64::from(p.offline_compatible.unwrap_or(false)),
            i64::from(p.accessibility_passed.unwrap_or(false)),
            i64::from(p.security_passed),
            p.evidence_uri,
            metrics_json,
            i64::from(p.offline_compatible.is_some()),
            i64::from(p.accessibility_passed.is_some()),
            p.now_ts,
            p.candidate_id,
            p.run_id,
            p.project_id,
        ],
    )?;

    let next_run_status = if run.status == RealityRunStatus::Proposed {
        RealityRunStatus::Running.as_str()
    } else {
        run.status.as_str()
    };
    tx.execute(
        "UPDATE crew_reality_runs
         SET status = ?1, updated_at = ?2
         WHERE id = ?3 AND project_id = ?4",
        params![next_run_status, p.now_ts, p.run_id, p.project_id],
    )?;

    let updated = load_run(tx, p.project_id, p.run_id)?;
    if updated.candidates.iter().all(|c| c.status.is_terminal()) {
        return persist_comparison(tx, p.project_id, p.run_id, p.actor, p.now_ts, &updated);
    }
    Ok(updated)
}
