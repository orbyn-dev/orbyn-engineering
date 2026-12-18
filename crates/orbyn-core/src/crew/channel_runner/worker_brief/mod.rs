//! Order 4 Slice D: a bounded worker context brief built at launch from existing records.
//!
//! The brief is data, never permissions. It names the worker's own ownership, allowed scope,
//! dependency facts, last verified result, observed changed paths, shared references, evidence
//! gaps, next action and lookup hints. Every section is bounded and every unavailable fact is a
//! closed code. Required worker instructions, proof instructions, restores, attachments and
//! selected history are untouched; the brief is additive and rebuilt at every launch.

use std::collections::BTreeSet;

use orbyn_contracts::{
    CrewBotConfig, CrewGoal, CrewGoalAttempt, CrewGoalPlan, CrewGoalStep, DelegationOrigin, Thread,
};
use serde_json::json;

use crate::app::Core;
use crate::crew::guard::redact;
use crate::util::sha256_hex;

use super::ActiveChannelBotRun;

mod facts;
mod sections;
#[cfg(test)]
mod tests;

use facts::{changes_section, evidence_gaps_section, next_action_section, shared_facts_section};
use sections::{dependency_sections, last_result_section};

pub(crate) const MAX_BRIEF_CHARS: usize = 4_000;
pub(crate) const MAX_BRIEF_LINES: usize = 80;
pub(crate) const BRIEF_STALE_LINE: &str = "brief_stale; dependency_changed; next_run_refreshes=1";

const MAX_DEPENDENCIES: usize = 12;
const MAX_OWNED_PATHS: usize = 32;
const MAX_CHANGED_PATHS: usize = 8;
const MAX_PATH_CHARS: usize = 200;
const MAX_TITLE_CHARS: usize = 120;
const MAX_SUMMARY_CHARS: usize = 200;
const HEAD_SHORT_CHARS: usize = 12;
const EVIDENCE_SHORT_CHARS: usize = 12;
const DIGEST_SHORT_CHARS: usize = 16;
const OWNERSHIP_CAP: usize = 350;
const SCOPE_CAP: usize = 500;
const DEPENDENCY_CAP: usize = 500;
const LAST_RESULT_CAP: usize = 500;
const CHANGES_CAP: usize = 350;
const SHARED_FACTS_CAP: usize = 400;
const GAPS_CAP: usize = 350;
const NEXT_ACTION_CAP: usize = 350;
const LOOKUP_CAP: usize = 250;

const LOOKUP: &str = "lookup: own files/git in this checkout; own recorded context via crew_restore_plan, crew_context_candidates, crew_restore_context; ask the lead through the task/result path (crew_delegate status where available); details outside your scope or another worker are not available here.";

/// What the launch could observe about this worker's previous runs on its own thread.
#[derive(Debug, Clone)]
pub(crate) enum Changes {
    /// No previous run exists for this worker; nothing was read or changed yet.
    NoneRecorded,
    /// Observed changed paths from this worker's own previous runs, newest first.
    Paths(Vec<String>),
    /// The observation could not be read; say so instead of guessing.
    Unavailable,
}

/// Everything the pure renderer needs; resolved by the launch path from existing records.
pub(crate) struct BriefInput<'a> {
    pub bot_id: &'a str,
    pub bot_name: &'a str,
    pub role: &'a str,
    pub task_id: &'a str,
    pub depth: u8,
    pub origin: &'a DelegationOrigin,
    pub goal: Option<&'a CrewGoal>,
    pub step_id: Option<&'a str>,
    pub owned_paths: &'a [String],
    pub target_repo: Option<&'a str>,
    pub worktree_isolated: bool,
    pub changes: Changes,
}

/// Render the default hard-bounded brief: at most 4,000 chars and 80 lines.
pub(crate) fn render(input: &BriefInput<'_>) -> String {
    render_with_budget(input, MAX_BRIEF_CHARS, MAX_BRIEF_LINES)
}

/// Render under a smaller test budget so omission ordering is exercised directly.
pub(crate) fn render_with_budget(
    input: &BriefInput<'_>,
    max_chars: usize,
    max_lines: usize,
) -> String {
    let step = input
        .step_id
        .and_then(|id| input.goal?.plan.steps.iter().find(|step| step.id == id));
    let current = current_head(input.goal, step);
    let dependency = dependency_digest_for(input.goal, step);
    let plan = input
        .goal
        .map(|goal| plan_digest(&goal.plan))
        .unwrap_or_default();
    let baseline = input
        .goal
        .map(|goal| goal.baseline_head.as_str())
        .unwrap_or("");
    let scope_hash = scope_digest(
        input.owned_paths,
        input.target_repo,
        input.worktree_isolated,
    );

    let ownership = ownership_section(input);
    let scope = allowed_scope_section(input);
    let deps = dependency_sections(input.goal, step);
    let last = last_result_section(input.goal, step, &current);
    let changes = changes_section(&input.changes);
    let shared = shared_facts_section(input.goal, step);
    let gaps = evidence_gaps_section(input, step, &current, &last, &deps);
    let next = next_action_section(input.goal, step);
    let lookup = fit(LOOKUP, LOOKUP_CAP);

    let mut shared_section = Some(shared);
    let mut changes_section = Some(changes);
    let mut last_section = Some(last.body.clone());
    let mut dependency_detail = deps.detail;
    // Details over their own cap are reduced before the budget loop; omitted is still ordered by OMISSION_ORDER.
    let mut omitted: Vec<&'static str> = Vec::new();
    if last.omitted_detail {
        omitted.push("last_verified_detail");
    }
    if !deps.detail && deps.had_detail {
        omitted.push("dependency_detail");
    }
    let mut include_shared = shared_section.is_some();
    let mut include_changes = changes_section.is_some();

    loop {
        let mut sections: Vec<String> = vec![
            ownership.clone(),
            scope.clone(),
            deps.render(dependency_detail),
        ];
        if let Some(body) = &last_section {
            sections.push(body.clone());
        }
        if let Some(body) = &changes_section {
            sections.push(body.clone());
        }
        if let Some(body) = &shared_section {
            sections.push(body.clone());
        }
        sections.push(gaps.clone());
        sections.push(next.clone());
        sections.push(lookup.clone());
        let block = assemble(
            &sections,
            &omitted,
            &dependency,
            &scope_hash,
            &plan,
            baseline,
        );
        let lines = block.lines().count();
        if block.chars().count() <= max_chars && lines <= max_lines {
            return block;
        }
        // Omit in the fixed order: shared_facts, changes_since_read, last_verified_detail,
        // dependency_detail. Step IDs and states are never omitted.
        if include_shared {
            shared_section = None;
            include_shared = false;
            if !omitted.contains(&"shared_facts") {
                omitted.push("shared_facts");
            }
            continue;
        }
        if include_changes {
            changes_section = None;
            include_changes = false;
            if !omitted.contains(&"changes_since_read") {
                omitted.push("changes_since_read");
            }
            continue;
        }
        if last_section.as_deref() != Some("last_result: last_result_unavailable;") {
            last_section = Some("last_result: last_result_unavailable;".to_owned());
            if !omitted.contains(&"last_verified_detail") {
                omitted.push("last_verified_detail");
            }
            continue;
        }
        if dependency_detail {
            dependency_detail = false;
            if !omitted.contains(&"dependency_detail") {
                omitted.push("dependency_detail");
            }
            continue;
        }
        // Required sections alone still exceed a deliberately tiny test budget. Return the
        // bounded required set rather than truncating instructions or dependency IDs.
        return block;
    }
}

const OMISSION_ORDER: [&str; 4] = [
    "shared_facts",
    "changes_since_read",
    "last_verified_detail",
    "dependency_detail",
];

/// The omitted attribute always lists codes in the documented order, even when a detail section
/// was reduced by its own cap before the budget loop ran.
fn ordered_omitted(omitted: &[&'static str]) -> Vec<&'static str> {
    let mut ordered: Vec<&'static str> = OMISSION_ORDER
        .iter()
        .copied()
        .filter(|code| omitted.contains(code))
        .collect();
    for code in omitted {
        if !ordered.contains(code) {
            ordered.push(code);
        }
    }
    ordered
}

fn assemble(
    sections: &[String],
    omitted: &[&'static str],
    dependency: &str,
    scope: &str,
    plan: &str,
    baseline: &str,
) -> String {
    let ordered = ordered_omitted(omitted);
    let digest = content_digest(sections, &ordered, dependency, scope, plan, baseline);
    let mut attrs = format!(
        "trust=\"data\" version=\"1\" digest=\"{digest}\" dependency-digest=\"{dependency}\""
    );
    if !ordered.is_empty() {
        attrs.push_str(&format!(" omitted=\"{}\"", ordered.join(",")));
    }
    let mut out = format!("<crew-worker-brief {attrs}>\n");
    for section in sections {
        out.push_str(section);
        out.push('\n');
    }
    out.push_str("</crew-worker-brief>");
    out
}

/// 16-hex sha256 display over `serde_json::to_vec` of sections, omitted, dependency, scope, plan and baseline; tests assert determinism/mutation, not fixed digests.
fn content_digest(
    sections: &[String],
    omitted: &[&'static str],
    dependency: &str,
    scope: &str,
    plan: &str,
    baseline: &str,
) -> String {
    let canonical = json!({
        "sections": sections,
        "omitted": omitted,
        "dependency_digest": dependency,
        "scope_digest": scope,
        "plan_digest": plan,
        "baseline_head": baseline,
    });
    sha256_hex(&serde_json::to_vec(&canonical).unwrap_or_default())[..DIGEST_SHORT_CHARS].to_owned()
}

fn plan_digest(plan: &CrewGoalPlan) -> String {
    sha256_hex(&serde_json::to_vec(plan).unwrap_or_default())
}

fn scope_digest(owned: &[String], target_repo: Option<&str>, isolated: bool) -> String {
    let mut paths: Vec<String> = owned.iter().filter_map(|p| safe_relative(p)).collect();
    paths.sort();
    paths.dedup();
    paths.truncate(MAX_OWNED_PATHS);
    let repo = target_repo.and_then(safe_relative);
    let canonical = json!({
        "owned_paths": paths,
        "target_repo": repo,
        "worktree_isolated": isolated,
    });
    sha256_hex(&serde_json::to_vec(&canonical).unwrap_or_default())
}

/// 16-hex sha256 display over plan digest (`serde_json::to_vec(plan)`), baseline head and every prerequisite attempt in plan `depends_on`/attempt order (task id, state, superseded, writer head, evidence digest); deterministic, changes on mutation, never cached.
pub(crate) fn dependency_digest(goal: &CrewGoal, step: &CrewGoalStep) -> String {
    let mut prerequisites: Vec<serde_json::Value> = Vec::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for dep in &step.depends_on {
        if !seen.insert(dep.as_str()) {
            continue;
        }
        let attempts: Vec<serde_json::Value> = goal
            .attempts
            .iter()
            .filter(|attempt| attempt.step_id == *dep)
            .map(|attempt| {
                json!({
                    "task_id": attempt.task_id,
                    "state": attempt.state,
                    "superseded": attempt.superseded_at.is_some(),
                    "writer_head": attempt.writer_head,
                    "evidence_digest": attempt.evidence.as_deref().map(|text| sha256_hex(text.as_bytes())),
                })
            })
            .collect();
        prerequisites.push(json!({"step": dep, "attempts": attempts}));
    }
    let canonical = json!({
        "plan_digest": plan_digest(&goal.plan),
        "baseline_head": goal.baseline_head,
        "prerequisites": prerequisites,
    });
    sha256_hex(&serde_json::to_vec(&canonical).unwrap_or_default())[..DIGEST_SHORT_CHARS].to_owned()
}

fn dependency_digest_for(goal: Option<&CrewGoal>, step: Option<&CrewGoalStep>) -> String {
    match (goal, step) {
        (Some(goal), Some(step)) => dependency_digest(goal, step),
        _ => sha256_hex(b"crew-worker-brief:no-goal-step")[..DIGEST_SHORT_CHARS].to_owned(),
    }
}

/// Parse the dependency digest attribute out of a worker prompt carrying a brief marker.
pub(crate) fn prompt_dependency_digest(prompt: &str) -> Option<&str> {
    let start = prompt.find("<crew-worker-brief ")?;
    let rest = &prompt[start..];
    let end = rest.find('>')?;
    let tag = &rest[..end];
    let marker = "dependency-digest=\"";
    let at = tag.find(marker)? + marker.len();
    let value = &tag[at..];
    let close = value.find('"')?;
    Some(&value[..close])
}

/// One bounded closed line when a running prompt's brief no longer matches current dependencies.
pub(crate) fn stale_notice(
    prompt: &str,
    goal: &CrewGoal,
    step: &CrewGoalStep,
) -> Option<&'static str> {
    let old = prompt_dependency_digest(prompt)?;
    (old != dependency_digest(goal, step)).then_some(BRIEF_STALE_LINE)
}

fn origin_label(origin: &DelegationOrigin) -> String {
    match origin {
        DelegationOrigin::Human => "Human".to_owned(),
        DelegationOrigin::ChiefOfStaff => "ChiefOfStaff".to_owned(),
        DelegationOrigin::Bot { bot_id } => format!("Bot:{}", clip(&redact(bot_id), 48)),
    }
}

fn safe_relative(path: &str) -> Option<String> {
    let normalized = path.trim().replace('\\', "/");
    let trimmed = normalized.trim_start_matches("./");
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_PATH_CHARS
        || trimmed.starts_with('/')
        || trimmed.contains(':')
        || trimmed.chars().any(char::is_control)
        || trimmed
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return None;
    }
    Some(redact(trimmed))
}

fn clip(value: &str, max: usize) -> String {
    let count = value.chars().count();
    if count <= max {
        return value.to_owned();
    }
    if max <= 3 {
        return value.chars().take(max).collect();
    }
    let mut out: String = value.chars().take(max - 3).collect();
    out.push_str("...");
    out
}

fn fit(value: &str, cap: usize) -> String {
    clip(value, cap)
}

fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn short(value: &str, max: usize) -> String {
    clip(value.trim(), max)
}

fn current_head(goal: Option<&CrewGoal>, step: Option<&CrewGoalStep>) -> String {
    let Some(goal) = goal else {
        return String::new();
    };
    if let Some(step) = step {
        let relevant: BTreeSet<&str> = step
            .depends_on
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(step.id.as_str()))
            .collect();
        if let Some(head) = goal
            .attempts
            .iter()
            .rev()
            .find(|attempt| {
                attempt.superseded_at.is_none()
                    && attempt.writer_head.is_some()
                    && relevant.contains(attempt.step_id.as_str())
            })
            .and_then(|attempt| attempt.writer_head.clone())
        {
            return head;
        }
    }
    goal.baseline_head.clone()
}

/// Work/check/review steps downstream of (and including) one step in the stored plan.
fn affected_steps(plan: &CrewGoalPlan, id: &str) -> BTreeSet<String> {
    let mut reached = BTreeSet::from([id.to_owned()]);
    loop {
        let before = reached.len();
        for step in &plan.steps {
            if step
                .depends_on
                .iter()
                .any(|dep| reached.contains(dep.as_str()))
            {
                reached.insert(step.id.clone());
            }
        }
        if reached.len() == before {
            return reached;
        }
    }
}

fn ownership_section(input: &BriefInput<'_>) -> String {
    let (goal_id, step_line) = match (input.goal, input.step_id) {
        (Some(goal), Some(step_id)) => {
            let step = goal.plan.steps.iter().find(|s| s.id == step_id);
            let kind = step
                .map(|s| short(&redact(&s.kind), 16))
                .unwrap_or_else(|| "unknown".into());
            let title = step
                .map(|s| clip(&one_line(&redact(&s.title)), MAX_TITLE_CHARS))
                .unwrap_or_default();
            let acceptance =
                sha256_hex(goal.plan.acceptance.as_bytes())[..EVIDENCE_SHORT_CHARS].to_owned();
            (
                short(&redact(&goal.id), 48),
                format!(
                    "step={} kind={kind} title=\"{title}\" acceptance_sha={acceptance}",
                    short(&redact(step_id), 48)
                ),
            )
        }
        _ => ("none".to_owned(), "no_goal_step".to_owned()),
    };
    let body = format!(
        "ownership: bot={} (@{}) role={} task={} depth={} origin={} goal={} {}",
        clip(&one_line(&redact(input.bot_name)), 48),
        short(&redact(input.bot_id), 40),
        short(&redact(input.role), 24),
        short(&redact(input.task_id), 48),
        input.depth,
        origin_label(input.origin),
        goal_id,
        step_line,
    );
    fit(&body, OWNERSHIP_CAP)
}

fn allowed_scope_section(input: &BriefInput<'_>) -> String {
    let mut paths: Vec<String> = input
        .owned_paths
        .iter()
        .filter_map(|p| safe_relative(p))
        .collect();
    paths.sort();
    paths.dedup();
    let total = paths.len();
    paths.truncate(MAX_OWNED_PATHS);
    let repo = input.target_repo.and_then(safe_relative);
    let mode = if input.worktree_isolated {
        "isolated_worktree"
    } else {
        "project_checkout"
    };
    let mut body = format!(
        "allowed_scope: paths=[{}] target_repo={} checkout={} lease=service_enforced",
        paths.join(", "),
        repo.as_deref()
            .map(|r| clip(r, 120))
            .unwrap_or_else(|| "none".into()),
        mode,
    );
    if total > paths.len() {
        body.push_str(&format!(" paths_truncated={}", total - paths.len()));
    }
    fit(&body, SCOPE_CAP)
}

/// Resolve current records at worker launch and render the brief that is appended to the
/// existing worker prompt. The dependency digest is rebuilt here on every launch; nothing is
/// persisted or cached.
pub(crate) fn launch_brief(
    core: &Core,
    parent: &Thread,
    active: &ActiveChannelBotRun,
    bot_cfg: &CrewBotConfig,
    reusable_child: Option<&Thread>,
    target_repo: Option<&str>,
) -> String {
    let goal = core.store.crew_goal(&parent.id).ok().flatten();
    let step_id = goal.as_ref().and_then(|goal| {
        goal.attempts
            .iter()
            .find(|attempt| attempt.task_id == active.task_id)
            .map(|attempt| attempt.step_id.clone())
    });
    let changes = match reusable_child {
        Some(child)
            if core
                .store
                .project(&child.project_id)
                .is_ok_and(|project| project.trusted) =>
        {
            let paths = crate::crew::scope_hints::observed_changed_paths(&core.store, child);
            if paths.is_empty() {
                Changes::NoneRecorded
            } else {
                Changes::Paths(paths)
            }
        }
        Some(_) => Changes::Unavailable,
        None => Changes::NoneRecorded,
    };
    let role = format!("{:?}", bot_cfg.role);
    let input = BriefInput {
        bot_id: &bot_cfg.id,
        bot_name: &bot_cfg.name,
        role: &role,
        task_id: &active.task_id,
        depth: active.depth,
        origin: &active.origin,
        goal: goal.as_ref(),
        step_id: step_id.as_deref(),
        owned_paths: &active.owned_paths,
        target_repo,
        worktree_isolated: active.worktree_isolated,
        changes,
    };
    render(&input)
}

/// Append one bounded closed line to a worker's turn context when the prompt's brief no longer
/// matches current dependencies. No state change, no run start and no forced retry.
pub(crate) fn note_stale_brief(
    core: &Core,
    context: &mut Option<String>,
    run: &ActiveChannelBotRun,
    prompt: &str,
) {
    let Ok(Some(goal)) = core.store.crew_goal(&run.parent_thread_id) else {
        return;
    };
    let Some(step) = goal
        .attempts
        .iter()
        .find(|attempt| attempt.task_id == run.task_id)
        .and_then(|attempt| {
            goal.plan
                .steps
                .iter()
                .find(|step| step.id == attempt.step_id)
        })
    else {
        return;
    };
    if let Some(line) = stale_notice(prompt, &goal, step) {
        let text = context.get_or_insert_with(String::new);
        text.push('\n');
        text.push_str(line);
    }
}
