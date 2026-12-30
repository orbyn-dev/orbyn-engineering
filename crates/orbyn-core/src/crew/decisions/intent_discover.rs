//! Automatic read-only observation discovery for Architectural Intent Debugger.
//! Inspects manifests, hardened Git state, watchers, evidence, and Always-On rows.

use std::path::Path;

use orbyn_contracts::{
    AlwaysOnObservation, AlwaysOnObservationKind as ObsKind,
    AlwaysOnObservationStatus as ObsStatus, CrewDecision, CrewDecisionVersion, CrewFeatureHealth,
    DecisionEvidenceCheckKind as EvKind, DecisionEvidenceResult as EvResult,
    DecisionScopeKind as ScopeKind, FeatureHealthState as Health, Project,
};
use orbyn_crew::intent_debugger::{
    ConsumerObligation, DecisionArm, DecisionPremise, SourceCitation, WorkloadMode,
    WorkloadObservation,
};
use orbyn_redaction::Redactor;

use super::super::{glob_matches, normalize_path};
use super::{build_decision_citation, sanitize_required, watcher_citation};
use crate::app::Core;
use crate::error::{CoreError, Result};

#[path = "intent_discover_fs.rs"]
mod fs;

#[derive(Debug, Clone, Default)]
pub(super) struct DiscoveredIntentContext {
    pub(super) revision: Option<String>,
    pub(super) premises: Vec<DecisionPremise>,
    pub(super) extra_consumers: Vec<ConsumerObligation>,
    pub(super) observations: Vec<WorkloadObservation>,
    pub(super) extra_citations: Vec<SourceCitation>,
    pub(super) sources: Vec<String>,
}

impl DiscoveredIntentContext {
    pub(super) fn src(&mut self, raw: &str) {
        let val = clean(raw, "");
        if !val.is_empty() && !self.sources.contains(&val) {
            self.sources.push(val);
        }
    }

    fn cit(&mut self, rev: &str, uri: Option<&str>, ex: &str) -> Option<SourceCitation> {
        let u = uri.map(str::trim).filter(|s| !s.is_empty())?;
        let r = rev.trim();
        if r.is_empty() {
            return None;
        }
        let c = SourceCitation {
            revision: clean(r, "unversioned"),
            reference: clean(u, "ref"),
            excerpt: clean(ex, "evidence"),
        };
        if !self.extra_citations.contains(&c) {
            self.extra_citations.push(c.clone());
        }
        Some(c)
    }

    #[allow(clippy::too_many_arguments)]
    fn obs(
        &mut self,
        dec: &str,
        rev: &str,
        cid: &str,
        chk: &str,
        arm: DecisionArm,
        ok: bool,
        msg: &str,
    ) {
        self.observations.push(WorkloadObservation {
            decision_id: dec.into(),
            revision: rev.into(),
            consumer_id: cid.into(),
            check_id: chk.into(),
            mode: WorkloadMode::OriginalConstraint,
            arm,
            passed: ok,
            detail: clean(msg, "check"),
        });
    }

    fn consumer(
        &mut self,
        cid: String,
        req: &str,
        doc: bool,
        cit: Option<SourceCitation>,
        chk: Option<String>,
    ) {
        self.extra_consumers.push(ConsumerObligation {
            consumer_id: cid,
            requirement: clean(req, "consumer"),
            documented: doc,
            citation: cit,
            check_id: chk,
        });
    }
}

pub(super) fn discover_project_intent_observations(
    core: &Core,
    project: &Project,
    decision: &CrewDecision,
    target_revision: Option<&str>,
) -> Result<DiscoveredIntentContext> {
    if !project.trusted {
        return Err(CoreError::FolderUntrusted);
    }
    let Some(ver) = decision.current_version.as_ref() else {
        return Ok(DiscoveredIntentContext::default());
    };
    let watchers = core.store.list_crew_feature_health(&project.id)?;
    let always_on = core.store.list_always_on_observations(&project.id)?;
    let dec_cit = build_decision_citation(ver, &decision.title);
    let mut ctx = DiscoveredIntentContext::default();
    let p = Path::new(&project.path);
    let canon = p
        .exists()
        .then(|| crate::util::canonicalize(p).ok())
        .flatten()
        .filter(|d| d.is_dir());

    if project.is_git
        && let Some(root) = canon.as_deref()
        && let Ok((head, changed, srcs)) = fs::run_git_sync(fs::discover_git(root))
    {
        ctx.revision = head.clone();
        srcs.iter().for_each(|s| ctx.src(s));
        for path in changed
            .into_iter()
            .filter(|f| path_touches(f, ver, &watchers))
        {
            ctx.src(&format!("git:changed:{path}"));
            let msg = format!("git change touching {path}");
            ctx.cit(head.as_deref().unwrap_or(""), Some(&path), &msg);
        }
    }

    let explicit_rev = target_revision
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clean(s, "unversioned"))
        .filter(|s| !s.is_empty());
    let rev = explicit_rev
        .or_else(|| ctx.revision.clone())
        .unwrap_or_else(|| clean(&ver.origin_revision, "unversioned"));
    let open_obs: Vec<&AlwaysOnObservation> = always_on
        .iter()
        .filter(|o| {
            matches!(o.status, ObsStatus::Open | ObsStatus::UnknownCoverage)
                && (o.affected_decision_ids.iter().any(|id| id == &decision.id)
                    || obs_touches(o, ver, &watchers))
        })
        .collect();
    if let Some(root) = canon.as_deref() {
        fs::discover_manifests(root, ver, dec_cit.as_ref(), &open_obs, &mut ctx);
    }
    discover_watchers(decision, ver, &watchers, &rev, &mut ctx);
    discover_evidence(decision, ver, &watchers, &rev, &mut ctx);
    discover_always_on(decision, &watchers, &open_obs, &mut ctx);
    Ok(ctx)
}

pub(super) fn clean(raw: &str, fallback: &str) -> String {
    sanitize_required(&Redactor::locked().dotted(raw), fallback)
}

pub(super) fn norm_file(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, t)| t)
}

fn path_touches(norm: &str, ver: &CrewDecisionVersion, watchers: &[CrewFeatureHealth]) -> bool {
    let src_hit = ver
        .source_ref_id
        .as_deref()
        .map(normalize_path)
        .is_some_and(|r| {
            !r.is_empty() && (r == norm || norm.strip_suffix(&r).is_some_and(|p| p.ends_with('/')))
        });
    let ev_hit = ver.evidence.iter().any(|e| {
        e.evidence_uri
            .as_deref()
            .is_some_and(|u| normalize_path(u) == norm)
    });
    let sc_hit = ver.scopes.iter().any(|s| match s.scope_kind {
        ScopeKind::RepoPath => normalize_path(&s.scope_value) == norm,
        ScopeKind::PathGlob => glob_matches(&s.scope_value, norm),
        ScopeKind::Dependency => matches!(norm_file(norm), "cargo.toml" | "package.json"),
        _ => false,
    });
    let w_hit = watchers.iter().any(|w| {
        w.bound_decision_ids.iter().any(|id| id == &ver.decision_id)
            && w.bound_paths.iter().any(|p| normalize_path(p) == norm)
    });
    src_hit || ev_hit || sc_hit || w_hit
}

fn obs_touches(
    obs: &AlwaysOnObservation,
    ver: &CrewDecisionVersion,
    watchers: &[CrewFeatureHealth],
) -> bool {
    let src = obs.source_key.trim();
    !src.is_empty()
        && (ver.scopes.iter().any(|s| {
            s.scope_value.trim().eq_ignore_ascii_case(src)
                || (s.scope_kind == ScopeKind::RepoPath
                    && normalize_path(&s.scope_value) == normalize_path(src))
        }) || watchers.iter().any(|w| {
            w.bound_decision_ids.iter().any(|id| id == &ver.decision_id)
                && (w.feature_key.eq_ignore_ascii_case(src)
                    || w.bound_check_ids.iter().any(|c| c == src))
        }))
}

fn discover_watchers(
    dec: &CrewDecision,
    ver: &CrewDecisionVersion,
    watchers: &[CrewFeatureHealth],
    rev: &str,
    ctx: &mut DiscoveredIntentContext,
) {
    for f in watchers {
        let bound = f.bound_decision_ids.iter().any(|id| id == &dec.id);
        let overlap = !bound
            && f.bound_paths
                .iter()
                .any(|p| path_touches(&normalize_path(p), ver, watchers));
        if !bound && !overlap {
            continue;
        }
        let cid = clean(&f.feature_key, &f.id);
        let f_rev = f
            .verified_revision
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(rev);
        let ts = f.last_checked_at.as_deref().unwrap_or(&f.updated_at);
        ctx.src(&format!(
            "crew:feature_health:{cid}:{}:{f_rev}",
            f.health_state.as_str()
        ));
        if overlap {
            let chk = f.bound_check_ids.first().map(|c| clean(c, &cid));
            ctx.consumer(cid.clone(), &f.title, false, watcher_citation(f), chk);
        }
        let has_ts = f
            .verified_revision
            .as_deref()
            .is_some_and(|r| !r.trim().is_empty())
            || f.last_checked_at.is_some();
        let ex = format!("{} [{}] at={ts}", f.title, f.health_state.as_str());
        if !has_ts || ctx.cit(f_rev, f.evidence_uri.as_deref(), &ex).is_none() {
            continue;
        }
        let passed = match f.health_state {
            Health::Verified | Health::Restored if f_rev == rev => true,
            Health::Invalidated => false,
            _ => continue,
        };
        let uri = f.evidence_uri.as_deref().unwrap_or("").trim();
        let checks = if f.bound_check_ids.is_empty() {
            vec![cid.clone()]
        } else {
            f.bound_check_ids.clone()
        };
        for chk in checks {
            let chk_id = clean(&chk, &cid);
            let msg = format!("check={chk_id} rev={f_rev} at={ts} uri={uri}");
            ctx.obs(
                &dec.id,
                rev,
                &cid,
                &chk_id,
                DecisionArm::WithDecision,
                passed,
                &msg,
            );
        }
    }
}

fn discover_evidence(
    dec: &CrewDecision,
    ver: &CrewDecisionVersion,
    watchers: &[CrewFeatureHealth],
    rev: &str,
    ctx: &mut DiscoveredIntentContext,
) {
    for ev in &ver.evidence {
        let state = ev.result.as_str();
        ctx.src(&format!(
            "crew:decision_evidence:{}:{state}:{}",
            ev.check_id, ev.tested_revision
        ));
        let ex = format!("evidence {} [{state}] at={}", ev.check_id, ev.recorded_at);
        let cit = ctx.cit(&ev.tested_revision, ev.evidence_uri.as_deref(), &ex);
        if ev.result == EvResult::Unknown || ev.tested_revision != rev {
            continue;
        }
        let cf = matches!(
            ev.check_kind,
            EvKind::CounterexampleComparison | EvKind::FuturesReplay
        );
        let chk_id = clean(&ev.check_id, "evidence-check");
        let bound = watchers
            .iter()
            .find(|w| {
                w.bound_decision_ids.iter().any(|id| id == &dec.id)
                    && w.bound_check_ids.iter().any(|c| c == &ev.check_id)
            })
            .map(|w| clean(&w.feature_key, &w.id));
        let cid = bound.unwrap_or_else(|| {
            if cf {
                let req = format!("Counterfactual evidence {}", ev.check_id);
                ctx.consumer(
                    chk_id.clone(),
                    &req,
                    cit.is_some(),
                    cit,
                    Some(chk_id.clone()),
                );
            }
            chk_id.clone()
        });
        let arm = if cf {
            DecisionArm::WithoutDecision
        } else {
            DecisionArm::WithDecision
        };
        let msg = format!(
            "check={} rev={} at={}",
            ev.check_id, ev.tested_revision, ev.recorded_at
        );
        ctx.obs(
            &dec.id,
            rev,
            &cid,
            &chk_id,
            arm,
            ev.result == EvResult::Pass,
            &msg,
        );
    }
}

fn discover_always_on(
    dec: &CrewDecision,
    watchers: &[CrewFeatureHealth],
    open_obs: &[&AlwaysOnObservation],
    ctx: &mut DiscoveredIntentContext,
) {
    for obs in open_obs {
        let kind = obs.kind.as_str();
        ctx.src(&format!(
            "crew:always_on:{kind}:{}:{}",
            obs.source_key, obs.revision
        ));
        let ex = format!(
            "{kind} ({}) at={}: {}",
            obs.source_key, obs.last_seen_at, obs.summary
        );
        let cit = ctx.cit(&obs.revision, obs.evidence_uri.as_deref(), &ex);
        let covered = watchers.iter().any(|w| {
            w.bound_decision_ids.iter().any(|id| id == &dec.id)
                && (w.feature_key.eq_ignore_ascii_case(&obs.source_key)
                    || w.bound_check_ids.iter().any(|c| c == &obs.source_key))
        });
        if !covered
            && matches!(
                obs.kind,
                ObsKind::CiFailure | ObsKind::DesignDrift | ObsKind::DependencyCompat
            )
        {
            let cid = clean(&format!("{kind}:{}", obs.source_key), &obs.id);
            let doc = obs.affected_decision_ids.iter().any(|id| id == &dec.id);
            ctx.consumer(
                cid,
                &obs.summary,
                doc,
                cit,
                Some(clean(&obs.dedup_key, &obs.id)),
            );
        }
    }
}
