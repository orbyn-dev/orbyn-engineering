//! A person's proof of a task's checks on its pull request's head, at rest (migration 101). Three steps, each in one transaction:
//! `begin_crew_head_proof` checks the task, takes the claim a re-run uses and writes the intent row (`crew.task.prove_head`) before
//! any command runs (architecture rule 6); `finish_crew_head_proof` stores the proof, writes the outcome row and lets the claim go.
//! The reads answer the Run page.
//!
//! The Evidence is kept in `crew_head_proofs`, keyed to the head commit, and never in `crew_evidence` or `crew_gates`: Review and the
//! merge proof count every Evidence and Gate of a task as the task's own verification, and the protocol's Evidence names no commit
//! but the one it ran on, so a proof on a later head would otherwise change what a reviewer is told. The task's state is never
//! changed here (SPEC.md H7).

use orbyn_contracts::Evidence;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use super::Store;
use super::crew::{CrewTask, find_task};
use super::crew_merge_forge::ForgeMerge;
use super::crew_rerun::{Claim, audit, busy, require_trusted_task_project, take_claim};
use super::crew_runs::{CrewRun, find_run};
use crate::error::{CoreError, Result};

/// The proofs one task keeps; the oldest go when a newer one is stored.
const KEPT: i64 = 10;

/// What the verifier decided on one head. A run that decided nothing stores nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProofOutcome {
    Passed,
    Failed,
}

impl ProofOutcome {
    /// The stored word, which is also the one the run read carries.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
        }
    }

    fn of(word: &str) -> Option<Self> {
        match word {
            "passed" => Some(Self::Passed),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// One stored proof: the head the checks ran on, in full, the verdict and the Evidence the verifier wrote.
#[derive(Clone, Debug)]
pub struct HeadProof {
    pub task_id: String,
    pub head: String,
    pub outcome: ProofOutcome,
    pub evidence: Vec<Evidence>,
    pub proved_unix: i64,
}

impl Store {
    /// Checks the task's project trust, the task state, takes the claim and writes the intent row in one transaction. A task with an
    /// untrusted or missing project is `FolderUntrusted`; one that is not `passed`, has no key, or has no forge intent the forge
    /// numbered is `Unsupported` or `CrewTaskBusy`, with nothing written. Answers the task, its run and the forge intent the proof reads.
    pub fn begin_crew_head_proof(
        &self,
        task_id: &str,
        actor: &str,
        min_gap_secs: i64,
    ) -> Result<(CrewTask, CrewRun, ForgeMerge)> {
        self.commit(|tx, _| {
            let task = find_task(tx, task_id)?;
            let run = find_run(tx, task_id);
            let owner = run
                .as_ref()
                .map_or(task.crew_id.as_str(), |r| r.lead_thread_id.as_str());
            require_trusted_task_project(tx, owner)?;
            let run = run.map_err(|_| CoreError::Unsupported("The task has no run.".into()))?;
            let intent = self
                .crew_forge_merge(task_id)?
                .filter(|intent| intent.pull.is_some())
                .ok_or_else(|| CoreError::Unsupported("The task has no pull request.".into()))?;
            let pull = intent.pull;
            let keyed: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM crew_answer_keys WHERE task_id = ?1)",
                [task_id],
                |row| row.get(0),
            )?;
            if !keyed {
                return Err(CoreError::Unsupported("The task has no key.".into()));
            }
            if task.state != "passed" {
                return Err(busy(&format!(
                    "The task is {}. Only a task that passed has a pull request's head to prove.",
                    task.state
                )));
            }
            take_claim(
                tx,
                &run,
                &Claim {
                    actor,
                    action: "crew.task.prove_head",
                    gap_prefix: "crew.task.prove_head%",
                    detail: json!({ "state": task.state, "pull": pull }),
                    min_gap_secs,
                },
            )?;
            Ok((task, run, intent))
        })
    }

    /// Stores the proof when there is one, writes the outcome row (`action`, counts only in `detail`) and lets the claim go, in
    /// one transaction. The newest [`KEPT`] proofs of the task stay. A proof for a head the task already has replaces it.
    pub fn finish_crew_head_proof(
        &self,
        task_id: &str,
        actor: &str,
        proof: Option<&HeadProof>,
        action: &str,
        detail: Value,
    ) -> Result<()> {
        let body = proof
            .map(|proof| serde_json::to_string(&proof.evidence))
            .transpose()?;
        self.commit(|tx, _| {
            if let (Some(proof), Some(body)) = (proof, &body) {
                tx.execute(
                    "INSERT OR REPLACE INTO crew_head_proofs (task_id, head, outcome, evidence, proved_unix)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        task_id,
                        proof.head,
                        proof.outcome.as_str(),
                        body,
                        proof.proved_unix
                    ],
                )?;
                tx.execute(
                    "DELETE FROM crew_head_proofs WHERE task_id = ?1 AND rowid NOT IN (
                         SELECT rowid FROM crew_head_proofs WHERE task_id = ?1
                         ORDER BY proved_unix DESC, rowid DESC LIMIT ?2)",
                    params![task_id, KEPT],
                )?;
            }
            audit(tx, actor, action, task_id, detail)?;
            tx.execute(
                "UPDATE crew_runs SET verifying_since = NULL
                 WHERE task_id = ?1
                   AND (SELECT state FROM crew_tasks WHERE id = ?1) <> 'verifying'",
                [task_id],
            )?;
            Ok(())
        })
    }

    /// The newest proof a task has, if any: the one the run read answers.
    pub fn crew_head_proof(&self, task_id: &str) -> Result<Option<HeadProof>> {
        self.head_proof_row(
            "WHERE task_id = ?1 ORDER BY proved_unix DESC, rowid DESC LIMIT 1",
            params![task_id],
        )
    }

    /// The proof a task has for exactly one head, if any.
    pub fn crew_head_proof_at(&self, task_id: &str, head: &str) -> Result<Option<HeadProof>> {
        self.head_proof_row("WHERE task_id = ?1 AND head = ?2", params![task_id, head])
    }

    fn head_proof_row(&self, tail: &str, args: impl rusqlite::Params) -> Result<Option<HeadProof>> {
        let row = self
            .reader()
            .query_row(
                &format!(
                    "SELECT task_id, head, outcome, evidence, proved_unix FROM crew_head_proofs {tail}"
                ),
                args,
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, i64>(4)?,
                    ))
                },
            )
            .optional()?;
        row.map(|(task_id, head, outcome, evidence, proved_unix)| {
            Ok(HeadProof {
                task_id,
                head,
                outcome: ProofOutcome::of(&outcome)
                    .ok_or_else(|| CoreError::Internal("a stored proof has no verdict".into()))?,
                evidence: serde_json::from_str(&evidence)?,
                proved_unix,
            })
        })
        .transpose()
    }
}
