use super::*;

#[derive(Clone)]
pub(super) struct DepView {
    pub(super) step_id: String,
    pub(super) state: &'static str,
    pub(super) writer: Option<String>,
    pub(super) evidence: Option<String>,
    pub(super) verified: Option<String>,
    pub(super) blocked: bool,
}

pub(super) struct DependencySections {
    pub(super) views: Vec<DepView>,
    pub(super) over_limit: usize,
    pub(super) had_detail: bool,
    pub(super) detail: bool,
    pub(super) code: Option<&'static str>,
}

impl DependencySections {
    pub(super) fn render(&self, detail: bool) -> String {
        if let Some(code) = self.code {
            return format!("dependencies: {code};");
        }
        if self.views.is_empty() {
            return "dependencies: none;".to_owned();
        }
        let mut base: Vec<String> = Vec::new();
        let mut blocked: Vec<String> = Vec::new();
        for view in &self.views {
            if detail {
                let mut item = format!("{}:{}", view.step_id, view.state);
                if let Some(writer) = &view.writer {
                    item.push_str(&format!(" writer={writer}"));
                }
                if let Some(evidence) = &view.evidence {
                    item.push_str(&format!(" evidence={evidence}"));
                }
                if let Some(verified) = &view.verified {
                    item.push_str(&format!(" verified=\"{verified}\""));
                }
                if view.blocked {
                    item.push_str(&format!(" blocked_by:{}", view.step_id));
                }
                base.push(item);
            } else {
                // IDs/states are intentionally kept even when a pathological dependency base
                // exceeds DEPENDENCY_CAP; the total brief stays under 4,000 for normal plans.
                base.push(format!("{}:{}", view.step_id, view.state));
                if view.blocked {
                    blocked.push(view.step_id.clone());
                }
            }
        }
        let mut body = format!("dependencies: {}", base.join("; "));
        if !blocked.is_empty() {
            body.push_str("; blocked_by:");
            body.push_str(&blocked.join(","));
        }
        if self.over_limit > 0 {
            body.push_str(&format!("; dependency_over_limit={}", self.over_limit));
        }
        body
    }
}

pub(super) fn dependency_sections(
    goal: Option<&CrewGoal>,
    step: Option<&CrewGoalStep>,
) -> DependencySections {
    let Some(goal) = goal else {
        return DependencySections {
            views: Vec::new(),
            over_limit: 0,
            had_detail: false,
            detail: false,
            code: Some("no_goal_step"),
        };
    };
    let Some(step) = step else {
        return DependencySections {
            views: Vec::new(),
            over_limit: 0,
            had_detail: false,
            detail: false,
            code: Some("dependency_unavailable"),
        };
    };
    let mut ids: Vec<&str> = Vec::new();
    for dep in &step.depends_on {
        if !ids.contains(&dep.as_str()) {
            ids.push(dep.as_str());
        }
    }
    let over_limit = ids.len().saturating_sub(MAX_DEPENDENCIES);
    ids.truncate(MAX_DEPENDENCIES);
    let views: Vec<DepView> = ids
        .into_iter()
        .map(|step_id| dep_view(goal, step_id))
        .collect();
    let detail_body = DependencySections {
        views: views.clone(),
        over_limit,
        had_detail: true,
        detail: true,
        code: None,
    }
    .render(true);
    let had_detail = true;
    let detail = detail_body.chars().count() <= DEPENDENCY_CAP;
    DependencySections {
        views,
        over_limit,
        had_detail,
        detail,
        code: None,
    }
}

fn dep_view(goal: &CrewGoal, step_id: &str) -> DepView {
    let current: Vec<&CrewGoalAttempt> = goal
        .attempts
        .iter()
        .filter(|attempt| attempt.step_id == step_id && attempt.superseded_at.is_none())
        .collect();
    let passed = current
        .iter()
        .rev()
        .find(|a| a.state == "succeeded")
        .copied();
    let latest = passed.or_else(|| current.last().copied());
    let state = if passed.is_some() {
        "passed"
    } else {
        match latest.map(|a| a.state.as_str()) {
            Some("running") => "running",
            Some("queued") => "queued",
            Some("failed" | "cancelled" | "interrupted") => "failed",
            Some(_) => "failed",
            None => "missing",
        }
    };
    let attempt = latest;
    let writer = attempt
        .and_then(|a| a.writer_head.as_deref())
        .map(|head| short(head, HEAD_SHORT_CHARS));
    let evidence_digest = attempt
        .and_then(|a| a.evidence.as_deref())
        .map(|text| sha256_hex(text.as_bytes())[..EVIDENCE_SHORT_CHARS].to_owned());
    let verified = attempt.and_then(|a| {
        a.evidence
            .as_deref()
            .and_then(|text| text.lines().next())
            .filter(|line| line.starts_with("Verified HEAD "))
            .map(|line| clip(&one_line(&redact(line)), 80))
    });
    DepView {
        step_id: short(&redact(step_id), 48),
        state,
        writer,
        evidence: evidence_digest,
        verified,
        blocked: state != "passed",
    }
}

pub(super) struct LastResult {
    pub(super) body: String,
    pub(super) available: bool,
    pub(super) omitted_detail: bool,
}

pub(super) fn last_result_section(
    goal: Option<&CrewGoal>,
    step: Option<&CrewGoalStep>,
    current: &str,
) -> LastResult {
    let Some(goal) = goal else {
        return LastResult {
            body: "last_result: last_result_unavailable; writer_tip=none;".to_owned(),
            available: false,
            omitted_detail: false,
        };
    };
    let writer_tip = if current.is_empty() {
        "none".to_owned()
    } else {
        short(current, HEAD_SHORT_CHARS)
    };
    let own = step.and_then(|step| {
        goal.attempts.iter().rev().find(|attempt| {
            attempt.step_id == step.id
                && attempt.state == "succeeded"
                && attempt.superseded_at.is_none()
        })
    });
    let global = own.or_else(|| {
        let step = step?;
        let affected = affected_steps(&goal.plan, &step.id);
        goal.attempts.iter().rev().find(|attempt| {
            attempt.state == "succeeded"
                && attempt.superseded_at.is_none()
                && affected.contains(attempt.step_id.as_str())
                && matches!(
                    goal.plan
                        .steps
                        .iter()
                        .find(|s| s.id == attempt.step_id)
                        .map(|s| s.kind.as_str()),
                    Some("check" | "review")
                )
        })
    });
    let Some(attempt) = global else {
        return LastResult {
            body: format!("last_result: last_result_unavailable; writer_tip={writer_tip};"),
            available: false,
            omitted_detail: false,
        };
    };
    let step_id = short(&redact(&attempt.step_id), 48);
    let writer = attempt
        .writer_head
        .as_deref()
        .map(|head| short(head, HEAD_SHORT_CHARS))
        .unwrap_or_else(|| "none".into());
    let evidence = attempt.evidence.as_deref().unwrap_or("");
    let first = evidence.lines().next().unwrap_or("");
    let full = if let Some(head) = first.strip_prefix("Verified HEAD ") {
        let head = head.trim();
        let summary = evidence.lines().skip(1).collect::<Vec<_>>().join(" ");
        let summary = clip(&one_line(&redact(summary.trim())), MAX_SUMMARY_CHARS);
        let stale = !current.is_empty() && head != current;
        format!(
            "last_result: verified={} step={} writer={} stale={} summary=\"{}\";",
            short(&redact(head), HEAD_SHORT_CHARS),
            step_id,
            writer,
            if stale { "yes" } else { "no" },
            if summary.is_empty() { "-" } else { &summary },
        )
    } else {
        let summary = clip(&one_line(&redact(first.trim())), MAX_SUMMARY_CHARS);
        format!(
            "last_result: step={} state=succeeded writer={} summary=\"{}\";",
            step_id,
            writer,
            if summary.is_empty() { "-" } else { &summary },
        )
    };
    if full.chars().count() <= LAST_RESULT_CAP {
        return LastResult {
            body: full,
            available: true,
            omitted_detail: false,
        };
    }
    LastResult {
        body: format!("last_result: last_result_unavailable; writer_tip={writer_tip};"),
        available: false,
        omitted_detail: true,
    }
}
