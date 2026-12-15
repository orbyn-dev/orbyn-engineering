//! Read-only, revision-bound automated checks. A Crew run and an engine run have
//! different identities. The last report can identify a gate only for one attempt.
use std::path::{Path, PathBuf};

use orbyn_contracts::{
    CheckOutcome, GateDecider, GateDecision, GateStage, ThreadGateEvidence,
    ThreadGateStatus as Status,
};

use crate::app::Core;
use crate::error::Result;
use crate::source_control::git::{git_hardened, text};

async fn repository(root: &Path) -> Option<PathBuf> {
    let top = git_hardened(root, &["rev-parse", "--show-toplevel"])
        .await
        .ok()?;
    if std::fs::canonicalize(text(&top)).ok()? != std::fs::canonicalize(root).ok()? {
        return None;
    }
    let common = git_hardened(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await
    .ok()?;
    std::fs::canonicalize(text(&common)).ok()
}

async fn checkout(project: &Path, worker: &Path) -> Option<(String, bool)> {
    if repository(project).await? != repository(worker).await? {
        return None;
    }
    let head = crate::crew::verify::head(worker).await?;
    let dirty = !git_hardened(
        worker,
        &[
            "status",
            "--porcelain",
            "--untracked-files=normal",
            "--ignore-submodules=none",
        ],
    )
    .await
    .ok()?
    .is_empty()
        || !crate::crew::index_flags::flagged(worker)
            .await
            .ok()?
            .is_empty();
    if crate::crew::verify::head(worker).await? != head {
        return None;
    }
    Some((head.as_str().to_owned(), dirty))
}

impl Core {
    /// Returns no private text, path, check details or authority to act on a result.
    pub async fn thread_gate_evidence(
        &self,
        thread: &str,
        run: &str,
    ) -> Result<ThreadGateEvidence> {
        self.crew_preview_only()?;
        let mut result = ThreadGateEvidence {
            status: Status::Unknown,
            reviewed_commit: None,
            current_commit: None,
            task_id: None,
        };
        let Some((task, binding)) = self.store.crew_task_for_worker(thread)? else {
            return Ok(result);
        };
        if binding.last_report_run.as_deref() != Some(run)
            || self.store.run(run)?.thread_id != thread
        {
            return Ok(result);
        }
        let worker = self.store.thread(thread)?;
        let lead = self.store.thread(&binding.lead_thread_id)?;
        let project = self.store.project(&worker.project_id)?;
        if lead.project_id != worker.project_id || !project.trusted {
            return Ok(result);
        }
        result.task_id = Some(task.id.clone());
        let Some(path) = binding.worktree.as_deref() else {
            return Ok(result);
        };
        if binding.attempts != 1 || path != worker.cwd {
            return Ok(result);
        }
        let gates: Vec<_> = self
            .store
            .crew_gates(&task.id)?
            .into_iter()
            .filter(|g| g.stage == GateStage::Checks)
            .collect();
        let [gate] = gates.as_slice() else {
            if gates.is_empty() && task.state == "verifying" {
                result.status = Status::Pending;
            }
            return Ok(result);
        };
        let Some(key) = self.store.crew_answer_key(&task.id)? else {
            return Ok(result);
        };
        if gate.subject != key.brief
            || key.brief.as_str() != task.id
            || gate.run_id.as_str() != task.run_id
            || gate.crew_id != key.crew_id
            || gate.decided_by != GateDecider::Code
            || gate.evidence.is_empty()
            || gate.evidence.len() != key.checks.len()
        {
            return Ok(result);
        }
        let evidence = self.store.crew_evidence(&task.id)?;
        let mut reviewed = None;
        let mut failed = false;
        for check in &key.checks {
            let Some(row) = evidence
                .iter()
                .find(|e| e.check == check.id && gate.evidence.contains(&e.id))
            else {
                return Ok(result);
            };
            // The verifier appends its dirty warning to this capped field. If
            // it could have been clipped entirely, exact proof is unavailable.
            let limit = check
                .does_not_prove
                .as_ref()
                .map_or(crate::crew::verify::NOT_PROVEN, |s| s.as_str());
            if row.run_id != gate.run_id
                || row.crew_id != gate.crew_id
                || row.commit.as_str().bytes().all(|b| b == b'0')
                || limit.chars().count() >= 1000
                || row.does_not_prove.as_str() != limit
                || reviewed
                    .replace(&row.commit)
                    .is_some_and(|prior| prior != &row.commit)
            {
                return Ok(result);
            }
            match row.outcome {
                CheckOutcome::Pass => {}
                CheckOutcome::Fail | CheckOutcome::Error => failed = true,
                CheckOutcome::Skipped => return Ok(result),
            }
        }
        let Some(commit) = reviewed else {
            return Ok(result);
        };
        let status = match (gate.decision, failed) {
            (GateDecision::Pass, false) => Status::Passed,
            (GateDecision::Fail, true) => Status::Blocked,
            _ => return Ok(result),
        };
        let Some((head, dirty)) = checkout(Path::new(&project.path), Path::new(path)).await else {
            return Ok(result);
        };
        // A second attempt or another checks gate can appear while git runs.
        if !self.store.crew_run(&task.id)?.is_some_and(|now| {
            now.attempts == 1
                && now.last_report_run == binding.last_report_run
                && now.worker_thread_id == binding.worker_thread_id
                && now.worktree == binding.worktree
        }) || self
            .store
            .crew_gates(&task.id)?
            .iter()
            .filter(|g| g.stage == GateStage::Checks)
            .count()
            != 1
        {
            return Ok(result);
        }
        result.status = if dirty || head != commit.as_str() {
            Status::Stale
        } else {
            status
        };
        result.reviewed_commit = Some(commit.as_str().to_owned());
        result.current_commit = Some(head);
        Ok(result)
    }
}
