use super::*;
use crate::crew::channel_runner::build_worker_prompt;

mod long;
use orbyn_contracts::{BotEffort, CrewBotConfig, CrewBotRole, CrewGoal};
use serde_json::{Value, json};

fn plan(steps: Value) -> Value {
    json!({
        "objective": "Correct CSV account dates",
        "acceptance": "Account midnight is respected in every export",
        "delivery": "patch",
        "steps": steps
    })
}

fn patch_steps() -> Value {
    json!([
        {"id":"prep","title":"Prepare fixtures","kind":"work","depends_on":[]},
        {"id":"dates","title":"Correct account dates","kind":"work","depends_on":["prep"]},
        {"id":"verify","title":"Run the date tests","kind":"check","depends_on":["dates"]},
        {"id":"review","title":"Review the date change","kind":"review","depends_on":["dates"]}
    ])
}

fn attempt(
    step: &str,
    task: &str,
    state: &str,
    evidence: Option<&str>,
    writer: Option<&str>,
    superseded: bool,
) -> Value {
    json!({
        "task_id": task,
        "step_id": step,
        "bot_id": "builder",
        "bot_name": "Builder",
        "reason": "This worker owns the step.",
        "state": state,
        "queued_at": "2026-01-01T00:00:00Z",
        "evidence": evidence,
        "superseded_at": if superseded { Some("2026-01-02T00:00:00Z") } else { None },
        "writer_head": writer,
    })
}

fn goal(plan: Value, attempts: Vec<Value>) -> CrewGoal {
    serde_json::from_value(json!({
        "id": "goal-123",
        "plan": plan,
        "baseline_head": "1111111111111111111111111111111111111111",
        "baseline_branch": null,
        "checks": [],
        "origin": null,
        "state": "active",
        "attempts": attempts,
        "created_at": "2026-01-01T00:00:00Z",
        "updated_at": "2026-01-01T00:00:00Z",
        "summary": null,
    }))
    .unwrap()
}

fn verified_goal() -> CrewGoal {
    goal(
        plan(patch_steps()),
        vec![
            attempt(
                "prep",
                "task-prep",
                "succeeded",
                Some("RESULT: DONE\nfixtures ready"),
                Some("head-1"),
                false,
            ),
            attempt("dates", "task-dates", "queued", None, None, false),
            attempt(
                "verify",
                "task-verify",
                "succeeded",
                Some("Verified HEAD head-1\nall date tests passed"),
                None,
                false,
            ),
            attempt(
                "review",
                "task-review",
                "succeeded",
                Some("Verified HEAD head-1\napproved"),
                None,
                false,
            ),
        ],
    )
}

fn bot() -> CrewBotConfig {
    CrewBotConfig {
        id: "builder".into(),
        name: "Builder".into(),
        role: CrewBotRole::Builder,
        provider: "alpha".into(),
        model: "default".into(),
        effort: BotEffort::Default,
        ..Default::default()
    }
}

fn origin() -> DelegationOrigin {
    DelegationOrigin::ChiefOfStaff
}

fn owned() -> Vec<String> {
    vec![
        "src/dates.rs".into(),
        "tests/dates.rs".into(),
        "./src/utils.rs".into(),
    ]
}

fn input<'a>(
    goal: Option<&'a CrewGoal>,
    step_id: Option<&'a str>,
    owned: &'a [String],
    changes: Changes,
    origin: &'a DelegationOrigin,
) -> BriefInput<'a> {
    BriefInput {
        bot_id: "builder",
        bot_name: "Builder",
        role: "Builder",
        task_id: "task-dates",
        depth: 1,
        origin,
        goal,
        step_id,
        owned_paths: owned,
        target_repo: Some("packages/app"),
        worktree_isolated: true,
        changes,
    }
}

fn rendered(goal: Option<&CrewGoal>, step: Option<&str>, changes: Changes) -> String {
    let owned = owned();
    let origin = origin();
    render(&input(goal, step, &owned, changes, &origin))
}

#[test]
fn brief_has_bounded_truthful_sections_and_deterministic_digest() {
    let goal = verified_goal();
    let brief = rendered(Some(&goal), Some("dates"), Changes::NoneRecorded);
    assert!(brief.starts_with("<crew-worker-brief trust=\"data\" version=\"1\" digest=\""));
    assert!(brief.contains("dependency-digest=\""));
    assert!(brief.contains("ownership: bot=Builder (@builder) role=Builder task=task-dates depth=1 origin=ChiefOfStaff goal=goal-123 step=dates kind=work"));
    assert!(brief.contains("allowed_scope: paths=[src/dates.rs, src/utils.rs, tests/dates.rs] target_repo=packages/app checkout=isolated_worktree lease=service_enforced"));
    assert!(brief.contains("dependencies: prep:passed writer=head-1 evidence="));
    assert!(brief.contains(
        "last_result: verified=head-1 step=review writer=none stale=no summary=\"approved\";"
    ));
    assert!(
        brief.contains(
            "shared_facts: refs_only goal=goal-123 baseline=111111111... evidence_refs=prep:"
        ),
        "shared facts mismatch: {brief}"
    );
    assert!(brief.contains("changes_since_read: none_recorded;"));
    assert!(brief.contains("next_action: work step dates: implement within owned scope; end with RESULT: DONE only if complete and tests pass, else RESULT: BLOCKED"));
    assert!(brief.contains("lookup: own files/git in this checkout"));
    assert!(
        brief.chars().count() <= MAX_BRIEF_CHARS,
        "{} chars",
        brief.chars().count()
    );
    assert!(brief.lines().count() <= MAX_BRIEF_LINES);
    assert_eq!(
        brief,
        rendered(Some(&goal), Some("dates"), Changes::NoneRecorded)
    );
    let dates = goal.plan.steps.iter().find(|s| s.id == "dates").unwrap();
    let expected = dependency_digest(&goal, dates);
    assert_eq!(prompt_dependency_digest(&brief), Some(expected.as_str()));
}

#[test]
fn dependency_mutation_changes_digest_and_brief_then_stale_notice_tracks_it() {
    let original = verified_goal();
    let mut changed = original.clone();
    let prep = changed
        .attempts
        .iter_mut()
        .find(|attempt| attempt.step_id == "prep")
        .unwrap();
    prep.writer_head = Some("head-2".into());
    prep.evidence = Some("RESULT: DONE\nfixtures ready again".into());
    let dates = changed.plan.steps.iter().find(|s| s.id == "dates").unwrap();
    let old_digest = dependency_digest(&original, dates);
    let new_digest = dependency_digest(&changed, dates);
    assert_ne!(old_digest, new_digest);
    let old_brief = rendered(Some(&original), Some("dates"), Changes::NoneRecorded);
    let new_brief = rendered(Some(&changed), Some("dates"), Changes::NoneRecorded);
    assert_ne!(old_brief, new_brief);
    assert!(new_brief.contains("writer=head-2"));
    assert_eq!(
        prompt_dependency_digest(&old_brief),
        Some(old_digest.as_str())
    );
    assert_eq!(
        prompt_dependency_digest(&new_brief),
        Some(new_digest.as_str())
    );
    assert_eq!(
        stale_notice(&old_brief, &changed, dates),
        Some(BRIEF_STALE_LINE)
    );
    assert_eq!(stale_notice(&new_brief, &changed, dates), None);
    assert!(new_brief.contains("stale=yes"));
    assert!(new_brief.contains("evidence_stale:verify"));
    assert!(new_brief.contains("evidence_stale:review"));
    // A superseded prerequisite attempt also changes the digest.
    let mut superseded = changed.clone();
    if let Some(prep) = superseded.attempts.iter_mut().find(|a| a.step_id == "prep") {
        prep.superseded_at = Some("2026-01-03T00:00:00Z".into());
    }
    assert_ne!(new_digest, dependency_digest(&superseded, dates));
}

#[test]
fn restricted_sibling_secret_and_host_paths_never_enter_the_brief() {
    let steps = json!([
        {"id":"secret","title":"Private sibling work","kind":"work","depends_on":[]},
        {"id":"dates","title":"Correct account dates","kind":"work","depends_on":[]},
        {"id":"verify","title":"Run the date tests","kind":"check","depends_on":["dates"]},
        {"id":"review","title":"Review the date change","kind":"review","depends_on":["dates"]}
    ]);
    let goal = goal(
        plan(steps),
        vec![
            attempt(
                "secret",
                "task-secret",
                "succeeded",
                Some(
                    "PRIVATE_MARKER_DO_NOT_LEAK AKIAABCDEFGHIJKLMNOP /Users/alice/private/secret.txt",
                ),
                Some("secret-head"),
                false,
            ),
            attempt("dates", "task-dates", "queued", None, None, false),
        ],
    );
    let owned = vec![
        "src/dates.rs".into(),
        "/Users/alice/private/secret.txt".into(),
        "../outside".into(),
    ];
    let origin = origin();
    let changes = Changes::Paths(vec![
        "src/dates.rs".into(),
        "/Users/alice/private/other.txt".into(),
        "src/../escape.rs".into(),
    ]);
    let brief = render(&input(Some(&goal), Some("dates"), &owned, changes, &origin));
    let prompt = format!(
        "{}\n\n{}",
        build_worker_prompt(&bot(), "task-dates", 1, "Fix the dates."),
        brief
    );
    for forbidden in [
        "PRIVATE_MARKER_DO_NOT_LEAK",
        "AKIAABCDEFGHIJKLMNOP",
        "secret-head",
        "/Users/",
        "../outside",
        "escape.rs",
        "task-secret",
        "Private sibling work",
    ] {
        assert!(!prompt.contains(forbidden), "leaked {forbidden}: {prompt}");
    }
    assert!(brief.contains("src/dates.rs"));
    assert!(brief.contains("goal=goal-123 baseline="));
    assert!(brief.contains("board=none"));
    assert!(brief.contains("shared_facts: refs_only"));
    // Evidence gaps intentionally scan every plan step and may name sibling step IDs only;
    // no sibling title, task, prompt, evidence body, path or head enters the brief.
    assert!(brief.contains("missing_check_evidence:secret"), "{brief}");
    assert!(!brief.contains("Private sibling work"));
    assert!(!brief.contains("secret-head"));
}

#[test]
fn unavailable_facts_use_closed_codes_and_no_false_verification() {
    let no_goal = rendered(None, None, Changes::Unavailable);
    for code in [
        "no_goal_step",
        "evidence_none",
        "last_result_unavailable",
        "changes_unavailable",
        "shared_facts_unavailable",
        "dependencies: no_goal_step;",
        "next_action: no_goal_step",
    ] {
        assert!(no_goal.contains(code), "missing {code}: {no_goal}");
    }
    assert!(!no_goal.contains("verified="));
    assert!(!no_goal.contains("last_result: verified"));

    let no_attempts = goal(plan(patch_steps()), Vec::new());
    let brief = rendered(Some(&no_attempts), Some("dates"), Changes::NoneRecorded);
    assert!(brief.contains("dependencies: prep:missing"), "{brief}");
    assert!(brief.contains("blocked_by:prep"), "{brief}");
    assert!(brief.contains("evidence_none"), "{brief}");
    assert!(brief.contains("last_result_unavailable"), "{brief}");
    assert!(!brief.contains("verified="));

    let missing_step = rendered(Some(&no_attempts), None, Changes::NoneRecorded);
    assert!(
        missing_step.contains("dependencies: dependency_unavailable;"),
        "{missing_step}"
    );
    assert!(missing_step.contains("no_goal_step"), "{missing_step}");
    // Goal present, step absent: no goal-step instruction is appended; the task prompt wins.
    assert!(
        missing_step.contains(
            "next_action: no_goal_step: follow the task prompt; the task prompt is authoritative (no goal step is appended for this task);"
        ),
        "{missing_step}"
    );
    assert!(
        !missing_step.contains("follow the appended goal-step instruction"),
        "{missing_step}"
    );
}

#[test]
fn omission_order_is_fixed_and_never_drops_dependency_ids_or_required_sections() {
    let goal = verified_goal();
    let owned = owned();
    let origin = origin();
    let input = input(
        Some(&goal),
        Some("dates"),
        &owned,
        Changes::Paths(vec!["src/dates.rs".into()]),
        &origin,
    );
    let full = render(&input);
    let full_len = full.chars().count();
    let floor = render_with_budget(&input, 500, 80);
    let floor_len = floor.chars().count();
    let mut first: Vec<&'static str> = Vec::new();
    for budget in (floor_len..full_len).rev() {
        let block = render_with_budget(&input, budget, 80);
        let omitted_attr = block
            .split("omitted=\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .unwrap_or("");
        for code in [
            "shared_facts",
            "changes_since_read",
            "last_verified_detail",
            "dependency_detail",
        ] {
            if omitted_attr.split(',').any(|part| part == code) && !first.contains(&code) {
                first.push(code);
            }
        }
        assert!(
            block.contains("dependencies: prep:passed"),
            "IDs/state dropped at {budget}: {block}"
        );
        assert!(block.contains("ownership:"));
        assert!(block.contains("allowed_scope:"));
        assert!(block.contains("evidence_gaps:"));
        assert!(block.contains("next_action:"));
        assert!(block.contains("lookup:"));
        assert!(block.contains("dependency-digest=\""));
    }
    assert_eq!(
        first,
        vec![
            "shared_facts",
            "changes_since_read",
            "last_verified_detail",
            "dependency_detail"
        ],
        "omission order drifted: {first:?}"
    );
    assert!(!full.contains("omitted=\""));
    assert!(full.contains("last_result: verified=head-1"));
    assert!(full.contains("dependencies: prep:passed writer=head-1"));
    let after_detail = render_with_budget(&input, floor_len + 250, 80);
    assert!(after_detail.contains("omitted=\""));
}
