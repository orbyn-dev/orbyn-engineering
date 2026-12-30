use std::path::Path;

use orbyn_contracts::{
    AutopilotMode, CrewDecisionScopeInput, DecisionScopeKind, DecisionSourceKind,
    FeatureHealthState, FutureStateBinaryCompatibility, PermissionMode, ProfileTier,
    RecordDecisionRequest,
};
use orbyn_crew::futures::simulator::VirtualClock;
use rusqlite::{Connection, OpenFlags, params};
use serde_json::json;
use tokio::sync::watch;

use super::real_crash_helper::{UNCOMMITTED_KEY, spawn_and_kill_wal_crash_helper};
use super::simulator::TempRehearsalDir;
use crate::error::{CoreError, Result};
use crate::store::crew_maintenance::RegisterFeatureParams;
use crate::store::{
    NewProject, ProfileSettings, Store, create_rehearsal_baseline, latest_schema_version,
};
use crate::util::new_id;
use crate::util::primitives::account_merge::{Field, Record, Stamp};
use crate::util::primitives::settings_record::{Staged, ZONE};

const LEGACY_CHOICE_KEY: &str = "rehearsal.profile_choice";
const LEGACY_PREF_KEY: &str = "rehearsal.pref.theme";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RealRehearsalEvidence {
    pub schema_from_version: u32,
    pub schema_to_version: u32,
    pub binary_compatibility_status: FutureStateBinaryCompatibility,
    pub crash_recovery_verified: bool,
    pub aged_record_count: u32,
    pub offline_divergence_detected: bool,
    pub downgrade_refused_before_write: bool,
    pub cancelled: bool,
}

fn evidence(
    from: i64,
    to: i64,
    crash: bool,
    aged: u32,
    offline: bool,
    refused: bool,
) -> RealRehearsalEvidence {
    RealRehearsalEvidence {
        schema_from_version: u32::try_from(from).unwrap_or(0),
        schema_to_version: u32::try_from(to).unwrap_or(0),
        binary_compatibility_status: FutureStateBinaryCompatibility::StoreFixturesOnlyUnverified,
        crash_recovery_verified: crash,
        aged_record_count: aged,
        offline_divergence_detected: offline,
        downgrade_refused_before_write: refused,
        cancelled: false,
    }
}

fn cancelled_evidence() -> RealRehearsalEvidence {
    let mut ev = evidence(0, 0, false, 0, false, false);
    ev.cancelled = true;
    ev
}

fn is_cancelled(cancel: &mut watch::Receiver<bool>) -> bool {
    *cancel.borrow_and_update() || cancel.has_changed().is_err()
}

fn verify_integrity_ok(store: &Store) -> Result<()> {
    let conn = store.reader();
    let mut stmt = conn.prepare("PRAGMA integrity_check")?;
    let rows: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    (rows.as_slice() == ["ok"])
        .then_some(())
        .ok_or_else(|| CoreError::Internal(format!("PRAGMA integrity_check failed: {rows:?}")))
}

fn probe_counts(conn: &Connection) -> Result<(i64, i64, i64, i64)> {
    let q = |sql: &str| conn.query_row(sql, [], |r| r.get(0));
    Ok((
        q("SELECT COALESCE(MAX(version), 0) FROM schema_migrations")?,
        q("SELECT COUNT(*) FROM settings")?,
        q("SELECT COUNT(*) FROM projects")?,
        q("SELECT COUNT(*) FROM crew_decisions")?,
    ))
}

fn verify_downgrade_refused_before_write(db_path: &Path, dir: &TempRehearsalDir) -> Result<bool> {
    let conn = Connection::open(db_path)?;
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    let latest = latest_schema_version();
    drop(conn);
    let probe = dir
        .path()
        .join(format!("downgrade-probe-{}.sqlite3", new_id()));
    std::fs::copy(db_path, &probe)?;
    let newer = latest.saturating_add(1);
    let pc = Connection::open(&probe)?;
    pc.execute(
        "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'newer')",
        [newer],
    )?;
    let before = probe_counts(&pc)?;
    drop(pc);
    let res = Store::open(&probe, "rehearsal-older");
    if !matches!(res, Err(CoreError::DatabaseTooNew { found, supported }) if found == newer && supported == latest)
    {
        return Err(CoreError::Internal(
            "downgrade was not refused before newer schema".into(),
        ));
    }
    let after = probe_counts(&Connection::open_with_flags(
        &probe,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)?;
    let _ = std::fs::remove_file(&probe);
    if before != after {
        return Err(CoreError::Internal(
            "downgrade probe mutated rows before refusal".into(),
        ));
    }
    Ok(true)
}

fn record_dec(
    store: &Store,
    pid: &str,
    key: String,
    title: String,
    summary: String,
    src: DecisionSourceKind,
    rev: &str,
) -> Result<String> {
    let req = RecordDecisionRequest {
        domain: "persistence".into(),
        setting_key: Some(key.clone()),
        title,
        rule_summary: summary,
        choice_kind: "policy".into(),
        rationale: None,
        assumptions: None,
        invalidation_conditions: None,
        source_kind: Some(src),
        source_ref_id: None,
        origin_revision: Some(rev.into()),
        scopes: Some(vec![CrewDecisionScopeInput {
            scope_kind: DecisionScopeKind::SettingKey,
            scope_value: key,
        }]),
    };
    Ok(store.record_decision(pid, &req, "rehearsal")?.id)
}

fn upsert_feat(
    store: &Store,
    id: &str,
    pid: &str,
    key: &str,
    decs: &[String],
    rev: &str,
    ts: &str,
) -> Result<()> {
    store.upsert_crew_feature_health(RegisterFeatureParams {
        id,
        project_id: pid,
        feature_key: key,
        title: key,
        health_state: FeatureHealthState::Verified,
        bound_decision_ids: decs,
        bound_check_ids: &[],
        bound_paths: &["crates/orbyn-store/src/lib.rs".into()],
        bound_design_frames: &[],
        verified_revision: Some(rev),
        watcher_enabled: true,
        evidence_uri: None,
        now_ts: ts,
    })?;
    Ok(())
}

fn seed_older_schema_rows(db_path: &Path, dir_path: &str, legacy_choice: &str) -> Result<()> {
    let mut conn = Connection::open(db_path)?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    let tx = conn.transaction()?;
    let ts = "2026-01-15T12:00:00Z";
    tx.execute(
        "INSERT INTO projects (id, name, path, trusted, is_git, created_at, managed, scratch)
         VALUES ('proj-legacy', 'legacy', ?1, 1, 0, ?2, 0, 1)",
        params![dir_path, ts],
    )?;
    tx.execute(
        "INSERT INTO profiles (id, name, name_key, description, model_tier, permission_mode, autopilot_mode, revision, created_at, updated_at)
         VALUES ('prof-legacy', 'legacy-prof', 'legacy-prof', ?1, 'builder', 'supervised', 'off', 1, ?2, ?2)",
        params![legacy_choice, ts],
    )?;
    tx.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2), (?3, 'dark')",
        params![LEGACY_CHOICE_KEY, legacy_choice, LEGACY_PREF_KEY],
    )?;
    tx.execute_batch(&format!(
        "INSERT INTO crew_decisions (id, project_id, domain, setting_key, title, current_version_id, created_at, updated_at)
           VALUES ('dec-legacy', 'proj-legacy', 'persistence', '{LEGACY_PREF_KEY}', 'Legacy rule', 'ver-legacy-1', '{ts}', '{ts}');
         INSERT INTO crew_decision_versions (id, decision_id, project_id, version_num, rule_summary, choice_kind, rationale, assumptions_json, invalidation_conditions_json, lifecycle_state, source_kind, origin_revision, approved_by, created_at)
           VALUES ('ver-legacy-1', 'dec-legacy', 'proj-legacy', 1, 'Preserve preferences', 'policy', 'baseline', '[]', '[]', 'applicable', 'person_direct', 'rev-legacy', 'person', '{ts}');
         INSERT INTO crew_decision_scopes (id, decision_version_id, project_id, scope_kind, scope_value, created_at)
           VALUES ('scope-legacy-1', 'ver-legacy-1', 'proj-legacy', 'setting_key', '{LEGACY_PREF_KEY}', '{ts}');
         INSERT INTO crew_decision_evidence (id, decision_version_id, project_id, check_id, check_kind, tested_revision, config_digest, result, recorded_at)
           VALUES ('ev-legacy-1', 'ver-legacy-1', 'proj-legacy', 'chk-1', 'project_test', 'rev-legacy', 'digest-1', 'pass', '{ts}');
         INSERT INTO crew_feature_health (id, project_id, feature_key, title, health_state, bound_decision_ids_json, bound_check_ids_json, bound_paths_json, bound_design_frames_json, verified_revision, last_checked_at, watcher_enabled, created_at, updated_at)
           VALUES ('feat-legacy', 'proj-legacy', 'legacy-feature', 'Legacy Feature', 'verified', '[\"dec-legacy\"]', '[\"chk-1\"]', '[\"crates/orbyn-store/src/lib.rs\"]', '[]', 'rev-legacy', '{ts}', 1, '{ts}', '{ts}');"
    ))?;
    tx.commit()?;
    Ok(())
}

fn verify_seeded_and_post_upgrade(
    store: &Store,
    legacy_choice: &str,
    post_upgrade: bool,
) -> Result<()> {
    if !store.project("proj-legacy")?.trusted
        || store.setting(LEGACY_CHOICE_KEY)?.as_deref() != Some(legacy_choice)
        || store.setting(LEGACY_PREF_KEY)?.as_deref() != Some("dark")
        || store.execution_profile("prof-legacy")?.settings.description != legacy_choice
    {
        return Err(CoreError::Internal(
            "seeded legacy rows lost or corrupted".into(),
        ));
    }
    let expected = if post_upgrade { 2 } else { 1 };
    if store.list_decisions("proj-legacy")?.len() != expected
        || store.list_crew_feature_health("proj-legacy")?.len() != expected
    {
        return Err(CoreError::Internal(
            "decisions or feature health count mismatch".into(),
        ));
    }
    if post_upgrade
        && (store.setting("rehearsal.post_upgrade")?.as_deref() != Some("post-upgrade-ok")
            || store.setting(UNCOMMITTED_KEY)?.is_some()
            || store.setting(&format!("{UNCOMMITTED_KEY}_0"))?.is_some())
    {
        return Err(CoreError::Internal(
            "post-upgrade missing or uncommitted WAL leaked".into(),
        ));
    }
    Ok(())
}

pub(super) fn execute_real_schema_upgrade_crash(
    seed: u64,
    cancel: &mut watch::Receiver<bool>,
) -> Result<RealRehearsalEvidence> {
    let dir = TempRehearsalDir::new()?;
    let db_path = dir.path().join("rehearsal-upgrade.sqlite3");
    let latest = latest_schema_version();
    let applied = create_rehearsal_baseline(&db_path, (latest - 6).max(153))?;
    let legacy_choice = format!("legacy-choice-{}", seed % 10_000);
    seed_older_schema_rows(&db_path, &dir.path().to_string_lossy(), &legacy_choice)?;
    if is_cancelled(cancel) {
        return Ok(cancelled_evidence());
    }
    let (from, to) = (applied, latest);
    let store = Store::open(&db_path, "rehearsal-upgrade")?;
    if !matches!(store.upgrade(), Some(ref u) if u.from == from && u.to == to) {
        return Err(CoreError::Internal("expected Store::open upgrade".into()));
    }
    verify_seeded_and_post_upgrade(&store, &legacy_choice, false)?;
    store.set_setting("rehearsal.post_upgrade", "post-upgrade-ok")?;
    store.create_execution_profile(&ProfileSettings {
        name: "post-upgrade-prof".into(),
        description: "post-upgrade".into(),
        engine: None,
        model_tier: ProfileTier::Builder,
        permission_mode: PermissionMode::Supervised,
        autopilot_mode: AutopilotMode::Off,
    })?;
    let dec_id = record_dec(
        &store,
        "proj-legacy",
        "rehearsal.post_upgrade".into(),
        "Post-upgrade".into(),
        "Survives crash".into(),
        DecisionSourceKind::PersonDirect,
        "rev-post",
    )?;
    upsert_feat(
        &store,
        "feat-post-upgrade",
        "proj-legacy",
        "post-upgrade-feature",
        &[dec_id],
        "rev-post",
        "2026-02-01T00:00:00Z",
    )?;
    drop(store);
    if is_cancelled(cancel) {
        return Ok(cancelled_evidence());
    }
    spawn_and_kill_wal_crash_helper(&db_path)?;
    let recovered = Store::open(&db_path, "rehearsal-recovery")?;
    verify_integrity_ok(&recovered)?;
    verify_seeded_and_post_upgrade(&recovered, &legacy_choice, true)?;
    recovered.set_setting("rehearsal.post_crash", "recovered-ok")?;
    if recovered.setting("rehearsal.post_crash")?.as_deref() != Some("recovered-ok") {
        return Err(CoreError::Internal("post-crash write failed".into()));
    }
    drop(recovered);
    Ok(evidence(
        from,
        to,
        true,
        0,
        false,
        verify_downgrade_refused_before_write(&db_path, &dir)?,
    ))
}

pub(super) fn execute_long_lived_aged_state(
    seed: u64,
    cancel: &mut watch::Receiver<bool>,
) -> Result<RealRehearsalEvidence> {
    let dir = TempRehearsalDir::new()?;
    let db_path = dir.path().join("rehearsal-aged.sqlite3");
    let latest = latest_schema_version();
    let store = Store::open(&db_path, "rehearsal-aged")?;
    let project = store.add_project(NewProject {
        path: &dir.path().to_string_lossy(),
        name: "aged-state",
        is_git: false,
        managed: false,
        scratch: true,
    })?;
    store.trust_project(&project.id, "rehearsal")?;
    let mut clock = VirtualClock::default();
    for epoch in 0..12u32 {
        if is_cancelled(cancel) {
            return Ok(cancelled_evidence());
        }
        let clock_ms = clock.advance_ms(15 * 24 * 60 * 60 * 1_000);
        let stamp = format!("2026-{:02}-15T00:00:00Z", (epoch % 12) + 1);
        let rev = format!("rev-month-{epoch}");
        for d in 0..9u32 {
            let idx = epoch * 9 + d;
            record_dec(
                &store,
                &project.id,
                format!("rehearsal.aged.dec.{idx}"),
                format!("Aged {idx}"),
                format!("Rule {idx} seed {seed} @ {clock_ms}ms"),
                DecisionSourceKind::FuturesExperiment,
                &rev,
            )?;
        }
        for s in 0..10u32 {
            store.set_setting(
                &format!("rehearsal.aged.pref.{}", epoch * 10 + s),
                &format!("val-{seed}-{clock_ms}"),
            )?;
        }
        for f in 0..5u32 {
            let idx = epoch * 5 + f;
            upsert_feat(
                &store,
                &format!("feat-aged-{idx}"),
                &project.id,
                &format!("aged-feature-{idx}"),
                &[],
                &rev,
                &stamp,
            )?;
        }
    }
    verify_integrity_ok(&store)?;
    let dec = u32::try_from(store.list_decisions(&project.id)?.len()).unwrap_or(0);
    let feat = u32::try_from(store.list_crew_feature_health(&project.id)?.len()).unwrap_or(0);
    let pref: u32 = store.reader().query_row(
        "SELECT COUNT(*) FROM settings WHERE key LIKE 'rehearsal.aged.pref.%'",
        [],
        |r| r.get(0),
    )?;
    drop(store);
    let refused = verify_downgrade_refused_before_write(&db_path, &dir)?;
    Ok(evidence(
        latest,
        latest,
        false,
        dec + feat + pref,
        false,
        refused,
    ))
}

pub(super) fn execute_offline_reconnect(
    seed: u64,
    cancel: &mut watch::Receiver<bool>,
) -> Result<RealRehearsalEvidence> {
    if is_cancelled(cancel) {
        return Ok(cancelled_evidence());
    }
    let dir = TempRehearsalDir::new()?;
    let db_path = dir.path().join("rehearsal-offline.sqlite3");
    let latest = latest_schema_version();
    let store = Store::open(&db_path, "rehearsal-offline")?;
    let staged = |v: serde_json::Value| {
        [Staged::Field {
            name: "default_theme".into(),
            value: v,
        }]
    };
    store.account_enable(ZONE, &staged(json!("system")), true, Some("device-local"))?;
    store.account_pushed(ZONE, &store.account_record(ZONE)?, 1)?;
    store.account_stage(ZONE, &staged(json!(format!("offline-edit-{seed}"))))?;
    let mut remote = Record::new();
    remote.insert(
        "default_theme".into(),
        Field {
            value: json!(format!("remote-edit-{seed}")),
            stamp: Stamp {
                wall_ms: crate::util::unix_now_ms().saturating_add(1_000),
                counter: 1,
                device: "device-remote".into(),
            },
        },
    );
    let merge = store.account_merge(ZONE, &remote, 2)?;
    if merge.conflicts == 0 || store.account_conflicts(ZONE)?.is_empty() {
        return Err(CoreError::Internal(
            "expected offline reconnect merge conflict".into(),
        ));
    }
    verify_integrity_ok(&store)?;
    drop(store);
    let refused = verify_downgrade_refused_before_write(&db_path, &dir)?;
    Ok(evidence(latest, latest, false, 0, true, refused))
}
