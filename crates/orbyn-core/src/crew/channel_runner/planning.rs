//! Per-turn advice for a ready Team lead or its active worker. Only fixed checks
//! and bounded model observations enter engine context. Nothing here approves work.
use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use orbyn_contracts::{ChangeStatus, CrewBotRole, FuturesFixture, FuturesOperation, Thread};

use crate::app::Core;
use crate::crew::decisions::{DecisionResolutionInput, format_decision_context};
use crate::crew::futures::{changed_obligations, obligations, paradox, scenarios};
use crate::crew::skills::{RepoStackProfile, SkillSelectionInput, select_skill_obligations};

impl Core {
    pub(crate) async fn crew_ctx(
        core: Option<&Self>,
        thread: &Thread,
        prompt: &str,
        selected: &[String],
    ) -> Option<String> {
        match core {
            Some(core) => {
                core.crew_turn_context_with_sem(thread, prompt, selected)
                    .await
            }
            None => None,
        }
    }

    pub(super) fn find_reusable_bot_child(
        &self,
        parent: &Thread,
        bot_cfg: &orbyn_contracts::CrewBotConfig,
        provider: &str,
        expected_cwd: &str,
    ) -> Option<Thread> {
        let profile = crate::crew::skills::effective_skill_profile(
            bot_cfg.skill_profile.as_deref(),
            parent.skill_profile.as_deref(),
        );
        self.find_reusable_child_thread(
            &parent.id,
            &bot_cfg.id,
            provider,
            expected_cwd,
            profile.as_deref(),
        )
    }

    /// Async turn-context builder that enriches deterministic decision resolution with
    /// `sem_impact` affected symbols when `sem` is available on the checkout (0 LLM calls,
    /// graceful fallback when `sem` is unavailable).
    pub(crate) async fn crew_turn_context_with_sem(
        &self,
        thread: &Thread,
        prompt: &str,
        selected: &[String],
    ) -> Option<String> {
        let is_team_or_worker = self.chief_of_staff_context(thread).is_some()
            || self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .active_by_child
                .contains_key(&thread.id);
        let impacted_symbols = if is_team_or_worker
            && self.crew_enabled()
            && !prompt.trim_start().starts_with("<crew-")
            && self
                .store
                .project(&thread.project_id)
                .is_ok_and(|p| p.trusted)
        {
            match self
                .sem_impact(
                    &thread.project_id,
                    Some(&thread.id),
                    None,
                    None,
                    None,
                    false,
                )
                .await
            {
                Ok(resp) if resp.available => resp
                    .affected_entities
                    .into_iter()
                    .map(|e| e.name)
                    .filter(|n| !n.trim().is_empty())
                    .take(64)
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        self.crew_turn_context_inner(thread, prompt, selected, &impacted_symbols)
    }

    #[cfg(test)]
    pub(crate) fn crew_turn_context(
        &self,
        thread: &Thread,
        prompt: &str,
        selected: &[String],
    ) -> Option<String> {
        self.crew_turn_context_inner(thread, prompt, selected, &[])
    }

    fn crew_turn_context_inner(
        &self,
        thread: &Thread,
        prompt: &str,
        selected: &[String],
        impacted_symbols: &[String],
    ) -> Option<String> {
        let mut context = self.chief_of_staff_context(thread);
        let has_chief_context = context.is_some();
        self.attach_chief_monitoring(thread, &mut context);
        self.attach_restored_plan_context(thread, &mut context);
        self.attach_checkpoint_context(thread, &mut context, prompt);
        if !self.crew_enabled() || prompt.trim_start().starts_with("<crew-") {
            return context;
        }
        // The registry is populated before a new or reused child starts. Never use
        // a persisted child's previous assignment or infer a role from its title.
        let (role, paths, task) = if has_chief_context {
            (None, Vec::new(), prompt)
        } else {
            let runs = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(run) = runs.active_by_child.get(&thread.id) else {
                return context;
            };
            if run.project_id != thread.project_id {
                return None;
            }
            let paths = run.owned_paths.iter().take(32).cloned().collect();
            let (_, task) = prompt.split_once("\n\nTask:\n")?;
            (Some(run.role), paths, task)
        };
        if self
            .store
            .project(&thread.project_id)
            .is_ok_and(|p| p.trusted)
        {
            let diff_paths: Vec<String> = self
                .store
                .latest_run(&thread.id)
                .ok()
                .flatten()
                .and_then(|run| self.store.changed_files(&run.id).ok())
                .map(|files| {
                    files
                        .into_iter()
                        .filter(|f| f.status != ChangeStatus::Unchanged)
                        .map(|f| f.path)
                        .take(32)
                        .collect()
                })
                .unwrap_or_default();
            let mut combined_paths = paths.clone();
            for p in &diff_paths {
                if !combined_paths.contains(p) {
                    combined_paths.push(p.clone());
                }
            }

            let mut seen_versions = HashSet::new();
            let input = DecisionResolutionInput {
                project_id: &thread.project_id,
                task_text: task,
                owned_paths: &combined_paths,
                impacted_symbols,
                current_revision: None,
            };
            match self.resolve_decisions_for_task(&input, &mut seen_versions) {
                Ok(resolution) => {
                    if let Some(section) = format_decision_context(&resolution, None) {
                        let text = context.get_or_insert_with(String::new);
                        text.push('\n');
                        text.push_str(&section);
                    }
                }
                Err(_) => {
                    let text = context.get_or_insert_with(String::new);
                    text.push_str(
                        "\n<crew-decision trust=\"data\">\nEvidence unavailable: could not read project decisions.\n</crew-decision>\n",
                    );
                }
            }
            // Counterexamples context is read-only and deterministic: stored active scenario metadata
            // and unresolved findings, bounded and wrapped as data. It never starts a runner or
            // reads repository prose, and drafts never enter a prompt.
            if let Some(section) = self.counterexample_planning_context(&thread.project_id) {
                let text = context.get_or_insert_with(String::new);
                text.push('\n');
                text.push_str(&section);
            }
            let stack = RepoStackProfile::detect_cached(Path::new(&thread.cwd));
            if let Some(advice) =
                advice_with_stack(task, role, &paths, &diff_paths, Some(&stack), selected)
            {
                let text = context.get_or_insert_with(String::new);
                text.push('\n');
                text.push_str(&advice);
            }
        }
        context
    }
}

// A skill can contribute different checks for the file, the model and the role.
type Checks = BTreeSet<(&'static str, &'static str)>;

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

fn domain(term: &str) -> Option<FuturesFixture> {
    match term {
        "theme" => Some(FuturesFixture::Theme),
        "notification" | "notifications" => Some(FuturesFixture::Notifications),
        "permission" | "permissions" => Some(FuturesFixture::Permissions),
        _ => None,
    }
}

fn negated(terms: &[&str]) -> bool {
    terms.iter().any(|term| {
        matches!(
            *term,
            "not" | "never" | "without" | "avoid" | "ignore" | "don" | "no"
        )
    })
}

/// A setting alone (for example a theme color) doesn't imply a persistence decision.
fn fixture(text: &str, paths: &[String]) -> Option<FuturesFixture> {
    let mut requested = Vec::new();
    let mut excluded = Vec::new();
    for clause in text.split(['.', '!', '?', '\n', ';']) {
        let terms: Vec<_> = words(clause).collect();
        if negated(&terms) {
            excluded.extend(terms.into_iter().filter_map(domain));
        } else if substantive(&terms)
            && terms.iter().any(|term| {
                matches!(
                    *term,
                    "default" | "defaults" | "override" | "policy" | "persist" | "inherit"
                )
            })
        {
            requested.extend(terms.into_iter().filter_map(domain));
        }
    }
    // Owned paths can identify the model even for a non-English task.
    for path in paths {
        let path = path.to_ascii_lowercase();
        if words(&path).any(|w| matches!(w, "preferences" | "settings" | "defaults" | "policy")) {
            requested.extend(words(&path).filter_map(domain));
        }
    }
    let mut candidates = requested
        .into_iter()
        .filter(|item| !excluded.contains(item));
    let first = candidates.next()?;
    candidates.all(|item| item == first).then_some(first)
}

fn substantive(terms: &[&str]) -> bool {
    terms.iter().any(|term| {
        matches!(
            *term,
            "add"
                | "build"
                | "change"
                | "compare"
                | "create"
                | "design"
                | "fix"
                | "implement"
                | "migrate"
                | "plan"
                | "preserve"
                | "refactor"
                | "restore"
                | "review"
                | "save"
                | "support"
                | "update"
                | "verify"
                | "test"
        )
    })
}

fn replay(fixture: FuturesFixture, offline: bool, checks: &mut Checks) -> String {
    let comparison = FuturesOperation::Rehearse { fixture };
    checks.extend(obligations(&FuturesOperation::Paradox { fixture }));
    checks.extend(obligations(&comparison));
    let report = paradox::run(&scenarios::model(fixture));
    let mut text = format!(
        "Synthetic {fixture:?} model only. {} histories. {}\n",
        report.histories_examined, report.reason
    );
    if let Ok(result) = scenarios::run(&comparison)
        && result["outcome"] == "completed"
        && let Some(candidates) = result["candidates"].as_array()
    {
        text.push_str("Restored the explicit choice after lock, restart and unlock:");
        for candidate in candidates {
            let verdict = match candidate["restoredChoice"].as_bool() {
                Some(true) => "yes",
                Some(false) => "no",
                None => "unknown",
            };
            let name = candidate["name"].as_str().unwrap_or("unknown");
            text.push_str(&format!(" {name} = {verdict}."));
        }
        text.push('\n');
    } else {
        text.push_str("Storage comparison inconclusive.\n");
    }
    if offline {
        let probe = FuturesOperation::Stress { fixture };
        checks.extend(obligations(&probe));
        if let Ok(result) = scenarios::run(&probe)
            && let Some(reason) = result["reason"].as_str()
        {
            text.push_str(&format!(
                "Offline restart under an immediate policy change. {reason}\n"
            ));
        }
    }
    text.push_str("Check the actual implementation and agreed policy. This model supplies no project evidence or authority.\n");
    text
}

#[cfg(test)]
fn advice(
    task: &str,
    role: Option<CrewBotRole>,
    paths: &[String],
    selected: &[String],
) -> Option<String> {
    advice_with_stack(task, role, paths, &[], None, selected)
}

fn advice_with_stack(
    task: &str,
    role: Option<CrewBotRole>,
    paths: &[String],
    diff_paths: &[String],
    stack: Option<&RepoStackProfile>,
    selected: &[String],
) -> Option<String> {
    let task = if role.is_some() {
        let brief = task.split("\n\nGoal step ").next().unwrap_or(task);
        brief
            .split("\n\nIndependentReviewGate:")
            .next()
            .unwrap_or(brief)
    } else {
        task
    };
    let text = task
        .chars()
        .take(4096)
        .collect::<String>()
        .to_ascii_lowercase();
    let mut combined_paths: Vec<String> = paths.to_vec();
    for p in diff_paths {
        if !combined_paths.contains(p) {
            combined_paths.push(p.clone());
        }
    }
    let mut checks: Checks = BTreeSet::new();
    let mut result = String::new();
    if let Some(model) = fixture(&text, &combined_paths) {
        result = replay(model, words(&text).any(|w| w == "offline"), &mut checks);
    }
    let requested = crate::crew::skills::requested_skills(&text, selected);
    // Combine the current profile with reviewed obligations and the tier budget,
    // deduplicating by skill_name across changed_obligations and select_skill_obligations
    // while enforcing the active tier's max skill and token caps.
    let skill_plan = select_skill_obligations(&SkillSelectionInput {
        task_text: task,
        role,
        owned_paths: paths,
        diff_paths,
        stack,
        explicit_skills: &requested,
    });
    let changed = changed_obligations(&combined_paths);
    let max_skills = skill_plan.tier.max_skills();
    let token_budget = skill_plan.token_budget;
    let mut seen_skills: HashSet<&'static str> = HashSet::new();
    let mut used_skills: usize = 0;
    let mut used_tokens: u32 = 0;

    // 1. Prioritize changed-file obligations first (deduped by skill_name, bounded by tier).
    for (skill, check) in changed {
        if seen_skills.contains(skill) {
            checks.insert((skill, check));
            continue;
        }
        if used_skills >= max_skills {
            continue;
        }
        let cost = crate::crew::skills::lookup_skill(skill)
            .map(|spec| spec.token_cost_hint)
            .unwrap_or(300);
        if used_tokens.saturating_add(cost) > token_budget {
            continue;
        }
        if seen_skills.insert(skill) {
            used_skills += 1;
            used_tokens = used_tokens.saturating_add(cost);
            checks.insert((skill, check));
        }
    }

    // A new profile skill needs no compiled rule. Give it a bounded load hint
    // without interpreting its frontmatter or injecting its prose.
    for name in &requested {
        if used_skills >= max_skills || used_tokens.saturating_add(300) > token_budget {
            break;
        }
        if crate::crew::skills::lookup_skill(name).is_none() {
            result.push_str("- ");
            result.push_str(name);
            result.push_str(" — load the current skill before applying its guidance.\n");
            used_skills += 1;
            used_tokens += 300;
        }
    }

    // 2. Fill remaining tier budget from select_skill_obligations without duplicating skill_name.
    for item in &skill_plan.skills {
        if seen_skills.contains(item.skill_name) {
            checks.insert((item.skill_name, item.obligation));
            continue;
        }
        if used_skills >= max_skills {
            continue;
        }
        if used_tokens.saturating_add(item.token_cost_hint) > token_budget {
            continue;
        }
        seen_skills.insert(item.skill_name);
        used_skills += 1;
        used_tokens = used_tokens.saturating_add(item.token_cost_hint);
        checks.insert((item.skill_name, item.obligation));
    }
    // Charge each selected skill once, then retain every reviewed obligation.
    for skill in seen_skills {
        for (_, check) in crate::crew::decisions::skill_verification_checks(skill) {
            checks.insert((skill, check));
        }
    }
    if !checks.is_empty() {
        result.push_str("Use relevant available skills within the assignment. Verify these checks even if a skill is unavailable.\n");
        for (skill, check) in checks {
            result.push_str("- ");
            if selected.iter().any(|name| name == skill) {
                result.push_str(skill);
                result.push_str(" — ");
            }
            result.push_str(check);
            result.push('\n');
        }
    }
    (!result.is_empty()).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planning_discovers_only_current_profile_skills_and_caps_the_hints() {
        let names: Vec<_> = (0..10).map(|i| format!("future-check-{i}")).collect();
        let task = names.join(" ");
        let message = advice(&task, None, &[], &names).unwrap();
        assert!(message.contains("future-check-0"));
        assert!(message.matches("load the current skill").count() <= 6);
        let removed = advice(&task, None, &[], &[]).unwrap_or_default();
        assert!(!removed.contains("future-check-"));
    }

    #[test]
    fn replay_shows_computed_outcomes_and_only_names_allowed_skills() {
        let text = advice(
            "Run as a Crew goal\nObjective: Change the notification default while offline\nAcceptance: Preserve user intent\nDelivery: patch",
            None,
            &[],
            &["architect".into(), "unrelated-skill".into()],
        ).unwrap();
        assert!(text.contains("Synthetic Notifications model only. 13 histories"));
        assert!(text.contains("Separate override = yes. Source flag = no."));
        assert!(text.contains("Two fresh trials returned the same stale value"));
        assert!(text.contains("architect — Compare both candidates"));
        assert!(text.contains("Check whether older records retain intent"));
        assert!(text.contains("Check restoration after removing a lock"));
        assert_eq!(text.matches("Identify the policy decision").count(), 1);
        assert!(!text.contains("orbyn-data-migration"));
        assert!(!text.contains("unrelated-skill"));
        assert!(!text.contains("Delivery:"));
        assert!(text.len() < 2048);
    }

    #[test]
    fn skip_unrelated_negated_ambiguous_and_out_of_budget_requests() {
        for text in [
            "What is the default theme?",
            "What is an API?",
            "Fix a settings label",
            "Do NOT change the default permissions",
            "Don't change the notification policy",
            "Update the default URL. Show the theme picker",
            "Change default theme and notification settings",
            "Compare default themes for documentation",
        ] {
            assert_eq!(advice(text, None, &[], &[]), None, "{text}");
        }
        let long = format!("{} change default theme", "界".repeat(4100));
        assert_eq!(advice(&long, None, &[], &[]), None);
    }

    #[test]
    fn owned_paths_supply_context_even_when_task_is_not_in_english() {
        let paths = ["src/settings/permissions.rs".into(), "web/view.tsx".into()];
        let text = advice(
            "更新默认设置",
            Some(CrewBotRole::Builder),
            &paths,
            &["language-best-practices".into(), "orbyn-ui-design".into()],
        )
        .unwrap();
        assert!(text.contains("Synthetic Permissions model only"));
        assert!(text.contains("language-best-practices — Check changed contracts"));
        assert!(text.contains("orbyn-ui-design — Check the visible result"));
        assert!(text.contains("orbyn-ui-design — Compare the two visible outcomes"));
        assert!(text.contains("language-best-practices — Check the serialized setting"));
        assert!(!text.contains("web/view.tsx"));
        assert!(!text.contains("Offline restart"));
    }

    #[test]
    fn assignment_scoping_is_independent_of_goal_and_review_restrictions() {
        let task = "Change the theme default. Do not deploy.";
        let review = super::super::verification::instructions("batch");
        for suffix in [
            "",
            "\n\nGoal step work. Do not publish, merge or delegate. Report evidence.",
            review.as_str(),
        ] {
            let prompt = format!("{task}{suffix}");
            let text = advice(&prompt, Some(CrewBotRole::Reviewer), &[], &[]).unwrap();
            assert!(text.contains("Synthetic Theme model only"));
        }
        assert_eq!(
            fixture(
                "do not change the theme default",
                &["settings/theme.ts".into()]
            ),
            None
        );
    }

    #[test]
    fn a_lead_can_route_cross_stack_work_without_a_settings_simulation() {
        let text = advice(
            "Implement a new backend API, migration and UI",
            None,
            &[],
            &[
                "orbyn-backend-design".into(),
                "orbyn-data-migration".into(),
                "orbyn-ui-design".into(),
            ],
        )
        .unwrap();
        assert!(text.contains("orbyn-backend-design — Check API"));
        assert!(text.contains("orbyn-data-migration — Verify upgrade"));
        assert!(text.contains("orbyn-ui-design — Check visible"));
        let checks = crate::crew::decisions::skill_verification_checks("orbyn-ui-design");
        assert!(!checks.is_empty());
        for (id, obligation) in checks {
            assert!(orbyn_contracts::CrewId::new(id).is_ok());
            assert_eq!(text.matches(obligation).count(), 1);
        }
        assert!(!text.contains("Synthetic"));
    }
}
