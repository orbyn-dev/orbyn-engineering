//! Autonomous Engineering Maintenance & Continuous Verification (Phase 7).
//!
//! Lifecycle: `Verified -> AtRisk -> Invalidated -> Restored`.
//! Hard invariants:
//! - Never treats model confidence as proof of correctness: passing revalidation requires
//!   deterministic `evidence_uri`.
//! - Prevents infinite repair loops by capping repair proposals at `MAX_REPAIR_ATTEMPTS_PER_REV = 2`
//!   per revision, always requiring independent review.
//! - Disabling a feature's watcher preserves all health state and verification evidence.

use std::collections::HashSet;

use orbyn_contracts::{
    CrewFeatureHealth, CrewMaintenanceState, FeatureHealthState, RegisterFeatureHealthRequest,
    RepairProposalDecision,
};

use crate::app::Core;
use crate::crew::decisions::validate_safe_text;
use crate::error::{CoreError, Result};
use crate::store::crew_maintenance::{
    FeatureRepairProposal, NewFeatureRepairProposal, RegisterFeatureParams, RevalidateFeatureParams,
};
use crate::util::now;

mod autonomous;
mod autonomous_helpers;
#[cfg(test)]
mod autonomous_pilot_support;
#[cfg(test)]
mod autonomous_pilot_tests;
mod continuous;
mod hooks;
#[cfg(test)]
mod production_automation_tests;
#[cfg(test)]
mod six_workflows_support;
#[cfg(test)]
mod six_workflows_tests;
mod verification;
mod workflows_bridge;

pub use autonomous::MaintenanceContextOverrides;
pub use workflows_bridge::is_revision_evidence_current;

#[cfg(test)]
mod tests;

/// Maximum bounded repair proposals permitted per revision to prevent infinite repair loops.
pub const MAX_REPAIR_ATTEMPTS_PER_REV: u32 = 2;

const MAX_KEY_CHARS: usize = 160;
const MAX_TITLE_CHARS: usize = 200;
const MAX_REVISION_CHARS: usize = 128;
const MAX_URI_CHARS: usize = 512;
const MAX_BOUND_ITEMS: usize = 64;

fn validate_list(items: &[String], max_chars: usize, field: &str) -> Result<Vec<String>> {
    if items.len() > MAX_BOUND_ITEMS {
        return Err(CoreError::Invalid(format!(
            "{field} exceeds {MAX_BOUND_ITEMS} entries."
        )));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let clean = validate_safe_text(item, max_chars, false, field)?;
        if seen.insert(clean.clone()) {
            out.push(clean);
        }
    }
    Ok(out)
}

fn path_matches(bound_path: &str, changed_path: &str) -> bool {
    let bound = bound_path.trim_end_matches('/');
    let changed = changed_path.trim_end_matches('/');
    if bound.is_empty() || changed.is_empty() {
        return false;
    }
    changed == bound
        || changed
            .strip_prefix(bound)
            .is_some_and(|rest| rest.starts_with('/'))
        || bound
            .strip_prefix(changed)
            .is_some_and(|rest| rest.starts_with('/'))
}

impl Core {
    fn maintenance_access(&self, project_id: &str) -> Result<()> {
        self.crew_preview_only()?;
        let owner = self.store.project(project_id)?;
        if !owner.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        Ok(())
    }

    pub fn crew_maintenance_state(&self, project_id: &str) -> Result<CrewMaintenanceState> {
        self.maintenance_access(project_id)?;
        let features = self.store.list_crew_feature_health(project_id)?;
        let policy = self.store.get_maintenance_policy(project_id)?;
        let jobs = self.store.list_maintenance_jobs(project_id)?;
        Ok(CrewMaintenanceState {
            project_id: project_id.to_owned(),
            features,
            policy,
            jobs,
        })
    }

    /// A person can register a watcher, but only a code-decided checks gate
    /// may assert that a particular revision passed.
    pub fn register_feature_watcher(
        &self,
        project_id: &str,
        req: RegisterFeatureHealthRequest,
    ) -> Result<CrewFeatureHealth> {
        self.maintenance_access(project_id)?;
        if req.verified_revision.is_some() || req.evidence_uri.is_some() {
            return Err(CoreError::Invalid(
                "Register the watcher without evidence. Crew records the checked revision after verification.".into(),
            ));
        }
        self.register_feature_health(project_id, req)
    }

    pub(super) fn register_feature_health(
        &self,
        project_id: &str,
        req: RegisterFeatureHealthRequest,
    ) -> Result<CrewFeatureHealth> {
        self.maintenance_access(project_id)?;
        let feature_key =
            validate_safe_text(&req.feature_key, MAX_KEY_CHARS, false, "feature_key")?;
        let title = validate_safe_text(&req.title, MAX_TITLE_CHARS, false, "title")?;
        let bound_decision_ids =
            validate_list(&req.bound_decision_ids, MAX_KEY_CHARS, "bound_decision_ids")?;
        let bound_check_ids =
            validate_list(&req.bound_check_ids, MAX_KEY_CHARS, "bound_check_ids")?;
        let bound_paths = validate_list(&req.bound_paths, MAX_URI_CHARS, "bound_paths")?;
        let bound_design_frames = validate_list(
            &req.bound_design_frames,
            MAX_KEY_CHARS,
            "bound_design_frames",
        )?;
        let verified_revision = match req.verified_revision.as_deref() {
            Some(rev) if !rev.trim().is_empty() => Some(validate_safe_text(
                rev,
                MAX_REVISION_CHARS,
                false,
                "verified_revision",
            )?),
            _ => None,
        };
        let evidence_uri = match req.evidence_uri.as_deref() {
            Some(uri) if !uri.trim().is_empty() => Some(validate_safe_text(
                uri,
                MAX_URI_CHARS,
                false,
                "evidence_uri",
            )?),
            _ => None,
        };

        // Never mark a feature Verified without deterministic evidence_uri.
        if verified_revision.is_some() && evidence_uri.is_none() {
            return Err(CoreError::Invalid(
                "verified feature requires evidence_uri; model confidence is not proof.".into(),
            ));
        }
        let health_state = if verified_revision.is_some() {
            FeatureHealthState::Verified
        } else {
            FeatureHealthState::AtRisk
        };
        let watcher_enabled = req.watcher_enabled.unwrap_or(true);
        let id = crate::util::new_id();
        let ts = now();

        self.store
            .upsert_crew_feature_health(RegisterFeatureParams {
                id: &id,
                project_id,
                feature_key: &feature_key,
                title: &title,
                health_state,
                bound_decision_ids: &bound_decision_ids,
                bound_check_ids: &bound_check_ids,
                bound_paths: &bound_paths,
                bound_design_frames: &bound_design_frames,
                verified_revision: verified_revision.as_deref(),
                watcher_enabled,
                evidence_uri: evidence_uri.as_deref(),
                now_ts: &ts,
            })
    }

    /// Selectively transitions ONLY affected `Verified`/`Restored` features whose
    /// `watcher_enabled == true` into `AtRisk`. Unaffected features and features with
    /// disabled watchers are left untouched.
    pub fn mark_features_at_risk_for_change(
        &self,
        project_id: &str,
        changed_paths: &[String],
        changed_frames: &[String],
        changed_decision_ids: &[String],
    ) -> Result<Vec<CrewFeatureHealth>> {
        self.maintenance_access(project_id)?;
        let features = self.store.list_crew_feature_health(project_id)?;
        let frame_set: HashSet<&str> = changed_frames.iter().map(String::as_str).collect();
        let decision_set: HashSet<&str> = changed_decision_ids.iter().map(String::as_str).collect();

        let ts = now();
        let mut affected = Vec::new();
        for feature in features {
            if !feature.watcher_enabled {
                continue;
            }
            if !matches!(
                feature.health_state,
                FeatureHealthState::Verified | FeatureHealthState::Restored
            ) {
                continue;
            }

            let path_hit = feature
                .bound_paths
                .iter()
                .any(|bp| changed_paths.iter().any(|cp| path_matches(bp, cp)));
            let frame_hit = feature
                .bound_design_frames
                .iter()
                .any(|f| frame_set.contains(f.as_str()));
            let decision_hit = feature
                .bound_decision_ids
                .iter()
                .any(|d| decision_set.contains(d.as_str()));

            if let Some(reason) = match (path_hit, frame_hit, decision_hit) {
                (true, _, _) => Some("bound_path_changed"),
                (_, true, _) => Some("bound_design_frame_changed"),
                (_, _, true) => Some("bound_decision_changed"),
                (false, false, false) => None,
            } {
                let updated =
                    self.store
                        .mark_crew_feature_at_risk(project_id, &feature.id, reason, &ts)?;
                affected.push(updated);
            }
        }
        self.hook_features_marked_at_risk(project_id, changed_paths, &affected);
        Ok(affected)
    }

    /// Records the deterministic outcome of a feature revalidation check.
    /// - `passed == false` transitions the feature to `Invalidated`.
    /// - `passed == true` requires non-empty `evidence_uri` (model confidence is never proof)
    ///   and transitions the feature to `Restored` for `revision`, resetting repair attempts.
    pub(super) fn record_feature_revalidation(
        &self,
        project_id: &str,
        feature_id: &str,
        revision: &str,
        passed: bool,
        evidence_uri: Option<&str>,
    ) -> Result<CrewFeatureHealth> {
        self.maintenance_access(project_id)?;
        let rev = validate_safe_text(revision, MAX_REVISION_CHARS, false, "revision")?;
        let clean_uri = match evidence_uri {
            Some(uri) if !uri.trim().is_empty() => Some(validate_safe_text(
                uri,
                MAX_URI_CHARS,
                false,
                "evidence_uri",
            )?),
            _ => None,
        };
        if passed && clean_uri.is_none() {
            return Err(CoreError::Invalid(
                "passing revalidation requires verification evidence_uri; model confidence is not proof."
                    .into(),
            ));
        }

        let ts = now();
        let updated = self
            .store
            .record_crew_feature_revalidation(RevalidateFeatureParams {
                project_id,
                feature_id,
                revision: &rev,
                passed,
                evidence_uri: clean_uri.as_deref(),
                checked_at: &ts,
            })?;
        self.hook_feature_revalidation(project_id, &updated, &rev, passed);
        Ok(updated)
    }

    /// Requests authorization for a bounded repair proposal on an `Invalidated`/`AtRisk` feature.
    /// Caps attempts at `MAX_REPAIR_ATTEMPTS_PER_REV = 2` per revision and always requires
    /// independent review before restoration.
    pub fn request_bounded_repair(
        &self,
        project_id: &str,
        feature_id: &str,
        revision: &str,
    ) -> Result<RepairProposalDecision> {
        self.maintenance_access(project_id)?;
        let rev = validate_safe_text(revision, MAX_REVISION_CHARS, false, "revision")?;
        let feature = self.store.get_crew_feature_health(project_id, feature_id)?;

        if !feature.watcher_enabled {
            return Ok(RepairProposalDecision {
                allowed: false,
                attempts_for_revision: feature.repair_attempts_for_rev,
                max_attempts: MAX_REPAIR_ATTEMPTS_PER_REV,
                requires_independent_review: true,
                reason: "feature watcher is disabled.".into(),
                proposal_id: None,
            });
        }
        if !matches!(
            feature.health_state,
            FeatureHealthState::AtRisk | FeatureHealthState::Invalidated
        ) {
            return Ok(RepairProposalDecision {
                allowed: false,
                attempts_for_revision: feature.repair_attempts_for_rev,
                max_attempts: MAX_REPAIR_ATTEMPTS_PER_REV,
                requires_independent_review: true,
                reason: "feature is already verified or restored.".into(),
                proposal_id: None,
            });
        }

        let ts = now();
        let proposal_id = crate::util::new_id();
        let reason =
            "bounded repair proposal authorized; independent review required before restoration.";
        let (allowed, attempts, created) = self.store.propose_crew_feature_repair(
            project_id,
            feature_id,
            &rev,
            MAX_REPAIR_ATTEMPTS_PER_REV,
            &ts,
            &NewFeatureRepairProposal {
                id: &proposal_id,
                project_id,
                feature_id,
                feature_key: &feature.feature_key,
                title: &feature.title,
                revision: &rev,
                reason,
                now_ts: &ts,
            },
        )?;
        let reason = if allowed {
            reason.to_owned()
        } else {
            format!(
                "repair attempt limit ({MAX_REPAIR_ATTEMPTS_PER_REV}) reached for revision {rev}; escalate to human owner."
            )
        };
        Ok(RepairProposalDecision {
            allowed,
            attempts_for_revision: attempts,
            max_attempts: MAX_REPAIR_ATTEMPTS_PER_REV,
            requires_independent_review: true,
            reason,
            proposal_id: created,
        })
    }

    /// Person route helper: asks for a bounded repair using the supplied revision or the
    /// feature's last verified revision.
    pub fn request_bounded_repair_for_feature(
        &self,
        project_id: &str,
        feature_id: &str,
        revision: Option<&str>,
    ) -> Result<RepairProposalDecision> {
        let feature = self.store.get_crew_feature_health(project_id, feature_id)?;
        let fallback = feature
            .verified_revision
            .clone()
            .unwrap_or_else(|| "unverified".to_owned());
        let revision = revision
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(&fallback);
        self.request_bounded_repair(project_id, feature_id, revision)
    }

    /// Open bounded repair proposals for the project; the Needs you Inbox reads the same rows.
    pub fn list_feature_repair_proposals(
        &self,
        project_id: &str,
    ) -> Result<Vec<FeatureRepairProposal>> {
        self.maintenance_access(project_id)?;
        self.store
            .open_crew_feature_repair_proposals(Some(project_id))
    }

    /// Toggles a feature's watcher on/off. Disabling the watcher preserves all health state
    /// and verification evidence.
    pub fn set_feature_watcher_enabled(
        &self,
        project_id: &str,
        feature_id: &str,
        enabled: bool,
    ) -> Result<CrewFeatureHealth> {
        self.maintenance_access(project_id)?;
        let ts = now();
        self.store
            .set_crew_feature_watcher_enabled(project_id, feature_id, enabled, "person", &ts)
    }

    /// Enables or disables every feature watcher in the project atomically, preserving
    /// all bound decisions, checks and evidence.
    pub fn set_all_feature_watchers_enabled(
        &self,
        project_id: &str,
        enabled: bool,
    ) -> Result<CrewMaintenanceState> {
        self.maintenance_access(project_id)?;
        let ts = now();
        let features = self
            .store
            .set_all_crew_feature_watchers_enabled(project_id, enabled, "person", &ts)?;
        let policy = self.store.get_maintenance_policy(project_id)?;
        let jobs = self.store.list_maintenance_jobs(project_id)?;
        Ok(CrewMaintenanceState {
            project_id: project_id.to_owned(),
            features,
            policy,
            jobs,
        })
    }

    /// Live sem impact drift producer: files reported as affected by sem_impact challenge
    /// matching watched features through the one selective maintenance transition.
    pub fn record_semantic_impact_drift(
        &self,
        project_id: &str,
        affected_files: &[String],
    ) -> Result<Vec<CrewFeatureHealth>> {
        if affected_files.is_empty() {
            return Ok(Vec::new());
        }
        let affected =
            self.mark_features_at_risk_for_change(project_id, affected_files, &[], &[])?;
        self.hook_semantic_drift(project_id, affected_files, &affected);
        Ok(affected)
    }

    /// Live design frame-change drift producer: changed orbyn-designs frame ids challenge
    /// watched features and connected DesignChange routines.
    pub fn record_design_frame_change(
        &self,
        project_id: &str,
        frames: &[String],
        revision: &str,
    ) -> Result<Vec<CrewFeatureHealth>> {
        self.maintenance_access(project_id)?;
        let frames = validate_list(frames, MAX_KEY_CHARS, "frames")?;
        let revision = validate_safe_text(revision, MAX_REVISION_CHARS, false, "revision")?;
        if frames.is_empty() {
            return Ok(Vec::new());
        }
        let mut changed_frames = Vec::new();
        let mut changed_decisions = Vec::new();
        for frame in &frames {
            let req = orbyn_contracts::RecordObservationRequest {
                kind: orbyn_contracts::AlwaysOnObservationKind::DesignDrift,
                source_key: frame.clone(),
                revision: revision.clone(),
                dedup_key: design_frame_dedup_key(frame, &revision),
                summary: format!("Design frame {frame} changed at revision {revision}."),
                owned_paths: Vec::new(),
                evidence_uri: None,
                status: None,
            };
            let (event, _, changed) = self.ingest_always_on_observation(project_id, req, None)?;
            if changed && event.status == orbyn_contracts::AlwaysOnObservationStatus::Open {
                changed_frames.push(event.source_key);
                changed_decisions.extend(event.affected_decision_ids);
            }
        }
        if changed_frames.is_empty() {
            return Ok(Vec::new());
        }
        let affected = self.mark_features_at_risk_for_change(
            project_id,
            &[],
            &changed_frames,
            &changed_decisions,
        )?;
        self.route_routines(
            project_id,
            orbyn_contracts::RoutineTriggerKind::DesignChange,
            &revision,
        )?;
        self.hook_design_frames(project_id, &changed_frames, &revision);
        Ok(affected)
    }

    /// Live dependency-bump drift producer: records a DependencyCompat observation for the
    /// dependency key with the ecosystem's manifest paths, challenging matching features,
    /// decisions and connected DependencyUpdate routines.
    pub fn record_dependency_change(
        &self,
        project_id: &str,
        dependency_key: &str,
        ecosystem: Option<&str>,
        revision: &str,
    ) -> Result<Vec<CrewFeatureHealth>> {
        self.maintenance_access(project_id)?;
        let key = validate_safe_text(dependency_key, MAX_KEY_CHARS, false, "dependency_key")?;
        let revision = validate_safe_text(revision, MAX_REVISION_CHARS, false, "revision")?;
        let paths = dependency_manifest_paths(ecosystem);
        let req = orbyn_contracts::RecordObservationRequest {
            kind: orbyn_contracts::AlwaysOnObservationKind::DependencyCompat,
            source_key: key.clone(),
            revision: revision.clone(),
            dedup_key: format!("dependency:{key}:{revision}"),
            summary: format!("Dependency update available for {key}."),
            owned_paths: paths,
            evidence_uri: None,
            status: None,
        };
        let (event, clean_paths, changed) =
            self.ingest_always_on_observation(project_id, req, None)?;
        if !changed || event.status != orbyn_contracts::AlwaysOnObservationStatus::Open {
            return Ok(Vec::new());
        }
        let affected = self.mark_features_at_risk_for_change(
            project_id,
            &clean_paths,
            &[],
            &event.affected_decision_ids,
        )?;
        self.route_routines(
            project_id,
            orbyn_contracts::RoutineTriggerKind::DependencyUpdate,
            &revision,
        )?;
        self.hook_dependency_change(project_id, &key, &revision);
        Ok(affected)
    }
}

/// Stable dedup identity for one design frame at one revision, hashed so every bounded frame
/// and revision pair stays within the observation's dedup key length.
fn design_frame_dedup_key(frame: &str, revision: &str) -> String {
    let digest = crate::util::sha256_hex(format!("{frame}\0{revision}").as_bytes());
    format!("design_drift:{}", &digest[..32])
}

/// Manifest and lockfile paths a dependency update can affect, by tracker ecosystem.
/// Unknown ecosystems use the common lockfiles so a watched feature bound to one is not missed.
fn dependency_manifest_paths(ecosystem: Option<&str>) -> Vec<String> {
    let normalized = ecosystem.map(str::trim).map(str::to_ascii_lowercase);
    let paths: &[&str] = match normalized.as_deref() {
        Some("cargo" | "rust") => &["Cargo.toml", "Cargo.lock"],
        Some("npm" | "node" | "javascript") => &[
            "package.json",
            "package-lock.json",
            "pnpm-lock.yaml",
            "yarn.lock",
        ],
        Some("pip" | "pypi" | "python") => &[
            "pyproject.toml",
            "requirements.txt",
            "poetry.lock",
            "uv.lock",
        ],
        Some("go" | "gomod") => &["go.mod", "go.sum"],
        Some("bundler" | "rubygems" | "ruby") => &["Gemfile", "Gemfile.lock"],
        Some("composer") => &["composer.json", "composer.lock"],
        _ => &[
            "Cargo.toml",
            "Cargo.lock",
            "package.json",
            "package-lock.json",
            "pnpm-lock.yaml",
            "yarn.lock",
            "pyproject.toml",
            "requirements.txt",
            "poetry.lock",
            "go.mod",
            "go.sum",
            "Gemfile",
            "Gemfile.lock",
            "composer.json",
            "composer.lock",
        ],
    };
    paths.iter().map(|path| (*path).to_owned()).collect()
}
