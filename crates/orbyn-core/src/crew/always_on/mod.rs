//! Always-On Crew Observations and Single-Owner Runner Leases (Phase 3).
//!
//! Reuses existing watch infrastructure without adding a competing scheduler:
//! - `ObservationSink` ingestion deduplicates strictly by `(project_id, dedup_key)` so
//!   duplicate or delayed events update `last_seen_at` on one row and never duplicate.
//! - Links affected active `crew_decisions` via deterministic zero-LLM `resolve_for_task`.
//! - Resolves observations on green recovery and marks offline/reader errors as
//!   `unknown_coverage` (never false recovery).
//! - NEVER auto-starts an agent or enqueues a prompt.
//! - Single-owner renewable runner leases prevent duplicate execution across laptop and
//!   remote runner, allowing safe takeover only after `expires_at` or `stuck_deadline_at`.

use std::collections::{BTreeSet, HashSet};

use orbyn_contracts::{
    AcquireRunnerLeaseRequest, AlwaysOnObservation, AlwaysOnObservationStatus, AlwaysOnState,
    RecordObservationRequest, RunnerLease,
};
use serde_json::json;

use crate::app::Core;
use crate::crew::decisions::resolve_for_task;
use crate::crew::guard::find_secret;
use crate::error::{CoreError, Result};
use crate::store::crew_always_on::{AcquireLeaseParams, UpsertObservationParams};
use crate::util::{format_unix, new_id, now, parse_time, unix_now};

#[cfg(test)]
mod tests;

const MAX_KEY_CHARS: usize = 200;
const MAX_REVISION_CHARS: usize = 128;
const MAX_SUMMARY_CHARS: usize = 600;
const MAX_URI_CHARS: usize = 512;
const MAX_PATHS: usize = 64;
const MAX_LEASE_TTL_SECS: u64 = 3_600;
const MAX_STUCK_TIMEOUT_SECS: u64 = 86_400;

/// Deterministic observation ingestion sink that never auto-starts an agent.
pub trait ObservationSink {
    fn record_observation(
        &self,
        project_id: &str,
        req: RecordObservationRequest,
        observed_at: Option<&str>,
    ) -> Result<AlwaysOnObservation>;

    fn resolve_observation(
        &self,
        project_id: &str,
        dedup_key: &str,
        resolved_at: Option<&str>,
    ) -> Result<Option<AlwaysOnObservation>>;

    fn record_offline_error(
        &self,
        project_id: &str,
        req: RecordObservationRequest,
        observed_at: Option<&str>,
    ) -> Result<AlwaysOnObservation>;
}

fn validate_safe_text(text: &str, max_chars: usize, field: &str) -> Result<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Invalid(format!("{field} cannot be empty.")));
    }
    if trimmed.chars().count() > max_chars {
        return Err(CoreError::Invalid(format!(
            "{field} exceeds {max_chars} characters."
        )));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(CoreError::Invalid(format!(
            "{field} contains unsupported control characters."
        )));
    }
    if find_secret(&json!(trimmed)).is_some()
        || !crate::redaction::Redactor::locked()
            .spans(trimmed)
            .is_empty()
    {
        return Err(CoreError::Invalid(format!(
            "{field} cannot contain secrets or credentials."
        )));
    }
    Ok(trimmed.to_owned())
}

fn resolve_timestamp(override_ts: Option<&str>) -> Result<(String, i64)> {
    if let Some(ts) = override_ts {
        let unix = parse_time(ts)
            .ok_or_else(|| CoreError::Invalid("timestamp must be valid RFC 3339.".into()))?;
        Ok((ts.to_owned(), unix))
    } else {
        let unix = unix_now();
        Ok((format_unix(unix), unix))
    }
}

impl Core {
    fn always_on_access(&self, project_id: &str) -> Result<()> {
        self.crew_preview_only()?;
        let owner = self.store.project(project_id)?;
        if !owner.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        Ok(())
    }

    pub fn crew_always_on_state(&self, project_id: &str) -> Result<AlwaysOnState> {
        self.crew_always_on_state_original(project_id)
    }

    /// Original end-to-end always-on state read, kept intact as the independent fallback.
    pub(crate) fn crew_always_on_state_original(&self, project_id: &str) -> Result<AlwaysOnState> {
        self.always_on_access(project_id)?;
        let observations = self.store.list_always_on_observations(project_id)?;
        let runner_leases = self.store.list_runner_leases(project_id)?;
        Ok(AlwaysOnState {
            project_id: project_id.to_owned(),
            observations,
            runner_leases,
        })
    }

    /// Ingests an observation, deduplicating by `(project_id, dedup_key)` and linking
    /// affected active `crew_decisions` with zero LLM calls. Never starts an agent.
    pub fn record_always_on_observation(
        &self,
        project_id: &str,
        req: RecordObservationRequest,
        observed_at: Option<&str>,
    ) -> Result<AlwaysOnObservation> {
        let (event, clean_paths, changed) =
            self.ingest_always_on_observation(project_id, req, observed_at)?;
        // A delayed notification must not invalidate a newer verification.
        if changed {
            self.route_observation(&event, &clean_paths)?;
        }
        Ok(event)
    }

    /// Stores one validated observation and links its decisions without routing it to
    /// maintenance or routines; a batch producer routes its change once for every frame.
    pub(crate) fn ingest_always_on_observation(
        &self,
        project_id: &str,
        req: RecordObservationRequest,
        observed_at: Option<&str>,
    ) -> Result<(AlwaysOnObservation, Vec<String>, bool)> {
        self.always_on_access(project_id)?;
        let redactor = self.display_redactor()?;
        let source_key = validate_safe_text(&req.source_key, MAX_KEY_CHARS, "sourceKey")?;
        let revision = validate_safe_text(&req.revision, MAX_REVISION_CHARS, "revision")?;
        let dedup_key = validate_safe_text(&req.dedup_key, MAX_KEY_CHARS, "dedupKey")?;
        let summary = redactor.dotted(&validate_safe_text(
            &req.summary,
            MAX_SUMMARY_CHARS,
            "summary",
        )?);
        let evidence_uri = match req.evidence_uri {
            Some(uri) => Some(validate_safe_text(&uri, MAX_URI_CHARS, "evidenceUri")?),
            None => None,
        };
        if req.owned_paths.len() > MAX_PATHS {
            return Err(CoreError::Invalid(format!(
                "ownedPaths accepts at most {MAX_PATHS} entries."
            )));
        }
        let mut clean_paths = Vec::with_capacity(req.owned_paths.len());
        for path in req.owned_paths {
            clean_paths.push(validate_safe_text(&path, MAX_URI_CHARS, "ownedPaths")?);
        }

        let decisions = self.store.list_decisions(project_id)?;
        let task_text = format!("{source_key} {summary}");
        let mut seen = HashSet::new();
        let resolution = resolve_for_task(
            &decisions,
            &task_text,
            &clean_paths,
            &[],
            Some(&revision),
            &mut seen,
        );
        let affected_ids: Vec<String> = resolution
            .matches
            .into_iter()
            .map(|m| m.decision_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();

        let (ts, _) = resolve_timestamp(observed_at)?;
        let status = req.status.unwrap_or(AlwaysOnObservationStatus::Open);

        let (event, changed) =
            self.store
                .upsert_always_on_observation(&UpsertObservationParams {
                    project_id,
                    kind: req.kind,
                    source_key: &source_key,
                    revision: &revision,
                    dedup_key: &dedup_key,
                    summary: &summary,
                    affected_decision_ids: &affected_ids,
                    evidence_uri: evidence_uri.as_deref(),
                    status,
                    observed_at: &ts,
                })?;
        Ok((event, clean_paths, changed))
    }

    /// Marks an observation resolved on green recovery. Never starts an agent.
    pub fn resolve_always_on_observation(
        &self,
        project_id: &str,
        dedup_key: &str,
        resolved_at: Option<&str>,
    ) -> Result<Option<AlwaysOnObservation>> {
        self.always_on_access(project_id)?;
        let dedup_key = validate_safe_text(dedup_key, MAX_KEY_CHARS, "dedupKey")?;
        let (ts, _) = resolve_timestamp(resolved_at)?;
        self.store
            .resolve_always_on_observation(project_id, &dedup_key, &ts)
    }

    /// Records an offline or reader error as `unknown_coverage` (never false recovery).
    pub fn record_always_on_offline_error(
        &self,
        project_id: &str,
        mut req: RecordObservationRequest,
        observed_at: Option<&str>,
    ) -> Result<AlwaysOnObservation> {
        req.status = Some(AlwaysOnObservationStatus::UnknownCoverage);
        self.record_always_on_observation(project_id, req, observed_at)
    }

    /// Person-owned dismissal of an always-on observation.
    pub fn crew_dismiss_always_on_observation(
        &self,
        project_id: &str,
        obs_id: &str,
    ) -> Result<AlwaysOnObservation> {
        self.always_on_access(project_id)?;
        let obs_id = validate_safe_text(obs_id, MAX_KEY_CHARS, "observationId")?;
        let ts = now();
        self.store
            .dismiss_always_on_observation(project_id, &obs_id, &ts)
    }

    /// Acquires a single-owner runner lease for `(project_id, job_key)`.
    /// Returns `Ok(None)` if another live host holds a non-expired, non-stuck lease.
    pub fn acquire_runner_lease(
        &self,
        project_id: &str,
        req: AcquireRunnerLeaseRequest,
        now_override: Option<&str>,
    ) -> Result<Option<RunnerLease>> {
        self.always_on_access(project_id)?;
        let job_key = validate_safe_text(&req.job_key, MAX_KEY_CHARS, "jobKey")?;
        let owner_host = validate_safe_text(&req.owner_host, MAX_KEY_CHARS, "ownerHost")?;
        if req.ttl_secs == 0 || req.ttl_secs > MAX_LEASE_TTL_SECS {
            return Err(CoreError::Invalid(format!(
                "ttlSecs must be between 1 and {MAX_LEASE_TTL_SECS}."
            )));
        }
        if req.stuck_timeout_secs < req.ttl_secs || req.stuck_timeout_secs > MAX_STUCK_TIMEOUT_SECS
        {
            return Err(CoreError::Invalid(format!(
                "stuckTimeoutSecs must be between ttlSecs and {MAX_STUCK_TIMEOUT_SECS}."
            )));
        }

        let (acquired_at, now_unix) = resolve_timestamp(now_override)?;
        let expires_at = format_unix(now_unix + req.ttl_secs as i64);
        let stuck_deadline_at = format_unix(now_unix + req.stuck_timeout_secs as i64);
        let lease_token = new_id();

        self.store.acquire_runner_lease(&AcquireLeaseParams {
            project_id,
            job_key: &job_key,
            owner_host: &owner_host,
            lease_token: &lease_token,
            acquired_at: &acquired_at,
            expires_at: &expires_at,
            stuck_deadline_at: &stuck_deadline_at,
        })
    }

    /// Renews a runner lease if the caller holds the matching `lease_token` and the
    /// `stuck_deadline_at` has not yet been reached.
    pub fn renew_runner_lease(
        &self,
        project_id: &str,
        job_key: &str,
        lease_token: &str,
        ttl_secs: u64,
        now_override: Option<&str>,
    ) -> Result<Option<RunnerLease>> {
        self.always_on_access(project_id)?;
        let job_key = validate_safe_text(job_key, MAX_KEY_CHARS, "jobKey")?;
        let lease_token = validate_safe_text(lease_token, MAX_KEY_CHARS, "leaseToken")?;
        if ttl_secs == 0 || ttl_secs > MAX_LEASE_TTL_SECS {
            return Err(CoreError::Invalid(format!(
                "ttlSecs must be between 1 and {MAX_LEASE_TTL_SECS}."
            )));
        }
        let (now_ts, now_unix) = resolve_timestamp(now_override)?;
        let new_expires_at = format_unix(now_unix + ttl_secs as i64);
        self.store
            .renew_runner_lease(project_id, &job_key, &lease_token, &now_ts, &new_expires_at)
    }

    /// Releases a runner lease held by `lease_token`.
    pub fn release_runner_lease(
        &self,
        project_id: &str,
        job_key: &str,
        lease_token: &str,
    ) -> Result<bool> {
        self.always_on_access(project_id)?;
        let job_key = validate_safe_text(job_key, MAX_KEY_CHARS, "jobKey")?;
        let lease_token = validate_safe_text(lease_token, MAX_KEY_CHARS, "leaseToken")?;
        self.store
            .release_runner_lease(project_id, &job_key, &lease_token)
    }
}

impl ObservationSink for Core {
    fn record_observation(
        &self,
        project_id: &str,
        req: RecordObservationRequest,
        observed_at: Option<&str>,
    ) -> Result<AlwaysOnObservation> {
        self.record_always_on_observation(project_id, req, observed_at)
    }

    fn resolve_observation(
        &self,
        project_id: &str,
        dedup_key: &str,
        resolved_at: Option<&str>,
    ) -> Result<Option<AlwaysOnObservation>> {
        self.resolve_always_on_observation(project_id, dedup_key, resolved_at)
    }

    fn record_offline_error(
        &self,
        project_id: &str,
        req: RecordObservationRequest,
        observed_at: Option<&str>,
    ) -> Result<AlwaysOnObservation> {
        self.record_always_on_offline_error(project_id, req, observed_at)
    }
}

impl Core {
    pub(crate) fn matched_watch_decisions(
        decisions: &[orbyn_contracts::CrewDecision],
        paths: &[String],
        head: &str,
    ) -> Vec<String> {
        let mut ids = super::decisions::resolve_for_task(
            decisions,
            "",
            paths,
            &[],
            Some(head),
            &mut Default::default(),
        )
        .matches
        .into_iter()
        .map(|m| m.decision_id)
        .collect::<Vec<_>>();
        ids.sort();
        ids.dedup();
        ids
    }
}
