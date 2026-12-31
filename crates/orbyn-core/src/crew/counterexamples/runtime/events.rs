//! Persisted Chief-thread finding events for Counterexamples.

use orbyn_contracts::{AgUiEvent, CounterexampleFinding};
use serde_json::json;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::git::{git_hardened_capped, head_commit_blocking};

/// The persisted Chief-thread finding event and its plain fallback message.
pub(super) fn finding_events(finding: &CounterexampleFinding) -> Vec<AgUiEvent> {
    let message_id = format!("crew-counterexample-{}", finding.id);
    let payload = json!({
        "findingId": finding.id, "digest": finding.digest, "projectId": finding.project_id,
        "scenarioId": finding.scenario_id, "scenarioVersion": finding.scenario_version,
        "runId": finding.run_id, "title": finding.title, "summary": finding.summary,
        "violation": finding.violation, "confidence": finding.confidence,
        "earliest": finding.earliest, "reducedSteps": finding.reduced.as_ref().map(|r| r.steps.len()),
        "ownerBotId": finding.assignment.as_ref().map(|one| &one.owner_bot_id),
        "verifierBotId": finding.assignment.as_ref().and_then(|one| one.verifier_bot_id.as_ref()),
        "messageId": message_id,
    });
    let body = format!(
        "**Counterexample** — {}\n\n{}\n\nOpen the finding card to replay it.",
        finding.title, finding.summary
    );
    vec![
        AgUiEvent::Custom {
            name: "crew.counterexample_finding".into(),
            value: payload,
        },
        AgUiEvent::TextMessageStart {
            message_id: message_id.clone(),
            role: "assistant".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: message_id.clone(),
            delta: body,
        },
        AgUiEvent::TextMessageEnd { message_id },
    ]
}

impl Core {
    pub(crate) async fn scenario_revision(
        &self,
        project: &str,
        thread: Option<&str>,
    ) -> Result<String> {
        let Some(root) = self.scenario_checkout_root(project, thread)? else {
            return Ok("runner".into());
        };
        let bytes =
            git_hardened_capped(&root, &["rev-parse", "--verify", "HEAD^{commit}"], 128).await?;
        let sha = String::from_utf8_lossy(&bytes).trim().to_owned();
        if sha.is_empty() {
            return Err(CoreError::Git(
                "The checkout has no readable HEAD revision.".into(),
            ));
        }
        Ok(sha)
    }

    /// The same checkout revision read as [`Self::scenario_revision`], blocking so an answer
    /// transaction can re-resolve the root and re-read HEAD before it commits. A non-Git project
    /// keeps the `runner` sentinel; a Git read error fails closed.
    pub(crate) fn scenario_revision_blocking(
        &self,
        project: &str,
        thread: Option<&str>,
    ) -> Result<String> {
        let Some(root) = self.scenario_checkout_root(project, thread)? else {
            return Ok("runner".into());
        };
        head_commit_blocking(&root)
    }

    /// The checkout root whose revision a run or comparison binds, or `None` for a non-Git
    /// project. A Git read error fails closed instead of recording a placeholder revision.
    pub(crate) fn scenario_checkout_root(
        &self,
        project: &str,
        thread: Option<&str>,
    ) -> Result<Option<std::path::PathBuf>> {
        let owner = self.store.project(project)?;
        if !owner.is_git {
            return Ok(None);
        }
        let mut root = std::path::PathBuf::from(&owner.path);
        if let Some(thread_id) = thread {
            let thread = self.store.thread(thread_id)?;
            if let Some(worktree) = thread.worktree {
                root = std::path::PathBuf::from(worktree.path);
            }
        }
        Ok(Some(root))
    }
}
