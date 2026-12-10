//! Crew Run page (Preview): one work task's own page, read from what this device already stores. Nothing here writes,
//! starts a process or reads a file: the store's read connection answers every list.
//!
//! What it shows is `docs/crew-run-page.md`: the person's prompt, the checks of the latest verification round, what was not
//! verified and the pull request the task made. The route is Local, so a worker that reads `service.json` can call it; a
//! check's command and what it proves are the key's own words, so they are withheld until the task is final (`passed`,
//! `stopped` or `cancelled`, the same rule as the Flow task read, H1), and a finished task never names a key of a task of
//! the same crew that has not ended. Repro and finding evidence is not a check on this page at all. Every other text passes
//! the ordinary scrub, which withholds a text that still holds a key (H1, H2), and the web cleans it again.
//!
//! The plan is the worker's own: the last plan its engine reported, read from the events the run already stores.
//!
//! The pull request carries the forge's address and the head the run published (both recorded at publish); the pull
//! request's current head is the web's to read, since this read starts no process.

use std::collections::HashMap;

use orbyn_contracts as wire;

use super::facts::Facts;
use super::scrub::Scrub;
use crate::app::Core;
use crate::crew::lifecycle::is_final;
use crate::crew::{valid_id, wire_name};
use crate::error::{CoreError, Result};
use crate::store::ForgeMerge;

/// The most checks and the most not-verified lines one page shows.
const CHECKS_MAX: usize = 50;
const NOT_VERIFIED_MAX: usize = 20;
/// The longest prompt, check label and proves line the page shows, in characters.
const PROMPT_MAX: usize = 2000;
const CHECK_TEXT_MAX: usize = 200;
/// The longest pull request address, in characters (the store keeps at most this many).
const URL_MAX: usize = 300;
/// The most plan steps one page shows, and the longest step, in characters.
const PLAN_STEPS_MAX: usize = 30;
const PLAN_STEP_MAX: usize = 200;

impl Core {
    /// Which Crew task made one pull request: what the pull request page's Run tab reads
    /// (`docs/crew-run-page.md`). A read of what this device stores, so no store write, no process and no file, and it is
    /// behind Crew Preview like every Crew route. Only the task's own forge intent links it: a number the project's own
    /// repository never published, another repository's number of the same value, and a branch name or a title link
    /// nothing, so the tab is absent rather than wrong.
    pub fn crew_run_link(&self, project_id: &str, number: u64) -> Result<wire::FlowRunLink> {
        self.crew_preview_only()?;
        let project = self.store.project(project_id)?;
        // The intent's repository is the project's own folder: `MergeTarget` is built from it, so another repository of a
        // multi-repository project publishes under its own path and never answers here.
        let task = self
            .store
            .crew_task_for_pull(&project.path, number)?
            .ok_or_else(|| CoreError::NotFound("run link".into()))?;
        Ok(wire::FlowRunLink { task })
    }

    /// One work task's Run page: its prompt, the checks of its latest verification round, what was not verified and the
    /// pull request it made. A read: no state changes, so Autopilot's rule refuses nothing here.
    pub fn crew_flow_run(&self, id: &str) -> Result<wire::FlowRunPage> {
        self.crew_preview_only()?;
        valid_id(id)?;
        let Some(task) = self.store.crew_task(id)? else {
            return Err(CoreError::NotFound("task".into()));
        };
        if !self.store.crew_task_is_work(id)? {
            return Err(CoreError::NotFound("task".into()));
        }
        let person = self.display_redactor()?;
        let facts = self.flow_facts(task)?;
        let scrub = Scrub::of_run(self, &person, &facts.task.crew_id, &facts.task.id)?;
        let finished = is_final(&facts.task.state);
        let mut truncated = false;

        let prompt = facts.brief.as_ref().map(|brief| {
            let (text, hidden) = scrub.marked(&brief.outcome, PROMPT_MAX);
            wire::FlowRunPrompt {
                text,
                hidden,
                truncated: brief.outcome.chars().count() > PROMPT_MAX,
            }
        });

        // The checks, commit and not-verified lines are one round: the latest checks gate of the build now under way (the
        // latest fix when it has one, else the task), and the result that round wrote. Never every evidence row of the task.
        let (round_task, round_state, round_evidence, round_gate) = self.run_page_round(&facts)?;
        let results = self.store.crew_results(&round_task)?;
        // The gate names the checks the verifier ran; a result written after it may name a newer round when the gate is
        // missing or older. A later result with no checks (a cancel) is not a round of its own: the last checks stay.
        let gate_index = round_gate.as_ref().and_then(|gate| {
            results.iter().position(|result| {
                result.checks.len() == gate.evidence.len()
                    && result
                        .checks
                        .iter()
                        .all(|check| gate.evidence.contains(&check.evidence))
            })
        });
        let latest_index = results.iter().rposition(|result| !result.checks.is_empty());
        // A gate whose evidence no result names is a round whose result is missing (or a test's later gate): its checks are
        // the only record. Otherwise the newest result with checks wins when it comes after the gate's own result.
        let (result, from_result) = match (gate_index, latest_index) {
            (Some(gate), Some(latest)) if latest > gate => (Some(&results[latest]), true),
            (Some(gate), _) => (Some(&results[gate]), false),
            (None, _) if round_gate.is_some() => (None, false),
            (None, Some(latest)) => (Some(&results[latest]), true),
            (None, None) => (results.last(), false),
        };

        // A repro and a finding's comparison are core-written evidence too, but they are as secret as a key and are not
        // checks of the run. The latest round's gate or result cites the checks it ran; only those are shown.
        let by_id: HashMap<&str, &wire::Evidence> = round_evidence
            .iter()
            .map(|evidence| (evidence.id.as_str(), evidence))
            .collect();
        let mut cited: Vec<&wire::Evidence> = Vec::new();
        if from_result && let Some(result) = result {
            cited.extend(
                result
                    .checks
                    .iter()
                    .filter_map(|check| by_id.get(check.evidence.as_str()).copied()),
            );
        } else if let Some(gate) = &round_gate {
            cited.extend(
                gate.evidence
                    .iter()
                    .filter_map(|id| by_id.get(id.as_str()).copied()),
            );
        }
        if cited.is_empty()
            && let Some(result) = result
        {
            cited.extend(
                result
                    .checks
                    .iter()
                    .filter_map(|check| by_id.get(check.evidence.as_str()).copied()),
            );
        }
        let repros: Vec<(String, String)> = self
            .store
            .crew_repros_of(&facts.task.id)?
            .iter()
            .filter_map(|repro| serde_json::from_str::<wire::CrewCheck>(&repro.repro).ok())
            .map(|check| {
                (
                    check.id.as_str().to_owned(),
                    check.proves.as_str().to_owned(),
                )
            })
            .collect();
        let is_repro_or_finding = |evidence: &wire::Evidence| {
            evidence.check.as_str() == "finding-agreement"
                || repros.iter().any(|(id, proves)| {
                    (evidence.check.as_str() == id.as_str()
                        || evidence.check.as_str().strip_suffix("-fix") == Some(id.as_str()))
                        && evidence.proves.as_str() == proves.as_str()
                })
        };
        cited.retain(|evidence| !is_repro_or_finding(evidence));
        let skip = cited.len().saturating_sub(CHECKS_MAX);
        truncated |= skip > 0;

        // A command is shown only once the round that ran it has ended; a fix that is still running is not final either.
        let show_text = finished && is_final(&round_state);
        let mut checks = Vec::new();
        for evidence in cited.into_iter().skip(skip) {
            checks.push(check_row(evidence, &scrub, show_text, &mut truncated));
        }
        let mut not_verified = Vec::new();
        if show_text && let Some(result) = result {
            truncated |= result.not_verified.len() > NOT_VERIFIED_MAX;
            for text in result.not_verified.iter().take(NOT_VERIFIED_MAX) {
                truncated |= text.as_str().chars().count() > CHECK_TEXT_MAX;
                not_verified.push(scrub.text(text.as_str(), CHECK_TEXT_MAX));
            }
        }

        // The commit and branch the round published: the same result the checks came from, never another round's. A round
        // whose result is not readable still has the commit its own checks ran on.
        let commit = result
            .and_then(|result| result.commit.as_ref())
            .map(|commit| commit.as_str().to_owned())
            .or_else(|| checks.last().map(|check| check.commit.clone()));
        let branch = result
            .and_then(|result| result.branch.as_ref())
            .map(|branch| branch.as_str().to_owned());

        // Only the forge intent says Orbyn opened a pull request for this task: no match by branch name or title.
        let mut pull = self.store.crew_forge_merge(&facts.task.id)?.map(|forge| {
            let url = shown_url(&forge, &scrub);
            pull_of(&forge, url, branch.as_deref(), commit.as_deref())
        });
        // The newest proof a person stored for a head of this pull request. A stored row only: this read asks the forge nothing,
        // so it cannot say which head the pull request is at now. The page compares the proof's head with the pull request's own.
        if let Some(pull) = pull.as_mut().filter(|pull| pull.number.is_some())
            && let Some(proof) = self.store.crew_head_proof(&facts.task.id)?
        {
            pull.proof = Some(proof_of(&proof, &scrub, finished, &mut truncated));
        }

        let (plan, plan_cut) = self.run_page_plan(&facts.task.id, &scrub)?;
        truncated |= plan_cut;

        let mut added_checks = Vec::new();
        if finished {
            let saved_rows = self.store.crew_task_checks(&facts.task.id)?;
            truncated |= saved_rows.len() > CHECKS_MAX;
            for row in saved_rows.into_iter().take(CHECKS_MAX) {
                if let Some(formatted) =
                    crate::crew::task_checks::format_added_check(&row, &scrub, &mut truncated)
                {
                    added_checks.push(formatted);
                }
            }
        }

        Ok(wire::FlowRunPage {
            task: facts.task.id.clone(),
            crew: facts.task.crew_id.clone(),
            state: facts.task.state.clone(),
            finished,
            prompt,
            checks,
            not_verified,
            commit,
            pull,
            plan,
            added_checks,
            truncated,
        })
    }

    /// The worker's last plan: what its engine reported through its plan or todo tool, as stored with the worker thread's
    /// own events. A read. `None` when the task has no worker yet or its engine reported no steps, never a made-up list.
    /// The words are the worker's, so each passes the same scrub as the page's other texts; the page keeps the first
    /// [`PLAN_STEPS_MAX`] steps and says when it cut.
    fn run_page_plan(
        &self,
        task: &str,
        scrub: &Scrub,
    ) -> Result<(Option<Vec<wire::FlowRunStep>>, bool)> {
        let Some(thread) = self
            .store
            .crew_run(task)?
            .and_then(|run| run.worker_thread_id)
        else {
            return Ok((None, false));
        };
        let Some((engine, content)) = self.store.crew_worker_last_plan(&thread)? else {
            return Ok((None, false));
        };
        Ok(plan_steps(&engine, &content, scrub))
    }

    /// The round the page shows: the latest fix's checks gate when the fix has one, else a fix that has written a result,
    /// else the task's own newest checks gate. The evidence is that build's, and the result is matched to the gate's
    /// evidence later, so the checks, commit and not-verified lines agree.
    #[allow(clippy::type_complexity)]
    fn run_page_round(
        &self,
        facts: &Facts,
    ) -> Result<(String, String, Vec<wire::Evidence>, Option<wire::Gate>)> {
        if let Some((fix, state)) = facts.fixes.last() {
            if let Some(gate) = facts.build_gates.last() {
                return Ok((
                    fix.fix_task_id.clone(),
                    state.clone(),
                    facts.build_evidence.clone(),
                    Some(gate.clone()),
                ));
            }
            // A fix whose verification gate is not readable still has its own result; never fall back to the original
            // task's round when the fix has already written one.
            if !self.store.crew_results(&fix.fix_task_id)?.is_empty() {
                return Ok((
                    fix.fix_task_id.clone(),
                    state.clone(),
                    facts.build_evidence.clone(),
                    None,
                ));
            }
        }
        let brief = facts.brief.as_ref().map(|brief| brief.id.clone());
        let gate = facts
            .gates
            .iter()
            .rev()
            .find(|gate| {
                gate.stage == wire::GateStage::Checks
                    && brief.as_ref().is_some_and(|brief| *brief == gate.subject)
            })
            .cloned();
        Ok((
            facts.task.id.clone(),
            facts.task.state.clone(),
            self.store.crew_evidence(&facts.task.id)?,
            gate,
        ))
    }
}

/// One check as the page shows it: the stored Evidence with its command and proves line scrubbed, and only once `show_text` says
/// the task is final.
fn check_row(
    evidence: &wire::Evidence,
    scrub: &Scrub,
    show_text: bool,
    truncated: &mut bool,
) -> wire::FlowRunCheck {
    let (label, label_cut) = if show_text {
        scrub.check_text(evidence.command.as_str(), CHECK_TEXT_MAX)
    } else {
        (String::new(), false)
    };
    let (proves, proves_cut) = if show_text {
        scrub.check_text(evidence.proves.as_str(), CHECK_TEXT_MAX)
    } else {
        (String::new(), false)
    };
    *truncated |= label_cut || proves_cut;
    let outcome = wire_name(&evidence.outcome);
    let kind = page_kind(&label, evidence.exit_code);
    let limit = kind
        .filter(|_| outcome == "skipped")
        .and_then(|kind| skip_limit(&label, kind));
    wire::FlowRunCheck {
        label,
        outcome,
        exit_code: evidence.exit_code,
        duration_ms: evidence.duration_ms,
        proves,
        commit: evidence.commit.as_str().to_owned(),
        kind: kind.map(str::to_owned),
        limit,
        // Stored text, scrubbed when written; shown only when the label and proves are.
        page: if show_text {
            evidence.page.clone()
        } else {
            None
        },
    }
}

/// A stored proof as the page reads it: the head it covers, its verdict, when it was stored and its checks, which follow the run's
/// own text rule (nothing of a command or what it proves until the task is final) and cap.
fn proof_of(
    proof: &crate::store::HeadProof,
    scrub: &Scrub,
    show_text: bool,
    truncated: &mut bool,
) -> wire::FlowRunProof {
    let skip = proof.evidence.len().saturating_sub(CHECKS_MAX);
    *truncated |= skip > 0;
    wire::FlowRunProof {
        head: proof.head.clone(),
        outcome: proof.outcome.as_str().to_owned(),
        at: time::OffsetDateTime::from_unix_timestamp(proof.proved_unix)
            .ok()
            .and_then(|at| {
                at.format(&time::format_description::well_known::Rfc3339)
                    .ok()
            })
            .unwrap_or_default(),
        checks: proof
            .evidence
            .iter()
            .skip(skip)
            .map(|evidence| check_row(evidence, scrub, show_text, truncated))
            .collect(),
    }
}

/// The forge's address as the page may show it: a plain web address that the ordinary scrub leaves as it was, else none.
fn shown_url(forge: &ForgeMerge, scrub: &Scrub) -> Option<String> {
    forge
        .pull_url
        .as_deref()
        .and_then(crate::store::usable_pull_url)
        .filter(|url| scrub.text(url, URL_MAX) == *url)
}

/// The steps of an engine's `plan` activity (`{ steps: [{ title, status }] }`), scrubbed and capped, and whether the page
/// cut any. A step with no words is not a step; no steps at all is no plan.
fn plan_steps(
    engine: &str,
    content: &serde_json::Value,
    scrub: &Scrub,
) -> (Option<Vec<wire::FlowRunStep>>, bool) {
    let rows: Vec<(&str, &str)> = content
        .get("steps")
        .and_then(serde_json::Value::as_array)
        .map(|steps| {
            steps
                .iter()
                .filter_map(|step| {
                    let title = step.get("title")?.as_str()?;
                    let status = step.get("status").and_then(|s| s.as_str()).unwrap_or("");
                    (!title.trim().is_empty()).then_some((title, status))
                })
                .collect()
        })
        .unwrap_or_default();
    if rows.is_empty() {
        return (None, false);
    }
    let mut cut = rows.len() > PLAN_STEPS_MAX;
    let steps = rows
        .into_iter()
        .take(PLAN_STEPS_MAX)
        .map(|(title, status)| {
            cut |= title.trim().chars().count() > PLAN_STEP_MAX;
            wire::FlowRunStep {
                step: scrub.text(title, PLAN_STEP_MAX),
                engine: engine.to_owned(),
                status: plan_status(status).to_owned(),
            }
        })
        .collect();
    (Some(steps), cut)
}

/// The engines' own status words as three: Claude says `in_progress` or `running`, Codex `in_progress`, and a step with no
/// status is waiting.
fn plan_status(status: &str) -> &'static str {
    match status {
        "completed" => "completed",
        "in_progress" | "running" => "running",
        _ => "pending",
    }
}

/// The pull request one task made, from its forge intent and what the run published. A run that named no branch still
/// has the branch the forge intent published, so the page never drops it.
///
/// `url` and `head` are what the publish recorded: the forge's address and the head commit pushed. Both exist only once the
/// forge numbered the pull request; the page compares `head` with the pull request's current head, and a missing one shows
/// nothing stale.
fn pull_of(
    forge: &ForgeMerge,
    url: Option<String>,
    branch: Option<&str>,
    commit: Option<&str>,
) -> wire::FlowRunPull {
    let branch = branch
        .filter(|branch| !branch.is_empty())
        .map(str::to_owned)
        .or_else(|| Some(forge.source.clone()).filter(|source| !source.is_empty()));
    wire::FlowRunPull {
        number: forge.pull.and_then(|n| u32::try_from(n).ok()),
        branch,
        commit: commit.map(str::to_owned),
        url,
        head: forge.pull.map(|_| forge.candidate.clone()),
        proof: None,
    }
}

/// The page kinds a check's label can start with: its description is `<kind>: <id>`, or `<kind>: not run by this version.
/// <limit>` once it was skipped. Fixed words, never text a person wrote.
const PAGE_KINDS: [&str; 5] = [
    "preview",
    "accessibility_audit",
    "performance_budget",
    "visual_compare",
    "screenshot_only",
];

/// The page kind a row's label names. A command check has an exit code, a page check never does, so a command whose own
/// text starts with a kind word is not taken for one.
fn page_kind(label: &str, exit_code: Option<u32>) -> Option<&'static str> {
    if exit_code.is_some() {
        return None;
    }
    PAGE_KINDS.iter().copied().find(|kind| {
        label
            .strip_prefix(kind)
            .is_some_and(|rest| rest.starts_with(": "))
    })
}

/// The sentence a skipped page check recorded, cut from its label.
fn skip_limit(label: &str, kind: &str) -> Option<String> {
    label
        .strip_prefix(kind)?
        .strip_prefix(": not run by this version. ")
        .filter(|limit| !limit.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::ForgePhase;
    use orbyn_contracts::CrewHash;

    fn hash(byte: char) -> String {
        CrewHash::new(format!("sha256:{}", byte.to_string().repeat(64)))
            .unwrap()
            .as_str()
            .to_owned()
    }

    /// A forge intent for one task, published as pull request `pull`.
    fn forge(pull: Option<u64>) -> ForgeMerge {
        ForgeMerge {
            task_id: "sha256:task".into(),
            repo: "/checkout".into(),
            remote: "origin".into(),
            branch: "main".into(),
            source: "crew/task-1".into(),
            candidate: "a".repeat(40),
            base: "b".repeat(40),
            combined: Some("c".repeat(40)),
            pull,
            phase: ForgePhase::AwaitingCi,
            merge_commit: None,
            evidence: vec![hash('d')],
            note: None,
            merge_sent: false,
            pull_url: None,
            revision: 1,
        }
    }

    #[test]
    fn the_pull_request_is_the_forges_number_and_what_the_run_published() {
        let pull = pull_of(&forge(Some(142)), None, Some("crew/task-1"), Some("aaaa"));
        assert_eq!(pull.number, Some(142));
        assert_eq!(pull.branch.as_deref(), Some("crew/task-1"));
        assert_eq!(pull.commit.as_deref(), Some("aaaa"));
    }

    #[test]
    fn the_head_is_the_published_candidate_and_only_once_the_forge_numbered_it() {
        let url = Some("https://example.invalid/repo/pull/142".to_owned());
        let pull = pull_of(&forge(Some(142)), url.clone(), None, None);
        assert_eq!(pull.head, Some("a".repeat(40)));
        assert_eq!(pull.url, url);
        let pull = pull_of(&forge(None), None, None, None);
        assert_eq!(pull.head, None);
        assert_eq!(pull.url, None);
    }

    #[test]
    fn an_intent_the_forge_has_not_numbered_yet_names_only_the_branch_and_commit() {
        let pull = pull_of(&forge(None), None, Some("crew/task-1"), Some("aaaa"));
        assert_eq!(pull.number, None);
        assert_eq!(pull.branch.as_deref(), Some("crew/task-1"));
    }

    #[test]
    fn a_run_with_no_branch_names_the_forge_intents_source() {
        let pull = pull_of(&forge(Some(142)), None, None, Some("aaaa"));
        assert_eq!(pull.branch.as_deref(), Some("crew/task-1"));
        // A result may carry the field and leave it empty.
        let pull = pull_of(&forge(Some(142)), None, Some(""), Some("aaaa"));
        assert_eq!(pull.branch.as_deref(), Some("crew/task-1"));
    }

    #[test]
    fn a_page_kind_is_read_from_the_label_and_a_command_with_an_exit_code_is_not_one() {
        assert_eq!(page_kind("preview: chk-1", None), Some("preview"));
        assert_eq!(
            page_kind("accessibility_audit: not run by this version. x", None),
            Some("accessibility_audit")
        );
        assert_eq!(page_kind("preview: chk-1", Some(1)), None);
        assert_eq!(page_kind("previewed: chk-1", None), None);
        assert_eq!(page_kind("npm test", None), None);
        assert_eq!(page_kind("", None), None);
    }

    #[test]
    fn a_skip_limit_is_what_follows_the_recorded_prefix() {
        assert_eq!(
            skip_limit(
                "visual_compare: not run by this version. Needs a browser.",
                "visual_compare"
            )
            .as_deref(),
            Some("Needs a browser.")
        );
        assert_eq!(skip_limit("visual_compare: chk-1", "visual_compare"), None);
        assert_eq!(
            skip_limit(
                "visual_compare: not run by this version. ",
                "visual_compare"
            ),
            None
        );
    }
}
