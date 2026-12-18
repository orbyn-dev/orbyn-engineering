use super::*;

#[test]
fn pre_omitted_details_keep_fixed_code_order_and_dependency_ids() {
    let goal = long_goal();
    let owned: Vec<String> = (0..32)
        .map(|i| format!("crates/orbyn-core/src/crew/very/long/path/number-{i:02}/module.rs"))
        .collect();
    let changes: Vec<String> = (0..32)
        .map(|i| format!("crates/orbyn-core/src/crew/very/long/path/number-{i:02}/changed.rs"))
        .collect();
    let origin = origin();
    let input = input(
        Some(&goal),
        Some("dates"),
        &owned,
        Changes::Paths(changes),
        &origin,
    );
    let full = render(&input);
    // The 12-dependency detail exceeds its cap and is reduced before the budget loop records it.
    assert!(
        full.contains("omitted=\"dependency_detail\""),
        "long dependency detail should be pre-omitted: {full}"
    );
    assert!(full.chars().count() <= MAX_BRIEF_CHARS);
    for budget in [2500usize, 2200] {
        let block = render_with_budget(&input, budget, 80);
        let attr = block
            .split("omitted=\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .unwrap_or("");
        let codes: Vec<&str> = attr.split(',').filter(|c| !c.is_empty()).collect();
        let pos = |code: &str| codes.iter().position(|c| *c == code);
        assert!(pos("shared_facts").is_some(), "budget {budget}: {block}");
        assert!(
            pos("dependency_detail").is_some(),
            "budget {budget}: {block}"
        );
        assert!(
            pos("shared_facts") < pos("dependency_detail"),
            "fixed order violated at {budget}: {codes:?}"
        );
        if let Some(changes_at) = pos("changes_since_read") {
            assert!(
                pos("shared_facts") < Some(changes_at)
                    && Some(changes_at) < pos("dependency_detail"),
                "fixed order violated at {budget}: {codes:?}"
            );
        }
        // IDs/states and required sections survive even when details are pre-omitted.
        assert!(block.contains("dependencies: dependency-step-00-with-a-long-name:passed"));
        assert!(block.contains("ownership:"));
        assert!(block.contains("allowed_scope:"));
        assert!(block.contains("evidence_gaps:"));
        assert!(block.contains("next_action:"));
        assert!(block.contains("lookup:"));
        assert!(block.contains("dependency-digest=\""));
        assert!(
            block.chars().count() <= budget,
            "budget {budget}: {} chars",
            block.chars().count()
        );
    }
}

fn long_goal() -> CrewGoal {
    let mut steps: Vec<Value> = Vec::new();
    for i in 0..12 {
        steps.push(json!({
            "id": format!("dependency-step-{i:02}-with-a-long-name"),
            "title": format!("Prepare long dependency record {i}"),
            "kind": "work",
            "depends_on": []
        }));
    }
    let mut deps: Vec<String> = (0..12)
        .map(|i| format!("dependency-step-{i:02}-with-a-long-name"))
        .collect();
    deps.sort();
    steps.push(json!({
        "id": "dates",
        "title": "Correct account dates",
        "kind": "work",
        "depends_on": deps
    }));
    steps.push(json!({
        "id": "verify",
        "title": "Run the date tests",
        "kind": "check",
        "depends_on": ["dates"]
    }));
    steps.push(json!({
        "id": "review",
        "title": "Review the date change",
        "kind": "review",
        "depends_on": ["dates"]
    }));
    let mut attempts: Vec<Value> = Vec::new();
    for i in 0..12 {
        attempts.push(attempt(
            &format!("dependency-step-{i:02}-with-a-long-name"),
            &format!("task-dep-{i:02}"),
            "succeeded",
            Some(&format!(
                "RESULT: DONE\nlong dependency evidence line {i} {}",
                "detail ".repeat(40)
            )),
            Some(&format!("head-{i:02}-abcdef")),
            false,
        ));
    }
    attempts.push(attempt("dates", "task-dates", "queued", None, None, false));
    attempts.push(attempt(
        "verify",
        "task-verify",
        "succeeded",
        Some("Verified HEAD 2222222222222222222222222222222222222222\nlong check evidence"),
        None,
        false,
    ));
    attempts.push(attempt(
        "review",
        "task-review",
        "succeeded",
        Some("Verified HEAD 2222222222222222222222222222222222222222\nlong review evidence"),
        None,
        false,
    ));
    let mut g = goal(
        json!({
            "objective": format!("Correct CSV account dates {}", "objective detail ".repeat(4)),
            "acceptance": format!("Account midnight is respected {}", "acceptance detail ".repeat(80)),
            "delivery": "patch",
            "steps": steps
        }),
        attempts,
    );
    g.baseline_head = "2222222222222222222222222222222222222222".into();
    g
}

#[test]
fn long_project_fixture_measures_bounded_brief_against_long_chief_prompt() {
    let g = long_goal();
    let owned: Vec<String> = (0..32)
        .map(|i| format!("crates/orbyn-core/src/crew/very/long/path/number-{i:02}/module.rs"))
        .collect();
    let changes: Vec<String> = (0..32)
        .map(|i| format!("crates/orbyn-core/src/crew/very/long/path/number-{i:02}/changed.rs"))
        .collect();
    let origin = origin();
    let brief_input = input(
        Some(&g),
        Some("dates"),
        &owned,
        Changes::Paths(changes),
        &origin,
    );
    let brief = render(&brief_input);
    let brief_chars = brief.chars().count();
    let brief_lines = brief.lines().count();
    assert!(brief_chars <= MAX_BRIEF_CHARS, "brief {brief_chars} chars");
    assert!(brief_lines <= MAX_BRIEF_LINES, "brief {brief_lines} lines");

    let project_instructions = "Project instructions: keep CSV dates in UTC; run the full date suite before claiming completion.";
    let skill_checks =
        "Selected skill checks: date-boundary property test; no floating local time.";
    let proof = "Goal step dates. Do not publish, merge or delegate. Report evidence and your local commit for integration. End with RESULT: DONE only if the work succeeded, otherwise RESULT: BLOCKED.";
    let long_facts = format!(
        "Dependency facts and evidence copied by the Chief today: {} paths: {}",
        "dependency evidence detail; ".repeat(500),
        owned.join(", ")
    );
    // Current-style baseline: the long Chief prompt carries the facts, and the required project
    // instructions/skill checks/proof appear exactly once (same required blocks as the new prompt).
    let baseline = format!(
        "{}\n\n{}\n\n{}\n\n{}",
        build_worker_prompt(&bot(), "task-dates", 1, &long_facts),
        project_instructions,
        skill_checks,
        proof
    );
    let new = format!(
        "{}\n\n{}\n\n{}\n\n{}\n\n{}",
        build_worker_prompt(
            &bot(),
            "task-dates",
            1,
            "Implement the corrected date logic in owned scope."
        ),
        project_instructions,
        skill_checks,
        proof,
        brief
    );
    let baseline_chars = baseline.chars().count();
    let new_chars = new.chars().count();
    let estimate = |chars: usize| chars.div_ceil(4);
    eprintln!(
        "D1 measurement: baseline_chars={baseline_chars} baseline_est_tokens={} brief_chars={brief_chars} brief_lines={brief_lines} new_chars={new_chars} new_est_tokens={} saved_chars={} saved_est_tokens={}",
        estimate(baseline_chars),
        estimate(new_chars),
        baseline_chars - new_chars,
        estimate(baseline_chars) - estimate(new_chars),
    );
    assert!(
        new_chars < baseline_chars,
        "baseline {baseline_chars} new {new_chars}"
    );
    assert!(estimate(new_chars) < estimate(baseline_chars));
    // Both prompts carry each required block exactly once: the comparison is single-count.
    for required in [
        "Project instructions: keep CSV dates in UTC",
        "Selected skill checks: date-boundary property test",
        "Goal step dates. Do not publish, merge or delegate.",
    ] {
        assert_eq!(baseline.matches(required).count(), 1, "baseline {required}");
        assert_eq!(new.matches(required).count(), 1, "new {required}");
    }
    assert!(new.contains("<crew-worker-brief trust=\"data\" version=\"1\" digest=\""));
    assert!(new.contains("dependency-digest=\""));
    assert!(new.contains("dependencies: dependency-step-00-with-a-long-name:passed"));
    assert!(new.contains("crates/orbyn-core/src/crew/very/long/path/number-00/module.rs"));
    assert!(new.contains("Project instructions: keep CSV dates in UTC"));
    assert!(
        new.contains("Selected skill checks: date-boundary property test"),
        "new prompt missing skill checks: {new}"
    );
    assert!(new.contains("Goal step dates. Do not publish, merge or delegate."));
    assert!(new.contains("RESULT: DONE"));
    assert!(new.contains("RESULT: BLOCKED"));
    assert!(new.contains("allowed_scope:"));
    assert!(new.contains("observed changed paths from your previous runs on this thread"));
    assert!(new.contains("more_observed="));
    assert!(new.contains("dependency-digest=\""));
    // Growing project/brief records never grows the brief past its caps.
    let more_owned: Vec<String> = (0..64)
        .map(|i| format!("crates/orbyn-core/src/crew/even/longer/path/number-{i:03}/module.rs"))
        .collect();
    let trimmed: Vec<String> = more_owned.into_iter().take(32).collect();
    let bigger = input(
        Some(&g),
        Some("dates"),
        &trimmed,
        Changes::Paths(
            (0..64)
                .map(|i| format!("crates/x/{i}/changed.rs"))
                .collect(),
        ),
        &origin,
    );
    let bigger_brief = render(&bigger);
    assert!(bigger_brief.chars().count() <= MAX_BRIEF_CHARS);
    assert!(bigger_brief.lines().count() <= MAX_BRIEF_LINES);
}
