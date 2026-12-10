//! Watch on main. After merges, the repository's own checks (`checks` in `.orbyn/crew.json`, read at a commit the crew did not
//! write) run on the branch's tip. If they break, the crew bisects the first-parent commits since the last good one, and
//! reverts the merge it finds only when it is certain: the check fails with the merge (twice), passes without it, and the
//! later merges pass without it too. Otherwise it records the break and asks the person. Local only: the revert moves a local
//! branch that no one has checked out, and nothing is pushed. A merge by someone else is never reverted.

use std::sync::Arc;
use std::time::{Duration, Instant};

use orbyn_contracts::{AutopilotBisect, AutopilotBisectCheck, CheckOutcome};
use serde_json::{Value, json};

use super::gitops::{self, Refused, Scratch};
use super::queue::MergeTarget;
use crate::app::Core;
use crate::crew::autopilot::Mode;
use crate::crew::checks::run_line;
use crate::error::{CoreError, Result};
use crate::store::MergeRecord;

/// The most finished runs a bisect in progress lists. A normal history needs about `log2` of its window plus five runs, so
/// this bound is never reached by one and keeps a very long history from growing the read.
const CHECKED_MAX: usize = 64;

/// The most check runs one bisect can make from the count of first-parent commits it searches: the tip and the last known
/// good commit, one halving per step, the culprit twice and its parent.
fn bisect_steps(commits: usize) -> u32 {
    let mut steps = 0u32;
    let mut size = commits.max(1);
    while size > 1 {
        size = size.div_ceil(2);
        steps = steps.saturating_add(1);
    }
    steps.saturating_add(5)
}

/// The progress a watch publishes to the watch read while it bisects. It is in memory only: a restart keeps the stored
/// outcome (the merge rows and the ledger) and loses the progress.
struct Bisect<'a> {
    core: &'a Core,
    progress: AutopilotBisect,
}

impl<'a> Bisect<'a> {
    fn new(core: &'a Core) -> Self {
        Self {
            core,
            progress: AutopilotBisect {
                phase: "checking_tip".to_owned(),
                tested: 0,
                steps: 0,
                after: None,
                before: None,
                testing: None,
                checked: Vec::new(),
            },
        }
    }

    /// Publishes where the bisect stands now. A test build also keeps every state, so a test can walk them after the watch
    /// returns.
    fn publish(&self) {
        #[cfg(test)]
        bisect_spy::record(&self.progress);
        if let Ok(mut slot) = self.core.crew_bisect.lock() {
            *slot = Some(self.progress.clone());
        }
    }

    fn begin(&mut self, phase: &'static str) {
        self.progress.phase = phase.to_owned();
        self.progress.testing = None;
        self.publish();
    }

    /// The bound is known once the window of first-parent commits is: nothing before it can say how many runs there will be.
    fn steps_from(&mut self, commits: usize) {
        self.progress.steps = bisect_steps(commits);
    }

    /// The commits the cause is known to lie between: the last one that passes and the first one that fails.
    fn window(&mut self, after: Option<&str>, before: Option<&str>) {
        self.progress.after = after.map(str::to_owned);
        self.progress.before = before.map(str::to_owned);
        self.publish();
    }

    fn testing(&mut self, rev: &str) {
        self.progress.testing = Some(rev.to_owned());
        self.publish();
    }

    fn checked(&mut self, rev: &str, passes: bool) {
        self.progress.tested = self.progress.tested.saturating_add(1);
        if self.progress.checked.len() < CHECKED_MAX {
            self.progress.checked.push(AutopilotBisectCheck {
                commit: rev.to_owned(),
                passes,
            });
        }
        self.progress.testing = None;
        self.publish();
    }

    /// The number of the run about to start: the first run of a watch is 1.
    fn next_run(&self) -> u64 {
        u64::from(self.progress.tested).saturating_add(1)
    }
}

/// Clears the published progress on every way out of the watch, including an error.
struct BisectGuard<'a>(&'a Core);

impl Drop for BisectGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.0.crew_bisect.lock() {
            *slot = None;
        }
    }
}

#[cfg(test)]
mod bisect_spy {
    use std::cell::RefCell;

    use orbyn_contracts::AutopilotBisect;

    thread_local! {
        /// Every progress this thread's watch published, oldest first. A watch runs to its end inside one call, so a test
        /// cannot ask the read between its checks without a spy.
        static PUBLISHED: RefCell<Vec<AutopilotBisect>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn record(progress: &AutopilotBisect) {
        PUBLISHED.with(|published| published.borrow_mut().push(progress.clone()));
    }

    pub(super) fn clear() {
        PUBLISHED.with(|published| published.borrow_mut().clear());
    }

    pub(super) fn take() -> Vec<AutopilotBisect> {
        PUBLISHED.with(|published| std::mem::take(&mut *published.borrow_mut()))
    }
}

/// The progress a test's watch published, for a test that walks the states a bisect goes through.
#[cfg(test)]
impl Core {
    pub(crate) fn clear_bisect_spy(&self) {
        bisect_spy::clear();
    }

    pub(crate) fn take_bisect_spy(&self) -> Vec<AutopilotBisect> {
        bisect_spy::take()
    }
}

/// What a watch found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchOutcome {
    /// There is nothing the crew merged that the checks have not cleared.
    NothingToWatch,
    /// The repository defines no checks, so there is nothing to watch with. It is never reported as healthy.
    NoChecks,
    /// The checks pass on the tip; the merges up to it are green.
    Healthy { cleared: usize },
    /// The break was a crew merge and the crew was certain; it reverted it.
    Reverted {
        task_id: String,
        revert_commit: String,
    },
    /// The checks fail and the crew is not certain, or the cause is not a crew merge. A person decides.
    NeedsPerson {
        why: String,
        culprit: Option<String>,
        dependents: Vec<String>,
    },
}

const CHECK_TIME: Duration = Duration::from_secs(15 * 60);
/// The most characters of a failing run's output a row keeps: the end of a log is what says why it failed.
const FAILED_OUTPUT_MAX: usize = 600;
/// Why a certain break is certain, in the words a Review row shows.
const CERTAIN_REASON: &str = "Bisect found this change as the first failing commit.";

/// The first repository check that failed at a commit, as the watch observed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FailedRun {
    /// The run of the repository's checks this failure was observed in: the first run of a watch is 1.
    run: u64,
    command: String,
    exit_code: Option<i32>,
    output: String,
}

/// The last `max` characters of `text`, cut on a character boundary.
fn tail_chars(text: &str, max: usize) -> String {
    let len = text.chars().count();
    text.chars().skip(len.saturating_sub(max)).collect()
}

/// A failing run's output as a row keeps it: redacted whole, then cut to its end. Cutting first could start inside a
/// credential and drop the label the redactor needs.
fn failed_output(log: &str) -> String {
    tail_chars(&crate::crew::redact(log), FAILED_OUTPUT_MAX)
}

/// The first failing command at the scratch checkout's current commit, or none when every command passed. `run` numbers
/// the run of the repository's checks this is, so a row can name the one that made the cause certain.
async fn passes(scratch: &Scratch, commands: &[String], run: u64) -> Option<FailedRun> {
    let deadline = Instant::now() + CHECK_TIME * 2;
    for command in commands {
        // run_line holds a whole command run; boxed to keep it off this watch chain's stack.
        let ran = Box::pin(run_line(command, &scratch.dir, deadline)).await;
        if ran.outcome != CheckOutcome::Pass {
            return Some(FailedRun {
                run,
                command: crate::crew::redact(command),
                exit_code: ran.exit_code.and_then(|code| i32::try_from(code).ok()),
                output: failed_output(&ran.log),
            });
        }
    }
    None
}

async fn passes_at(
    scratch: &Scratch,
    rev: &str,
    commands: &[String],
    run: u64,
) -> Result<Option<FailedRun>> {
    scratch.checkout(rev).await?;
    Ok(passes(scratch, commands, run).await)
}

/// Reverts `record` on the branch, checking the result first with the repository's checks. A repository that defines none has nothing
/// to run: the revert is made and recorded with `verified: false`, so it never reads as checked. The inner error is why it was not done.
pub(super) async fn revert_merge(
    core: &Arc<Core>,
    record: &MergeRecord,
    target: &MergeTarget,
    reason: Option<&str>,
    now: i64,
) -> Result<std::result::Result<String, String>> {
    if let Some(folder) = gitops::checked_out(&target.repo, &target.branch).await? {
        return Ok(Err(format!(
            "{} is checked out in {folder}, and the crew never moves a checked-out branch",
            target.branch
        )));
    }
    let tip = gitops::rev(&target.repo, &target.branch).await?;
    // A branch that no longer holds this merge (reset, rewritten, or another history under the same name) is not reverted.
    if !gitops::contains(&target.repo, &target.branch, &record.merge_commit).await? {
        return Ok(Err(format!(
            "{} no longer holds this merge, so there is nothing to revert on it",
            target.branch
        )));
    }
    let commands = gitops::repo_checks(&target.repo, &record.before_commit).await?;
    let scratch = Scratch::at(&target.repo, &core.config.data_dir.join("crew-merge"), &tip).await?;
    let made = async {
        match gitops::revert(&scratch, &record.merge_commit).await {
            Ok(commit) => {
                // Later merges that depended on this one fail without it, or the revert would not apply. This check's
                // failure is not written on a row, so it carries no run number.
                if !commands.is_empty() && passes(&scratch, &commands, 0).await.is_some() {
                    return Ok(Err(
                        "the checks fail without it, so a later merge depends on it".to_owned(),
                    ));
                }
                Ok(Ok(commit))
            }
            Err(Refused::Conflict) => Ok(Err(
                "a later change touches the same lines, so it cannot be reverted cleanly"
                    .to_owned(),
            )),
            Err(Refused::Other(why)) => Err(CoreError::Git(why)),
        }
    }
    .await;
    scratch.finish().await;
    let commit = match made? {
        Ok(commit) => commit,
        Err(why) => return Ok(Err(why)),
    };
    if gitops::move_branch(&target.repo, &target.branch, &commit, &tip)
        .await
        .is_err()
    {
        return Ok(Err(
            "the branch moved while the revert was checked; try again".to_owned(),
        ));
    }
    core.store
        .set_merge_reverted_because(&record.task_id, &commit, reason)?;
    // The circuit breaker records what this revert means for the areas the merge touched. The merge lock is held by both callers, and
    // a failure here never undoes a revert that already moved the branch: it is written to the ledger and retried at the next merge
    // or revert.
    if let Err(error) = core.area_breaker_after_revert(record, &commit, now) {
        core.area_breaker_failed(&record.task_id, "revert", Some(&commit), &error);
    }
    core.merge_event(
        &record.task_id,
        "reverted",
        &json!({ "revert": commit, "merge": record.merge_commit, "by": "request", "verified": !commands.is_empty() }),
    );
    Ok(Ok(commit))
}

/// `body` with the check that failed, when the watch observed one.
pub(super) fn with_failing_check(mut body: Value, failed: Option<&FailedRun>) -> Value {
    if let Some(failed) = failed {
        body["failing_check"] = json!({
            "command": failed.command,
            "exit_code": failed.exit_code,
            "output": failed.output,
        });
    }
    body
}

/// `body` with the run that made the cause certain. Only a `Found::Certain` break calls this, so an unsure break never
/// carries it.
pub(super) fn with_certain_run(mut body: Value, failed: Option<&FailedRun>) -> Value {
    if let Some(failed) = failed {
        body["certain_run"] = json!({
            "run": failed.run,
            "reason": CERTAIN_REASON,
        });
    }
    body
}

impl Core {
    /// Runs the repository's checks on the branch's tip and, if they fail, finds and reverts the merge that broke it.
    pub async fn crew_watch_main(
        self: &Arc<Self>,
        target: &MergeTarget,
        now: i64,
    ) -> Result<WatchOutcome> {
        let _one_at_a_time = self.crew_merges.lock().await;
        let (repo, branch) = (
            target.repo.to_string_lossy().into_owned(),
            target.branch.clone(),
        );
        let merges: Vec<MergeRecord> = self.store.crew_merges(&repo, &branch)?;
        for record in &merges {
            if self.store.crew_forge_merge(&record.task_id)?.is_some() {
                return Err(CoreError::Invalid(
                    "forge merges use the forge watch; a local revert is not a forge repair".into(),
                ));
            }
        }
        let unwatched: Vec<&MergeRecord> = merges
            .iter()
            .filter(|m| m.watch != "green" && m.review_state != "reverted")
            .collect();
        let Some(first) = unwatched.first() else {
            return Ok(WatchOutcome::NothingToWatch);
        };
        // The checks come from the last commit known good, or from where the first unwatched merge began.
        let boundary = merges
            .iter()
            .rfind(|m| m.watch == "green" && m.review_state != "reverted")
            .map_or_else(|| first.before_commit.clone(), |m| m.merge_commit.clone());
        let commands = gitops::repo_checks(&target.repo, &boundary).await?;
        if commands.is_empty() {
            return Ok(WatchOutcome::NoChecks);
        }
        let tip = gitops::rev(&target.repo, &branch).await?;
        let scratch =
            Scratch::at(&target.repo, &self.config.data_dir.join("crew-merge"), &tip).await?;
        let found = self
            .find_break(&scratch, &target.repo, &boundary, &tip, &commands, &merges)
            .await;
        scratch.finish().await;
        let found = found?;
        match found {
            Found::Healthy => {
                for m in &unwatched {
                    self.store.set_merge_watch(&m.task_id, "green")?;
                }
                Ok(WatchOutcome::Healthy {
                    cleared: unwatched.len(),
                })
            }
            Found::Unsure {
                why,
                culprit,
                dependents,
                failing_check,
                flaky,
            } => {
                if let Some(task) = &culprit {
                    self.store.set_merge_watch(task, "broken")?;
                    self.store.set_merge_needs_person(task, Some(&why))?;
                    let mut body = with_failing_check(
                        json!({ "why": why, "dependents": dependents, "asks": true }),
                        failing_check.as_ref(),
                    );
                    if flaky {
                        body["flaky"] = json!(true);
                    }
                    self.merge_event(task, "main_broken", &body);
                    self.merge_event(
                        task,
                        "person_told",
                        &json!({ "about": "main_broken", "why": why }),
                    );
                }
                Ok(WatchOutcome::NeedsPerson {
                    why,
                    culprit,
                    dependents,
                })
            }
            Found::Certain {
                record,
                failing_check,
            } => {
                let mode = self.merge_mode(&record.task_id)?;
                if mode == Mode::Off {
                    let why = "Autopilot is off, so a person decides the revert.".to_owned();
                    self.store.set_merge_watch(&record.task_id, "broken")?;
                    self.store
                        .set_merge_needs_person(&record.task_id, Some(&why))?;
                    let body = with_certain_run(
                        with_failing_check(
                            json!({ "why": why, "asks": true, "certain": true }),
                            failing_check.as_ref(),
                        ),
                        failing_check.as_ref(),
                    );
                    self.merge_event(&record.task_id, "main_broken", &body);
                    self.merge_event(
                        &record.task_id,
                        "person_told",
                        &json!({ "about": "main_broken", "why": why }),
                    );
                    return Ok(WatchOutcome::NeedsPerson {
                        why,
                        culprit: Some(record.task_id.clone()),
                        dependents: Vec::new(),
                    });
                }
                self.revert_found(&record, target, &merges, now, failing_check.as_ref())
                    .await
            }
        }
    }

    async fn revert_found(
        self: &Arc<Self>,
        record: &MergeRecord,
        target: &MergeTarget,
        merges: &[MergeRecord],
        now: i64,
        failing_check: Option<&FailedRun>,
    ) -> Result<WatchOutcome> {
        let dependents: Vec<String> = merges
            .iter()
            .filter(|m| m.id > record.id && m.review_state != "reverted")
            .map(|m| m.task_id.clone())
            .collect();
        // `revert_merge` re-checks the tip after the revert, so a later merge that needs this one stops it.
        match revert_merge(self, record, target, None, now).await? {
            Ok(revert_commit) => {
                for m in merges.iter().filter(|m| {
                    m.id < record.id && m.watch != "green" && m.review_state != "reverted"
                }) {
                    self.store.set_merge_watch(&m.task_id, "green")?;
                }
                self.merge_event(&record.task_id, "person_told", &json!({ "about": "reverted", "revert": revert_commit, "merge": record.merge_commit }));
                Ok(WatchOutcome::Reverted {
                    task_id: record.task_id.clone(),
                    revert_commit,
                })
            }
            Err(why) => {
                self.store.set_merge_watch(&record.task_id, "broken")?;
                self.store
                    .set_merge_needs_person(&record.task_id, Some(&why))?;
                let body = with_certain_run(
                    with_failing_check(
                        json!({ "why": why, "dependents": dependents, "asks": true }),
                        failing_check,
                    ),
                    failing_check,
                );
                self.merge_event(&record.task_id, "main_broken", &body);
                self.merge_event(
                    &record.task_id,
                    "person_told",
                    &json!({ "about": "main_broken", "why": why }),
                );
                Ok(WatchOutcome::NeedsPerson {
                    why,
                    culprit: Some(record.task_id.clone()),
                    dependents,
                })
            }
        }
    }

    /// Runs the checks at the tip and, if they fail, bisects to the first failing first-parent commit. Every run is
    /// published to the watch read as it happens; the progress is cleared on every way out.
    pub(super) async fn find_break(
        &self,
        scratch: &Scratch,
        repo: &std::path::Path,
        boundary: &str,
        tip: &str,
        commands: &[String],
        merges: &[MergeRecord],
    ) -> Result<Found> {
        let _cleared = BisectGuard(self);
        let mut bisect = Bisect::new(self);
        bisect.begin("checking_tip");
        let tip_failed = self.bisect_at(scratch, tip, commands, &mut bisect).await?;
        if tip_failed.is_none() {
            return Ok(Found::Healthy);
        }
        let unsure = |why: &str,
                      culprit: Option<String>,
                      dependents: Vec<String>,
                      failing_check: Option<FailedRun>,
                      flaky: bool| Found::Unsure {
            why: why.to_owned(),
            culprit,
            dependents,
            failing_check,
            flaky,
        };
        bisect.begin("checking_boundary");
        if self
            .bisect_at(scratch, boundary, commands, &mut bisect)
            .await?
            .is_some()
        {
            return Ok(unsure(
                "The checks already failed before the first merge the crew watches.",
                None,
                Vec::new(),
                tip_failed,
                false,
            ));
        }
        let commits = gitops::first_parents(repo, boundary, tip).await?;
        if commits.is_empty() {
            return Ok(unsure(
                "The checks fail on a commit already known to be good.",
                None,
                Vec::new(),
                tip_failed,
                false,
            ));
        }
        bisect.steps_from(commits.len());
        bisect.begin("bisecting");
        // The first commit that fails, taking the checks to stay broken once broken.
        let (mut low, mut high) = (0usize, commits.len() - 1);
        bisect.window(Some(boundary), Some(tip));
        while low < high {
            let mid = (low + high) / 2;
            if self
                .bisect_at(scratch, &commits[mid], commands, &mut bisect)
                .await?
                .is_none()
            {
                low = mid + 1;
            } else {
                high = mid;
            }
            let after = low
                .checked_sub(1)
                .map_or(boundary, |before| commits[before].as_str());
            bisect.window(Some(after), Some(commits[high].as_str()));
        }
        let culprit = &commits[low];
        let record = match merges.iter().find(|m| &m.merge_commit == culprit) {
            // An already-reverted merge is never reverted again: the branch already holds its revert, and its row keeps the
            // commit that revert made, so a second revert would move the branch without a record matching it.
            Some(merge) if merge.review_state == "reverted" => {
                return Ok(unsure(
                    "The commit that broke the checks is a merge the crew already reverted.",
                    None,
                    Vec::new(),
                    tip_failed,
                    false,
                ));
            }
            Some(merge) => merge,
            None => {
                return Ok(unsure(
                    "The commit that broke the checks is not a merge the crew made.",
                    None,
                    Vec::new(),
                    tip_failed,
                    false,
                ));
            }
        };
        let later: Vec<String> = merges
            .iter()
            .filter(|m| m.id > record.id && m.review_state != "reverted")
            .map(|m| m.task_id.clone())
            .collect();
        // Fails with the merge, twice; passes without it. The last run that fails is the one a row names.
        bisect.begin("confirming");
        let mut culprit_failed = self
            .bisect_at(scratch, culprit, commands, &mut bisect)
            .await?;
        let mut again = culprit_failed.is_some();
        if again {
            let second = self
                .bisect_at(scratch, culprit, commands, &mut bisect)
                .await?;
            again = second.is_some();
            if let Some(failed) = second {
                culprit_failed = Some(failed);
            }
        }
        bisect.begin("checking_parent");
        let parent = gitops::parent(repo, culprit).await?;
        let clean = self
            .bisect_at(scratch, &parent, commands, &mut bisect)
            .await?
            .is_none();
        if !again || !clean {
            return Ok(unsure(
                "The failure does not reproduce the same way with and without that merge, so it may be flaky.",
                Some(record.task_id.clone()),
                later,
                culprit_failed.or(tip_failed),
                true,
            ));
        }
        Ok(Found::Certain {
            record: Box::new(record.clone()),
            failing_check: culprit_failed,
        })
    }

    /// Runs the checks at `rev` through the tracker: it publishes the commit while the run is in flight and records the answer.
    async fn bisect_at(
        &self,
        scratch: &Scratch,
        rev: &str,
        commands: &[String],
        bisect: &mut Bisect<'_>,
    ) -> Result<Option<FailedRun>> {
        bisect.testing(rev);
        let failed = passes_at(scratch, rev, commands, bisect.next_run()).await?;
        bisect.checked(rev, failed.is_none());
        Ok(failed)
    }
}

pub(super) enum Found {
    Healthy,
    Unsure {
        why: String,
        culprit: Option<String>,
        dependents: Vec<String>,
        failing_check: Option<FailedRun>,
        flaky: bool,
    },
    Certain {
        record: Box<MergeRecord>,
        failing_check: Option<FailedRun>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_failed_output_is_redacted_before_it_is_cut() {
        // A GitHub token is `ghp_` and 36 alphanumerics ending at a word boundary, hence the space between secrets.
        let secret = format!("ghp_{}", "Zq".repeat(18));
        assert!(crate::crew::redact(&secret).contains("[redacted]"));
        // A secret and its space take 41 characters. With 7 more, the log is 30 * 41 + 7 = 1237 long and the last 600
        // start at 637, which is 637 mod 41 = 22 into a secret: its label is gone and 18 payload characters remain.
        let log = format!("{}{}", format!("{secret} ").repeat(30), "y".repeat(7));
        let cut_first = tail_chars(&log, FAILED_OUTPUT_MAX);
        // Premise: cutting first drops the label and leaves a short bare payload for the redactor to miss.
        assert!(!cut_first.starts_with("ghp_"), "{cut_first}");
        assert!(cut_first.contains("ZqZqZqZq"), "{cut_first}");
        let kept = failed_output(&log);
        assert!(!kept.contains("ZqZqZqZq"), "{kept}");
        assert!(kept.chars().count() <= FAILED_OUTPUT_MAX, "{kept}");
    }

    #[test]
    fn a_certain_break_stores_the_run_and_why() {
        let failed = FailedRun {
            run: 6,
            command: "cargo test".to_owned(),
            exit_code: Some(1),
            output: "failed".to_owned(),
        };
        let body = with_certain_run(
            with_failing_check(serde_json::json!({ "why": "main broke" }), Some(&failed)),
            Some(&failed),
        );
        assert_eq!(body["failing_check"]["command"], "cargo test");
        assert_eq!(body["certain_run"]["run"], 6);
        assert_eq!(body["certain_run"]["reason"], CERTAIN_REASON);

        // A break the watch was not sure of carries no certain run.
        let unsure = with_certain_run(with_failing_check(serde_json::json!({}), None), None);
        assert!(unsure.get("certain_run").is_none(), "{unsure}");
    }
}
