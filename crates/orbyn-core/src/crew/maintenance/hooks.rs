//! Fail-safe production producer hooks and structured audit logging for autonomous maintenance.

use orbyn_contracts::{
    AlwaysOnObservation, AlwaysOnObservationKind, AutonomousMaintenanceMode,
    AutonomousTriggerRequest, AutonomousWorkflow, CrewFeatureHealth, ImmunityRuleRecord,
    ImmunityRuleState,
};
use serde_json::json;

use super::MaintenanceContextOverrides;
use super::executors::IMMUNITY_TARGETS;
use crate::app::Core;
use crate::crew::counterexamples::immunity::{ImmunityRule, RulePattern};
use crate::store::{AuditRecord, EscapeRecord};
use crate::util::{now, sha256_hex};

const SEMANTIC_COMPLEXITY_FILE_THRESHOLD: usize = 5;

/// Returns `true` when `path` targets SQL migrations, store code, or schema definitions.
pub(crate) fn is_migration_or_store_path(path: &str) -> bool {
    let l = path.trim().replace('\\', "/").to_ascii_lowercase();
    l.ends_with(".sql")
        || l.contains("migration")
        || l.contains("/store/")
        || l.starts_with("store/")
        || l.contains("orbyn-store")
        || l.contains("schema")
}

// Multiple distinct run bindings are ambiguous. Never choose by feature ordering.
fn bound_reality_run(features: &[CrewFeatureHealth]) -> Option<String> {
    let mut ids = features
        .iter()
        .flat_map(|feature| &feature.bound_check_ids)
        .filter_map(|check| check.strip_prefix("reality:"));
    let id = ids.next()?;
    (!id.is_empty() && ids.all(|other| other == id)).then(|| id.to_owned())
}

pub(super) const VOICE_SOURCE: &str = "crates/orbyn-core/src/plugins/voice/live/session.rs";

pub(super) const REDIAL_TEST: &str =
    "crates/orbyn-core/src/plugins/voice/live_hybrid_router/playback_tests.rs";

// Match the paired change from 09b225ae81, independent of surrounding edits.
// Only regular, size-bounded blobs from ls-tree can reach this read.
fn ownership_text(root: &std::path::Path, oid: &str) -> Option<String> {
    let output = crate::source_control::git::command(root)
        .into_std()
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(["--no-replace-objects", "cat-file", "blob", oid])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

fn ordered_lines(text: &str, expected: &[&str]) -> bool {
    let mut lines = text.lines().map(str::trim);
    expected
        .iter()
        .all(|needle| lines.any(|line| line == *needle))
}

fn has_guard(source: &str) -> bool {
    let Some((_, body)) = source.split_once(" fn finish_session(") else {
        return false;
    };
    let body = body.split("\n    }").next().unwrap_or_default();
    ordered_lines(
        body,
        &[
            "let _playback = self.hybrid_cancel.playback_guard();",
            "if state.session_id.as_deref() != Some(session_id) {",
            "return None;",
            "}",
            "state.active = false;",
            "state.session_id = None;",
            "let _ = tts.stop();",
        ],
    )
}

fn has_regression(source: &str) -> bool {
    let Some((_, body)) = source.split_once(
        "async fn controller_drop_stops_playback_but_deferred_close_cannot_stop_redial() {",
    ) else {
        return false;
    };
    let body = body.split("\n}").next().unwrap_or_default();
    ordered_lines(
        body,
        &[
            "let first_id = start().await.unwrap().session_id.unwrap();",
            "let late_driver = Arc::clone(&old);",
            "controller.deactivate_now(&tts);",
            "start().await.unwrap();",
            "super::super::live_capture::drive_live_events(",
            "first_id,",
            "late_driver,",
            ".await;",
            "assert!(tts.is_speaking());",
        ],
    )
}

fn known_redial_fix(
    root: &std::path::Path,
    before: &str,
    after: &str,
    old_test: Option<&String>,
    new_test: Option<&String>,
) -> bool {
    let (Some(old), Some(new)) = (old_test, new_test) else {
        return false;
    };
    old != new
        && ownership_text(root, before).is_some_and(|s| !has_guard(&s))
        && ownership_text(root, after).is_some_and(|s| has_guard(&s))
        && ownership_text(root, old).is_some_and(|s| !has_regression(&s))
        && ownership_text(root, new).is_some_and(|s| has_regression(&s))
}

// Only exact paths from the built-in ownership adapters are read. ls-tree reads
// committed object IDs without checkout, filters, text conversion, or file content.
fn ownership_blobs(
    root: &std::path::Path,
    revision: &str,
) -> Option<std::collections::BTreeMap<String, String>> {
    let output = crate::source_control::git::command(root)
        .into_std()
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "--no-replace-objects",
            "--literal-pathspecs",
            "ls-tree",
            "-lz",
            revision,
            "--",
            VOICE_SOURCE,
            REDIAL_TEST,
        ])
        .args(IMMUNITY_TARGETS.map(|(_, path)| path))
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut blobs = std::collections::BTreeMap::new();
    for row in std::str::from_utf8(&output.stdout)
        .ok()?
        .split_terminator('\0')
    {
        let (meta, path) = row.split_once('\t')?;
        if let Some(oid) = meta
            .strip_prefix("100644 blob ")
            .or_else(|| meta.strip_prefix("100755 blob "))
        {
            let mut fields = oid.split_whitespace();
            let id = fields.next()?;
            let size = fields.next()?.parse::<usize>().ok()?;
            if size <= 512 * 1024 {
                blobs.insert(path.to_owned(), id.to_owned());
            }
        }
    }
    Some(blobs)
}

fn confirmed_voice_rule(rule: &ImmunityRuleRecord, head: &str) -> bool {
    rule.source_component == "voice"
        && rule.source_revision == head
        && rule.id != "escape"
        && matches!(
            rule.state,
            ImmunityRuleState::Proposed | ImmunityRuleState::Active
        )
        && ImmunityRule::extract(
            &rule.id,
            &rule.title,
            "voice",
            head,
            RulePattern::OwnershipHandoff,
        )
        .is_ok_and(|derived| derived.digest == rule.digest)
}

impl Core {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn trigger_autonomous_hook_failsafe(
        &self,
        project_id: &str,
        workflow: AutonomousWorkflow,
        trigger_origin: &str,
        source_revision: Option<&str>,
        trigger_evidence_digest: &str,
        feature_key: Option<String>,
        caller: &str,
    ) {
        let rec = matches!(
            trigger_origin.trim(),
            "repair_outcome" | "RepairOutcome" | "verifier_outcome" | "VerifierOutcome"
        );
        if !self.crew_enabled() || rec {
            return;
        }
        let Ok(owner) = self.store.project(project_id) else {
            return;
        };
        let Ok(Some(policy)) = owner
            .trusted
            .then(|| self.store.get_maintenance_policy(project_id))
            .transpose()
            .map(Option::flatten)
        else {
            return;
        };
        let ok = !policy.paused
            && !policy.revoked
            && policy.mode != AutonomousMaintenanceMode::Off
            && policy.enabled_workflows.contains(&workflow);
        if !ok {
            return;
        }
        let (revision, ov) = match source_revision.map(str::trim).filter(|r| !r.is_empty()) {
            Some(rev) => (rev.to_owned(), None),
            None => {
                let Ok(rev) = self.scenario_revision_blocking(project_id, None) else {
                    return;
                };
                let ov = MaintenanceContextOverrides {
                    current_revision: Some(rev.clone()),
                    ..Default::default()
                };
                (rev, Some(ov))
            }
        };
        // Only Counterexamples interprets a target as permission to attempt a repair.
        let fk = if policy.mode == AutonomousMaintenanceMode::Observe
            && workflow == AutonomousWorkflow::Counterexamples
        {
            None
        } else {
            feature_key
        };
        let req = AutonomousTriggerRequest {
            workflow,
            source_revision: revision.clone(),
            trigger_origin: trigger_origin.to_owned(),
            trigger_evidence_digest: trigger_evidence_digest.to_owned(),
            feature_key: fk,
            parent_job_key: None,
            schedule_bucket: None,
        };
        if let Ok(out) = self.trigger_autonomous_maintenance(project_id, req, ov) {
            let detail = json!({
                "caller": caller, "workflow": crate::crew::wire_name(&workflow),
                "triggerOrigin": trigger_origin, "revision": revision,
                "policyVersion": policy.policy_version, "decision": out.decision,
                "status": crate::crew::wire_name(&out.status), "jobKey": out.job_key, "executedAt": now(),
            });
            self.record_maintenance_audit(
                project_id,
                "crew.maintenance.producer_hook",
                "crew",
                detail,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit(
        &self,
        pid: &str,
        wf: AutonomousWorkflow,
        orig: &str,
        rev: Option<&str>,
        raw: &str,
        fk: Option<String>,
        caller: &str,
    ) {
        let digest = sha256_hex(raw.as_bytes());
        self.trigger_autonomous_hook_failsafe(pid, wf, orig, rev, &digest, fk, caller);
    }

    fn hook_ownership_fix(&self, pid: &str, changed: &[String]) {
        if !changed.iter().any(|path| path == VOICE_SOURCE) || !self.crew_enabled() {
            return;
        }
        let Ok(project) = self.store.project(pid) else {
            return;
        };
        if !project.trusted || !project.is_git {
            return;
        }
        let Ok(Some(policy)) = self.store.get_maintenance_policy(pid) else {
            return;
        };
        if policy.paused
            || policy.revoked
            || policy.mode == AutonomousMaintenanceMode::Off
            || !policy
                .enabled_workflows
                .contains(&AutonomousWorkflow::BugImmunity)
        {
            return;
        }
        let in_scope = |path: &str| {
            policy.allowed_paths.iter().any(|allowed| {
                !allowed.is_empty() && std::path::Path::new(path).starts_with(allowed)
            })
        };
        if !in_scope(VOICE_SOURCE) {
            return;
        }
        let Ok(rules) = self.store.crew_immunity_rules(pid) else {
            return;
        };
        let Ok(head) = self.scenario_revision_blocking(pid, None) else {
            return;
        };
        let root = std::path::Path::new(&project.path);
        let Some(current) = ownership_blobs(root, &head) else {
            return;
        };
        let Some(parent) = ownership_blobs(root, &format!("{head}^")) else {
            return;
        };
        let (Some(before), Some(after)) = (parent.get(VOICE_SOURCE), current.get(VOICE_SOURCE))
        else {
            return;
        };
        if before == after
            || !IMMUNITY_TARGETS
                .iter()
                .any(|(_, path)| in_scope(path) && current.contains_key(*path))
        {
            return;
        }
        // A rejected, retired, malformed or ambiguous source must never be replaced.
        let mut matching = rules
            .iter()
            .filter(|r| r.source_component == "voice" && r.source_revision == head);
        let rule = match (matching.next(), matching.next()) {
            (Some(rule), None) if confirmed_voice_rule(rule, &head) => rule.clone(),
            (None, None)
                if in_scope(REDIAL_TEST)
                    && known_redial_fix(
                        root,
                        before,
                        after,
                        parent.get(REDIAL_TEST),
                        current.get(REDIAL_TEST),
                    ) =>
            {
                let Ok(proposal) = ImmunityRule::extract(
                    &format!("voice-redial-{head}"),
                    "Keep stale drivers from stopping a redial",
                    "voice",
                    &head,
                    RulePattern::OwnershipHandoff,
                ) else {
                    return;
                };
                let Ok(saved) = self.crew_immunity_propose_rule(pid, proposal) else {
                    return;
                };
                saved
            }
            _ => return,
        };
        for (component, path) in IMMUNITY_TARGETS {
            if in_scope(path)
                && let Some(target) = current.get(path)
            {
                self.emit(
                    pid,
                    AutonomousWorkflow::BugImmunity,
                    "confirmed_fix",
                    Some(&head),
                    &format!(
                        "ownership:{}:{before}:{after}:{component}:{target}",
                        rule.digest
                    ),
                    Some(format!("{}:{component}", rule.id)),
                    "mark_features_at_risk_for_change",
                );
            }
        }
    }

    pub(super) fn hook_features_marked_at_risk(
        &self,
        pid: &str,
        changed: &[String],
        affected: &[CrewFeatureHealth],
    ) {
        self.hook_ownership_fix(pid, changed);
        let mut paths: Vec<&str> = changed
            .iter()
            .map(String::as_str)
            .chain(
                affected
                    .iter()
                    .flat_map(|f| f.bound_paths.iter().map(String::as_str)),
            )
            .filter(|p| is_migration_or_store_path(p))
            .collect();
        if paths.is_empty() {
            return;
        }
        paths.sort_unstable();
        paths.dedup();
        let fk = affected
            .first()
            .map(|f| f.feature_key.clone())
            .or_else(|| Some("storage-migration".into()));
        let raw = format!("storage:{}", paths.join("\0"));
        self.emit(
            pid,
            AutonomousWorkflow::FutureStateSimulator,
            "storage_change",
            None,
            &raw,
            fk,
            "mark_features_at_risk_for_change",
        );
    }

    pub(super) fn hook_semantic_drift(
        &self,
        pid: &str,
        files: &[String],
        affected: &[CrewFeatureHealth],
    ) {
        if files.len() >= SEMANTIC_COMPLEXITY_FILE_THRESHOLD {
            let mut s: Vec<&str> = files.iter().map(String::as_str).collect();
            s.sort_unstable();
            let fk = bound_reality_run(affected);
            self.emit(
                pid,
                AutonomousWorkflow::ComplexityReduction,
                "feature_completed",
                None,
                &format!(
                    "complexity:{}:{}",
                    fk.as_deref().unwrap_or("unbound"),
                    s.join("\0")
                ),
                fk,
                "record_semantic_impact_drift",
            );
        } else if let Some(first) = affected.first() {
            let keys: Vec<&str> = affected.iter().map(|f| f.feature_key.as_str()).collect();
            self.emit(
                pid,
                AutonomousWorkflow::IntentDebugger,
                "dependency_change",
                None,
                &format!("sem_impact:{}", keys.join("\0")),
                Some(first.feature_key.clone()),
                "record_semantic_impact_drift",
            );
        }
    }

    pub(super) fn hook_design_frames(&self, pid: &str, frames: &[String], rev: &str) {
        let mut s: Vec<&str> = frames.iter().map(String::as_str).collect();
        s.sort_unstable();
        let fk = s.first().map(|f| format!("design:{f}"));
        self.emit(
            pid,
            AutonomousWorkflow::IntentDebugger,
            "dependency_change",
            Some(rev),
            &format!("design:{rev}:{}", s.join("\0")),
            fk,
            "record_design_frame_change",
        );
    }

    pub(super) fn hook_dependency_change(&self, pid: &str, key: &str, rev: &str) {
        self.emit(
            pid,
            AutonomousWorkflow::IntentDebugger,
            "dependency_change",
            Some(rev),
            &format!("dependency:{key}:{rev}"),
            Some(format!("dep:{key}")),
            "record_dependency_change",
        );
    }

    pub(super) fn hook_feature_revalidation(
        &self,
        pid: &str,
        feat: &CrewFeatureHealth,
        rev: &str,
        passed: bool,
    ) {
        if passed {
            let fk = bound_reality_run(std::slice::from_ref(feat));
            self.emit(
                pid,
                AutonomousWorkflow::ComplexityReduction,
                "feature_completed",
                Some(rev),
                &format!(
                    "restored:{}:{rev}:{}",
                    feat.id,
                    fk.as_deref().unwrap_or("unbound")
                ),
                fk,
                "record_feature_revalidation",
            );
        }
    }

    pub(crate) fn hook_observation_routed(&self, ev: &AlwaysOnObservation) {
        let (wf, orig) = match ev.kind {
            AlwaysOnObservationKind::DependencyCompat | AlwaysOnObservationKind::DesignDrift => {
                (AutonomousWorkflow::IntentDebugger, "dependency_change")
            }
            AlwaysOnObservationKind::CiFailure | AlwaysOnObservationKind::FlakyTest => {
                (AutonomousWorkflow::TimeMachine, "reproducible_regression")
            }
            AlwaysOnObservationKind::PerfRegression => {
                (AutonomousWorkflow::ComplexityReduction, "feature_completed")
            }
            _ => return,
        };
        let raw = format!("obs:{}:{}:{}", ev.kind.as_str(), ev.dedup_key, ev.revision);
        self.emit(
            &ev.project_id,
            wf,
            orig,
            Some(&ev.revision),
            &raw,
            Some(if wf == AutonomousWorkflow::TimeMachine {
                ev.revision.clone()
            } else {
                ev.source_key.clone()
            }),
            "route_observation",
        );
    }

    pub(crate) fn hook_decision_evidence(&self, pid: &str, dec_id: &str, chk: &str, rev: &str) {
        let raw = format!("decision_evidence:{dec_id}:{chk}:{rev}");
        self.emit(
            pid,
            AutonomousWorkflow::IntentDebugger,
            "dependency_change",
            Some(rev),
            &raw,
            Some(format!("decision:{dec_id}")),
            "crew_attach_decision_evidence",
        );
    }

    pub(crate) fn notify_autonomous_escape_confirmed(&self, rec: &EscapeRecord, caller: &str) {
        let raw = format!(
            "confirmed_behavioral_failure:{}:{}",
            rec.id, rec.merge_task_id
        );
        self.emit(
            &rec.project_id,
            AutonomousWorkflow::BugImmunity,
            "confirmed_fix",
            None,
            &raw,
            Some(format!("escape:{}", rec.id)),
            caller,
        );
    }

    pub(crate) fn record_maintenance_audit(
        &self,
        pid: &str,
        action: &str,
        actor: &str,
        detail: serde_json::Value,
    ) {
        let _ = self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: action.to_owned(),
            target: pid.to_owned(),
            decision: None,
            source: "crew".into(),
            thread_id: None,
            run_id: None,
            detail,
        });
    }
}
