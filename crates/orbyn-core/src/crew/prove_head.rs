//! A person's proof of a task's checks on its pull request's current head (frame `runpage-stale`, "Run the checks again"). The
//! key's checks run again, in a checkout of their own, on the commit the forge says the pull request is at now, and the Evidence
//! is stored keyed to that commit (`crew_head_proofs`). The Run page then has a proof for the head it compares with the pull
//! request's, and the stale banner clears when it passed. It is not [`Core::crew_rerun_checks`], which runs in the task's own
//! checkout and stores nothing.
//!
//! It changes no state (SPEC.md H7), stores no Evidence or Gate in the task's own tables (Review and the merge proof count every
//! one of those as the task's verification of its own commit), and never moves the merge: the forge lane still pins the commit
//! it published and sends the merge only for that commit. Person only: the route is local only and listed in
//! `changes::STATE_CHANGING`, and no Crew tool calls this.
//!
//! Order, each step failing closed:
//! 0. the task's project must be known and trusted ([`CoreError::FolderUntrusted`], as every trust-gated route answers), because a
//!    new head can carry commits someone else pushed and running the checks runs that code. This is first: nothing is claimed or
//!    written, no forge is asked, nothing is fetched and no scratch folder is made for an untrusted or unknown project.
//! 1. the task must exist, be a work task, be `passed`, have a key and a forge intent the forge numbered. One run at a time on the
//!    device (the claim a re-run and a live verification use) and a gap of [`MIN_GAP_SECS`] between two proofs of one task.
//! 2. one transaction takes the claim and writes the intent row `crew.task.prove_head`, before the forge is asked or a command runs.
//! 3. the pull request is read from the forge through the pinned origin (`crew_pull`): the same number, source and target the intent
//!    published, and open. Its head is the commit to prove, in full.
//! 4. that commit is fetched as an object only and checked out detached in a scratch folder under the data folder, never in the
//!    person's checkout or the task's own. The folder's HEAD must be that commit.
//! 5. every command of the key is screened as a re-run's is, and the verifier runs the rest inside the shorter of the task's budget
//!    and [`PROOF_MAX`]. The key's protected paths are compared with the record taken when the task started.
//! 6. one transaction stores the proof when the verifier decided (a verdict of pass or fail), writes the outcome row (counts and the
//!    head, never a command) and lets the claim go. The scratch folder is removed on every path.
//!
//! The work runs on its own task, so a caller that goes away mid-run does not leave the claim set or the outcome row unwritten.
//! The answer has counts and outcomes. It has no command, output or claim of a check (SPEC.md H1).

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::{CheckOutcome, CrewHeadProofDone, CrewRerunGate as Gate};
use serde_json::json;

use super::autopilot::Screened;
use super::autopilot::merge::{Scratch, clear_scratch};
use super::lifecycle::is_final;
use super::valid_id;
use super::verify::Rerun;
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::forge::crew::{CrewRepository, crew_pull};
use crate::source_control::git::{git, text};
use crate::store::{ForgeMerge, HeadProof, ProofOutcome};

/// The longest a proof may take in all, whatever the task's budget was.
pub const PROOF_MAX: Duration = Duration::from_secs(30 * 60);
/// The least time between the end of one proof of a task and the next.
pub const MIN_GAP_SECS: i64 = 10;
/// Where the scratch checkouts live under the data folder.
const ROOT: &str = "crew-proof";

impl Core {
    /// Runs the key's checks on the pull request's current head for the person. See the module for the order and what each
    /// failure leaves behind.
    pub async fn crew_prove_head(
        self: &Arc<Self>,
        task_id: &str,
        actor: &str,
    ) -> Result<CrewHeadProofDone> {
        self.prove_within(task_id, actor, PROOF_MAX, MIN_GAP_SECS)
            .await
    }

    /// [`Self::crew_prove_head`] with its own upper bound on the whole run and gap, so a test can use short ones.
    pub(super) async fn prove_within(
        self: &Arc<Self>,
        task_id: &str,
        actor: &str,
        cap: Duration,
        gap: i64,
    ) -> Result<CrewHeadProofDone> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        if self.store.crew_task(task_id)?.is_none() || !self.store.crew_task_is_work(task_id)? {
            return Err(CoreError::NotFound(format!("crew task {task_id}")));
        }
        self.require_trusted_project_of(task_id)?;
        let (task, run, intent) = self.store.begin_crew_head_proof(task_id, actor, gap)?;
        let core = self.clone();
        let (id, who) = (task.id.clone(), actor.to_owned());
        // A spawned task does not inherit the test's forge fixture, so it is carried over.
        #[cfg(test)]
        let fixture = crate::source_control::forge::current_crew_fixture();
        let work = tokio::spawn(async move {
            // The run is a task of its own, so a panic in it is a `JoinError` here and the claim is still let go.
            let inner = core.clone();
            let ran = tokio::spawn(async move {
                let run_it = inner.prove_claimed(&task, &run, &intent, cap);
                #[cfg(test)]
                let run_it = crate::source_control::forge::with_crew_fixture_if(fixture, run_it);
                run_it.await
            });
            let done = match ran.await {
                Ok(done) => done,
                Err(_) => Err(CoreError::Internal(
                    "The proof stopped unexpectedly.".into(),
                )),
            };
            let (proof, action, detail) = match &done {
                Ok((done, proof)) => (
                    proof.as_ref(),
                    "crew.task.prove_head_done",
                    json!({ "pull": done.pull, "head": done.head, "total": done.total,
                        "ran": done.ran, "passed": done.passed, "refused": done.refused,
                        "skipped": done.skipped, "gate": done.gate }),
                ),
                Err(error) => (
                    None,
                    "crew.task.prove_head_failed",
                    json!({ "error": error.code() }),
                ),
            };
            if let Err(write) = core
                .store
                .finish_crew_head_proof(&id, &who, proof, action, detail)
            {
                tracing::warn!(%write, "could not record the end of a crew proof on a pull request's head");
            }
            done.map(|(done, _)| done)
        });
        work.await
            .map_err(|_| CoreError::Internal("The proof did not finish.".into()))?
    }

    /// The trust gate: the task's project (through its run's lead thread) must be known and trusted, else
    /// [`CoreError::FolderUntrusted`], the error every trust-gated route answers. A new head can carry commits someone else pushed
    /// and the proof runs the key's commands on it, so this fails closed (a task with no run, a thread that is gone or a project
    /// that is removed counts as not trusted) and runs before the claim, the intent row, the forge, a fetch or a scratch folder.
    fn require_trusted_project_of(&self, task_id: &str) -> Result<()> {
        let project = match self.project_of_task(task_id)? {
            Some(id) => self.store.project(&id),
            None => return Err(CoreError::FolderUntrusted),
        };
        match project {
            Ok(project) if project.trusted => Ok(()),
            Ok(_) | Err(CoreError::NotFound(_)) => Err(CoreError::FolderUntrusted),
            Err(error) => Err(error),
        }
    }

    /// The part that asks the forge and runs commands, with the claim held and the intent row written.
    async fn prove_claimed(
        &self,
        task: &crate::store::CrewTask,
        run: &crate::store::CrewRun,
        intent: &ForgeMerge,
        cap: Duration,
    ) -> Result<(CrewHeadProofDone, Option<HeadProof>)> {
        #[cfg(test)]
        assert!(
            !tests_panic::take(&task.id),
            "a proof that panics, for the test of it"
        );
        let key = self
            .store
            .crew_answer_key(&task.id)?
            .ok_or_else(|| CoreError::Unsupported("The task has no key.".into()))?;
        let number = intent
            .pull
            .ok_or_else(|| CoreError::Unsupported("The task has no pull request.".into()))?;
        let repo = Path::new(&intent.repo);
        let head = self.pull_head_to_prove(repo, intent, number).await?;

        // A crash leaves a folder here and nothing else removes it; only one proof runs at a time (the claim), so any folder in
        // this root now is one of those.
        let root = self.config.data_dir.join(ROOT);
        clear_scratch(&root).await;
        let scratch = Scratch::at(repo, &root, &head).await?;
        let judged = self.prove_in(&scratch, task, run, &key, &head, cap).await;
        scratch.finish().await;
        let (done, outcome, evidence) = judged?;
        let proof = outcome.map(|outcome| HeadProof {
            task_id: task.id.clone(),
            head: head.clone(),
            outcome,
            evidence,
            proved_unix: crate::util::unix_now(),
        });
        Ok((
            CrewHeadProofDone {
                pull: u32::try_from(number).unwrap_or(u32::MAX),
                head,
                ..done
            },
            proof,
        ))
    }

    /// The pull request's current head, in full, fetched into the person's repository as an object only: the forge's own answer for
    /// the pull request the intent published, through the origin the intent pinned.
    async fn pull_head_to_prove(
        &self,
        repo: &Path,
        intent: &ForgeMerge,
        number: u64,
    ) -> Result<String> {
        if text(&git(repo, &["remote", "get-url", "origin"]).await?) != intent.remote {
            return Err(CoreError::Invalid(
                "The repository's origin changed since the pull request was published.".into(),
            ));
        }
        let selected = CrewRepository::from_remote(&intent.remote)?;
        let receipt = crew_pull(&selected, repo, number).await?;
        if receipt.number != number
            || receipt.source != intent.source
            || receipt.target != intent.branch
        {
            return Err(CoreError::Invalid(
                "The pull request is not the one this task published.".into(),
            ));
        }
        if receipt.state != "open" {
            return Err(CoreError::CrewTaskBusy(format!(
                "The pull request is {}. There is no current head to prove.",
                receipt.state
            )));
        }
        let head = receipt.head;
        git(repo, &["fetch", "--no-tags", &intent.remote, &head]).await?;
        let found = text(
            &git(
                repo,
                &["rev-parse", "--verify", &format!("{head}^{{commit}}")],
            )
            .await?,
        );
        if found != head {
            return Err(CoreError::Invalid(
                "The pull request's head could not be fetched.".into(),
            ));
        }
        Ok(head)
    }

    /// Screens and runs the key in the scratch checkout, and says what the verifier decided. The Evidence is the proof's own.
    async fn prove_in(
        &self,
        scratch: &Scratch,
        task: &crate::store::CrewTask,
        run: &crate::store::CrewRun,
        key: &orbyn_contracts::AnswerKey,
        head: &str,
        cap: Duration,
    ) -> Result<(
        CrewHeadProofDone,
        Option<ProofOutcome>,
        Vec<orbyn_contracts::Evidence>,
    )> {
        let mut refused: Vec<(String, &'static str)> = Vec::new();
        for check in &key.checks {
            let Some(command) = check.command() else {
                continue;
            };
            let screened = self
                .crew_screen_command(
                    &scratch.dir,
                    run.base_commit.as_deref(),
                    &key.protected_paths,
                    &command,
                )
                .await;
            if let Screened::Refused(rule) = screened {
                refused.push((check.id.as_str().to_owned(), rule));
            }
        }
        let kept = Mutex::new(Vec::new());
        let proof = Rerun {
            refused: &refused,
            cap,
            kept: Some(&kept),
        };
        let verdict = self
            .judge(task, run, key, &scratch.dir, false, Some(&proof))
            .await
            .map_err(|error| {
                let why: String = super::redact(&error.message).chars().take(200).collect();
                CoreError::Unsupported(format!("The checks could not be run: {why}"))
            })?;
        // The folder must be the commit that was asked for: a proof for any other is a proof of nothing.
        if verdict.commit.as_str() != head {
            return Err(CoreError::Internal(
                "The checkout was not at the pull request's head.".into(),
            ));
        }
        let decided = !(verdict.evidence.is_empty() || verdict.undecided());
        let (gate, outcome) = if !decided {
            (Gate::None, None)
        } else if verdict.passed() {
            (Gate::Pass, Some(ProofOutcome::Passed))
        } else {
            (Gate::Fail, Some(ProofOutcome::Failed))
        };
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let ran = verdict
            .checks
            .iter()
            .filter(|c| {
                c.outcome != CheckOutcome::Skipped
                    && !refused.iter().any(|(id, _)| id == c.check.as_str())
            })
            .count();
        let evidence = kept
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok((
            CrewHeadProofDone {
                task: task.id.clone(),
                pull: 0,
                head: String::new(),
                total: count(key.checks.len()),
                ran: count(ran),
                passed: count(verdict.passes),
                refused: count(refused.len()),
                skipped: count(verdict.not_verified.len()),
                gate,
                refused_checks: is_final(&task.state)
                    .then(|| refused.iter().map(|(check, _)| check.clone()).collect()),
            },
            outcome,
            evidence,
        ))
    }
}

/// Makes the proof of one task panic, so a test can see that the claim is let go.
#[cfg(test)]
pub(super) mod tests_panic {
    use std::sync::Mutex;

    static TASKS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    pub fn arm(task: &str) {
        TASKS.lock().unwrap().push(task.to_owned());
    }

    /// True once for a task that was armed.
    pub fn take(task: &str) -> bool {
        let mut tasks = TASKS.lock().unwrap();
        let before = tasks.len();
        tasks.retain(|t| t != task);
        tasks.len() < before
    }
}
