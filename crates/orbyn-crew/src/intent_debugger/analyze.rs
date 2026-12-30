//! Pure analysis and validation for Architectural Intent Debugger records.

use orbyn_redaction::Redactor;

use super::*;
use EpistemicKind::{DocumentedFact as Doc, MeasuredObservation as Meas, Unknown as Unk};
use ObligationStatus::{Blocking, Satisfied, UnknownUnverified};
use PremiseStatus::{Holds, Obsolete, Unknown as PU};
use RemovalAssessment::*;

pub fn validate_text(field: &'static str, text: &str) -> Result<(), IntentDebugError> {
    check_text(field, text, false)
}

fn check_text(f: &'static str, text: &str, allow_empty: bool) -> Result<(), IntentDebugError> {
    if (!allow_empty && text.trim().is_empty())
        || text.chars().count() > 512
        || text.chars().any(char::is_control)
        || !Redactor::locked().spans(text).is_empty()
    {
        return Err(IntentDebugError(format!("invalid {f}")));
    }
    Ok(())
}

fn val_c(f: &'static str, c: &ConstraintValue) -> Result<(), IntentDebugError> {
    match c {
        ConstraintValue::Limit(m, _, u, _) => {
            validate_text(f, m).and_then(|()| validate_text(f, u))
        }
        ConstraintValue::Condition(s) => validate_text(f, s),
    }
}

fn chk<T>(
    o: &Option<T>,
    f: impl FnOnce(&T) -> Result<(), IntentDebugError>,
) -> Result<(), IntentDebugError> {
    o.as_ref().map_or(Ok(()), f)
}

fn validate_inputs(
    rec: &DecisionRecord,
    obs: &[WorkloadObservation],
) -> Result<(), IntentDebugError> {
    validate_text("decision.id", &rec.decision_id)?;
    validate_text("decision.rev", &rec.revision)?;
    check_text("decision.rationale", &rec.rationale, true)?;
    chk(&rec.source_citation, SourceCitation::validate)?;
    for p in &rec.premises {
        validate_text("premise.id", &p.id)?;
        validate_text("premise.description", &p.description)?;
        val_c("premise.orig", &p.original_constraint)?;
        chk(&p.observed_constraint, |o| val_c("premise.obs", o))?;
        chk(&p.citation, SourceCitation::validate)?;
    }
    for c in &rec.consumers {
        validate_text("consumer.id", &c.consumer_id)?;
        validate_text("consumer.req", &c.requirement)?;
        chk(&c.check_id, |id| validate_text("consumer.chk", id))?;
        chk(&c.citation, SourceCitation::validate)?;
    }
    for o in obs {
        if o.decision_id != rec.decision_id || o.revision != rec.revision {
            return Err(IntentDebugError("observation mismatches decision".into()));
        }
        for s in [&o.consumer_id, &o.check_id, &o.detail] {
            validate_text("observation", s)?;
        }
    }
    Ok(())
}

fn evaluate_premise(p: &DecisionPremise) -> PremiseFinding {
    use ConstraintValue::{Condition as Cond, Limit};
    let st = |h: bool| if h { Holds } else { Obsolete };
    let (status, epistemic, reason) =
        match (&p.citation, &p.observed_constraint, &p.original_constraint) {
            (None, _, _) => (PU, Unk, "missing premise citation".into()),
            (Some(_), None, _) => (PU, Unk, "missing observed constraint".into()),
            (Some(_), Some(Limit(m2, v2, u2, a2)), Limit(m1, v1, u1, a1))
                if m1 == m2 && u1 == u2 && a1 == a2 =>
            {
                let ok = if *a1 { v2 <= v1 } else { v2 >= v1 };
                (st(ok), Meas, format!("{m2}: {v1}->{v2} {u2}"))
            }
            (Some(_), Some(Cond(b)), Cond(a)) => (st(a.trim() == b.trim()), Meas, "cond".into()),
            _ => (PU, Unk, "constraint types differ".into()),
        };
    PremiseFinding {
        premise_id: p.id.clone(),
        status,
        epistemic,
        citation: p.citation.clone(),
        reason,
    }
}

fn obs_matches(o: &WorkloadObservation, cid: &str, chk: Option<&str>) -> bool {
    o.consumer_id == cid && chk.is_none_or(|id| id == o.check_id)
}

fn eval_ob(c: &ConsumerObligation, obs: &[WorkloadObservation]) -> ObligationFinding {
    let (mut failing, mut passed) = (Vec::new(), false);
    for o in obs {
        if !obs_matches(o, &c.consumer_id, c.check_id.as_deref())
            || o.arm != DecisionArm::WithoutDecision
        {
            continue;
        }
        if o.passed {
            passed = true;
        } else if !failing.contains(&o.mode) {
            failing.push(o.mode);
        }
    }
    let has_pass = c.citation.is_some() && passed;
    let (status, epistemic, reason) = match (c.documented, !failing.is_empty(), has_pass) {
        (_, true, _) => (Blocking, Meas, "measured failure without decision"),
        (false, false, _) => (UnknownUnverified, Unk, "undocumented or unlisted consumer"),
        (true, false, true) => (Satisfied, Meas, "passed without decision"),
        (true, false, false) => (UnknownUnverified, Unk, "missing citation or evidence"),
    };
    ObligationFinding {
        consumer_id: c.consumer_id.clone(),
        status,
        epistemic,
        citation: c.citation.clone(),
        check_id: c.check_id.clone(),
        failing_modes: failing,
        reason: reason.into(),
    }
}

/// Runs a pure read-only architectural intent investigation without mutating the decision.
pub fn investigate_decision(
    rec: &DecisionRecord,
    obs: &[WorkloadObservation],
) -> Result<IntentDebugReport, IntentDebugError> {
    validate_inputs(rec, obs)?;
    let t = rec.rationale.trim();
    let ok_rat = rec.source_citation.is_some() && !t.is_empty();
    let (rat_ep, sum) = if ok_rat { (Doc, t) } else { (Unk, "missing") };
    let pf: Vec<_> = rec.premises.iter().map(evaluate_premise).collect();
    let mut of: Vec<_> = rec.consumers.iter().map(|c| eval_ob(c, obs)).collect();
    let mut tr = Vec::with_capacity(obs.len());
    for o in obs {
        tr.push(ObservationTrace {
            observation: o.clone(),
            epistemic: Meas,
        });
        if !of
            .iter()
            .any(|f| obs_matches(o, &f.consumer_id, f.check_id.as_deref()))
        {
            let u = ConsumerObligation {
                consumer_id: o.consumer_id.clone(),
                check_id: Some(o.check_id.clone()),
                ..Default::default()
            };
            of.push(eval_ob(&u, obs));
        }
    }
    let blocked = of.iter().any(|x| x.status == Blocking) || pf.iter().any(|x| x.status == Holds);
    let mp = pf.is_empty() || pf.iter().any(|x| x.status == PU);
    let mo = of.is_empty() || of.iter().any(|x| x.status == UnknownUnverified);
    let missing = rat_ep == Unk || mp || mo;
    let (removal_assessment, verdict) = match (blocked, missing, rat_ep == Unk) {
        (true, _, true) => (BlockedByObligations, "rationale unknown; blocked"),
        (true, _, false) => (BlockedByObligations, "blocked by obligations"),
        (false, true, _) => (UncertainMissingEvidence, "rationale or evidence unknown"),
        (false, false, _) => (CandidateForHumanReview, "premises obsolete; ready"),
    };
    Ok(IntentDebugReport {
        decision_id: rec.decision_id.clone(),
        revision: rec.revision.clone(),
        human_amendment_required: true,
        rationale_epistemic: rat_ep,
        rationale_summary: sum.into(),
        verdict: verdict.into(),
        removal_assessment,
        premise_findings: pf,
        obligation_findings: of,
        traced_observations: tr,
    })
}
