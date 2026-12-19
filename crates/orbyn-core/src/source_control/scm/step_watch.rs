//! Observe structured CI receipts only. No comments, tool calls, prompts or worker starts.
mod decisions;

use std::collections::BTreeMap;
use std::path::Path;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::forge::{
    Forge,
    crew::{CrewCheckState, CrewRepository, ObservedCheck, observed_head_checks, observed_pull},
};
use crate::source_control::git::{git_hardened, text};
use crate::store::step_watches::Observation;
use crate::util::{local_device_name, new_id, now};
use orbyn_contracts::{ReviewStepWatch, StartStepWatch, StepWatch, StepWatchCheck};

use super::step_watch_kernel::{
    STEP_WATCHES_QUERY_KEY, StepWatchFilter, StepWatchQuery, StepWatchReader,
};
use super::watch::MAX_WATCH_FAILURES;

/// Single-owner runner lease for the Step Watch polling pass.
const STEP_WATCH_RUNNER_JOB: &str = "step-watch";
const STEP_WATCH_LEASE_TTL_SECS: u64 = 120;
const STEP_WATCH_STUCK_TIMEOUT_SECS: u64 = 900;

async fn repository(cwd: &Path) -> Result<CrewRepository> {
    let remote = git_hardened(cwd, &["remote", "get-url", "origin"]).await?;
    CrewRepository::for_checkout(cwd, &text(&remote)).await
}

fn changed() -> CoreError {
    CoreError::Invalid(
        "The watched failure changed or could not be verified. Refresh the step before reviewing."
            .into(),
    )
}

enum Sample {
    Closed(String),
    Checks(String, Vec<(String, StepWatchCheck)>),
    Limited,
    Offline,
    Revoked,
}

fn checks_for(
    context: &CrewRepository,
    number: u32,
    head: &str,
    receipts: Vec<ObservedCheck>,
) -> Sample {
    if receipts.len() > 1000
        || receipts.iter().any(|r| {
            r.receipt.head != head || r.receipt.name.trim().is_empty() || r.receipt.name.len() > 512
        })
    {
        return Sample::Limited;
    }
    let path = if context.forge == Forge::GitHub {
        format!("pull/{number}/checks")
    } else {
        format!("-/merge_requests/{number}/pipelines")
    };
    let url = format!("https://{}/{}/{path}", context.host, context.repository);
    let mut checks = Vec::with_capacity(receipts.len());
    for check in receipts {
        let r = check.receipt;
        let name: String = r
            .name
            .chars()
            .filter(|c| {
                !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
            .collect();
        if name.trim().is_empty() {
            return Sample::Limited;
        }
        let displayed = StepWatchCheck {
            name: crate::redaction::redact(&name),
            state: match r.state {
                CrewCheckState::Success => "pass",
                CrewCheckState::Failed => "fail",
                CrewCheckState::Pending => "pending",
                CrewCheckState::Neutral => "neutral",
            }
            .into(),
            workflow: None,
            url: Some(url.clone()),
        };
        checks.push((check.identity, displayed));
    }
    checks.sort_by(|(_, a), (_, b)| (&a.name, &a.state).cmp(&(&b.name, &b.state)));
    Sample::Checks(head.into(), checks)
}

/// A fresh failure adds a recovery obligation, including the full multiplicity of
/// identical checks. One source cannot satisfy another source's obligation. Missing
/// checks and incomplete reruns leave it in place even while a different check fails.
fn reconcile(outstanding: &mut BTreeMap<String, usize>, checks: &[(String, StepWatchCheck)]) {
    #[derive(Default)]
    struct Count {
        runs: usize,
        passes: usize,
        failed: bool,
    }
    let mut counts = BTreeMap::<&str, Count>::new();
    for (identity, check) in checks {
        let count = counts.entry(identity).or_default();
        count.runs += 1;
        count.passes += usize::from(check.state == "pass");
        count.failed |= check.state == "fail";
    }
    for (identity, count) in counts {
        if count.failed {
            let required = outstanding.entry(identity.to_owned()).or_default();
            *required = (*required).max(count.runs);
        } else if count.passes == count.runs
            && outstanding
                .get(identity)
                .is_some_and(|required| count.passes >= *required)
        {
            outstanding.remove(identity);
        }
    }
}

fn apply(row: &mut Observation, sample: Sample) {
    let card = &mut row.card;
    match sample {
        Sample::Revoked => {
            card.coverage = "revoked".into();
            card.active = false;
            card.needs_you = false;
        }
        Sample::Offline | Sample::Limited => {
            row.failures += 1;
            card.coverage = if row.failures >= 3 {
                "degraded"
            } else if matches!(sample, Sample::Limited) {
                "limited"
            } else {
                "offline"
            }
            .into();
            card.active = row.failures < MAX_WATCH_FAILURES;
            card.needs_you = card.active && (row.failures >= 3 || card.status == "failing");
        }
        Sample::Closed(head) => {
            if card.head.as_ref() != Some(&head) {
                card.checks.clear();
                card.failed_at = None;
                card.recovered_at = None;
            }
            card.head = Some(head);
            card.status = "closed".into();
            card.coverage = "stopped".into();
            card.active = false;
            card.needs_you = false;
            card.last_checked_at = Some(now());
        }
        Sample::Checks(head, checks) => {
            let same = card.head.as_ref() == Some(&head);
            if !same {
                row.outstanding.clear();
            }
            reconcile(&mut row.outstanding, &checks);
            let checks: Vec<_> = checks.into_iter().map(|(_, check)| check).collect();
            let failed = checks.iter().any(|c| c.state == "fail");
            let pending = checks.iter().any(|c| c.state == "pending");
            let passed = checks.iter().any(|c| c.state == "pass");
            if same
                && card.status == "failing"
                && !failed
                && (!row.outstanding.is_empty() || pending || !passed)
            {
                // Keep the unresolved alert but show only evidence from this read.
                // Limited evidence can never open a fix preview.
                card.coverage = "limited".into();
                card.checks = checks;
                row.failures = 0;
                return;
            }
            row.failures = 0;
            card.head = Some(head);
            let checked = now();
            if !same {
                card.failed_at = None;
                card.recovered_at = None;
            }
            if failed {
                card.failed_at.get_or_insert_with(|| checked.clone());
                card.recovered_at = None;
            } else if passed && !pending && card.failed_at.is_some() {
                card.recovered_at.get_or_insert_with(|| checked.clone());
            }
            card.last_checked_at = Some(checked);
            card.coverage = if checks.is_empty() || (!failed && !pending && !passed) {
                "limited"
            } else {
                "current"
            }
            .into();
            card.status = if failed {
                "failing"
            } else if pending {
                "pending"
            } else if passed {
                "passing"
            } else {
                "waiting"
            }
            .into();
            card.needs_you = failed;
            card.checks = checks;
        }
    }
}

impl Core {
    fn step_polling(&self) -> bool {
        self.preference("poll_pull_requests", None)
            .is_ok_and(|v| v == true)
    }

    fn project_coverage(&self, mut rows: Vec<StepWatch>) -> Vec<StepWatch> {
        if !self.step_polling() {
            for row in &mut rows {
                if row.active && row.coverage != "stale" {
                    row.coverage = "paused".into();
                }
            }
        }
        rows
    }

    fn invoke_step_watches(
        &self,
        scope: Option<&str>,
        filter: StepWatchFilter,
        original: impl FnOnce() -> Result<Vec<StepWatch>>,
    ) -> Result<Vec<StepWatch>> {
        self.store.drain_pending_step_cards()?;
        let reader = match scope {
            Some(p) => StepWatchReader::for_project(&self.store, p),
            None => StepWatchReader::for_all(&self.store),
        };
        let Ok(reader) = reader else {
            return original();
        };
        let input = (filter, self.step_polling());
        static FALLBACK_WARNED: std::sync::Once = std::sync::Once::new();
        self.invoke_or_original::<StepWatchQuery>(reader, input, &FALLBACK_WARNED, original)
    }

    pub fn project_step_watches(&self, project: &str) -> Result<Vec<StepWatch>> {
        if !self.kernel_read_selected(STEP_WATCHES_QUERY_KEY) {
            return self.project_step_watches_original(project);
        }
        self.store.project(project)?;
        let f = StepWatchFilter::Project(project.to_owned());
        let orig = || self.project_step_watches_original(project);
        self.invoke_step_watches(Some(project), f, orig)
    }

    pub(crate) fn project_step_watches_original(&self, project: &str) -> Result<Vec<StepWatch>> {
        self.store.project(project)?;
        Ok(self.project_coverage(self.store.step_cards(Some(project), None, None)?))
    }

    pub fn thread_step_watches(&self, id: &str) -> Result<Vec<StepWatch>> {
        if !self.kernel_read_selected(STEP_WATCHES_QUERY_KEY) {
            return self.thread_step_watches_original(id);
        }
        let (thread, repo) = (self.scoped_thread(id)?, self.pull_repo(id)?);
        let f = StepWatchFilter::Thread(thread.project_id.clone(), id.to_owned(), repo);
        let orig = || self.thread_step_watches_original(id);
        self.invoke_step_watches(Some(&thread.project_id), f, orig)
    }

    pub(crate) fn thread_step_watches_original(&self, id: &str) -> Result<Vec<StepWatch>> {
        let thread = self.scoped_thread(id)?;
        let repo = self.pull_repo(id)?;
        Ok(self.project_coverage(self.store.step_cards(
            Some(&thread.project_id),
            Some(id),
            Some(&repo),
        )?))
    }

    pub fn step_needs_you(&self) -> Result<Vec<StepWatch>> {
        if !self.kernel_read_selected(STEP_WATCHES_QUERY_KEY) {
            return self.step_needs_you_original();
        }
        let orig = || self.step_needs_you_original();
        self.invoke_step_watches(None, StepWatchFilter::NeedsYou, orig)
    }

    pub(crate) fn step_needs_you_original(&self) -> Result<Vec<StepWatch>> {
        Ok(self.project_coverage(self.store.step_cards(None, None, None)?))
    }

    pub async fn start_step_watch(
        &self,
        id: &str,
        number: u32,
        body: StartStepWatch,
    ) -> Result<StepWatch> {
        let thread = self.scm_thread(id)?;
        let repo = self.pull_repo(id)?;
        let context = repository(Path::new(&thread.cwd)).await?;
        self.ensure_host_enabled(context.forge)?;
        let time = now();
        let card = StepWatch {
            id: new_id(),
            thread_id: id.into(),
            project_id: thread.project_id,
            repo_id: repo,
            number,
            step: body.step,
            step_title: None,
            device: local_device_name(),
            created_at: time.clone(),
            updated_at: time,
            active: true,
            needs_you: false,
            status: "waiting".into(),
            coverage: "waiting".into(),
            head: None,
            last_checked_at: None,
            failed_at: None,
            recovered_at: None,
            checks: vec![],
        };
        let mut card = self.store.begin_step_watch(card, &context.selector())?;
        if !self.step_polling() && card.coverage != "stale" {
            card.coverage = "paused".into();
        }
        Ok(card)
    }

    pub fn stop_step_watch(&self, id: &str, number: u32) -> Result<()> {
        self.scoped_thread(id)?;
        self.store.end_step_watch(id, &self.pull_repo(id)?, number)
    }

    /// Bracket check reads with the pull's identity. Neither stale evidence nor
    /// a result for another commit may be attributed to the current revision.
    async fn step_sample(&self, row: &Observation) -> Result<Sample> {
        let card = &row.card;
        if !self.store.observation_current(row).unwrap_or(false) {
            return Ok(Sample::Revoked);
        }
        let Ok(thread) = self.scm_thread_in(&card.thread_id, &card.repo_id).await else {
            return Ok(Sample::Revoked);
        };
        let cwd = Path::new(&thread.cwd);
        let context = repository(cwd).await?;
        if context.selector() != row.origin || self.ensure_host_enabled(context.forge).is_err() {
            return Ok(Sample::Revoked);
        }
        let (head, closed) = observed_pull(&context, cwd, card.number).await?;
        if closed {
            return Ok(Sample::Closed(head));
        }
        let checks = observed_head_checks(&context, cwd, &head).await?;
        let (latest, closed) = observed_pull(&context, cwd, card.number).await?;
        if closed {
            return Ok(Sample::Closed(latest));
        }
        if head != latest {
            return Ok(Sample::Limited);
        }
        if repository(cwd).await? != context || self.ensure_host_enabled(context.forge).is_err() {
            return Ok(Sample::Revoked);
        }
        Ok(checks_for(&context, card.number, &head, checks))
    }

    async fn observe_step(&self, mut row: Observation) -> Result<StepWatch> {
        if !self.step_polling() {
            return Err(changed());
        }
        let sample = match self.step_sample(&row).await {
            Ok(value) => value,
            Err(CoreError::Invalid(_)) => Sample::Limited,
            Err(_) => Sample::Offline,
        };
        if !self.step_polling() {
            return Err(changed());
        }
        apply(&mut row, sample);
        let crew = if self.config.crew_preview && row.card.coverage != "revoked" {
            Some(self.watch_decisions(&row.card).await)
        } else {
            None
        };
        let changed_paths = crew
            .as_ref()
            .map(|crew| crew.changed_paths.clone())
            .unwrap_or_default();
        let affected = crew.as_ref().map(|crew| crew.decision_ids.as_slice());
        if !self.step_polling() {
            return Err(changed());
        }
        let (card, event) = self.store.record_step_and_observation(row, affected)?;
        if let Some(event) = event {
            self.route_observation(&event, &changed_paths)?;
        }
        Ok(card)
    }

    pub(super) async fn observe_steps(&self) {
        if !self.step_polling() {
            return;
        }
        let Ok(rows) = self.store.observations_due() else {
            tracing::warn!("could not read pending step watches");
            return;
        };
        let mut by_project: BTreeMap<String, Vec<Observation>> = BTreeMap::new();
        for row in rows {
            by_project
                .entry(row.card.project_id.clone())
                .or_default()
                .push(row);
        }
        for (project, rows) in by_project {
            let lease = if self.config.crew_preview {
                match self.acquire_runner_lease(
                    &project,
                    orbyn_contracts::AcquireRunnerLeaseRequest {
                        job_key: STEP_WATCH_RUNNER_JOB.into(),
                        owner_host: local_device_name(),
                        ttl_secs: STEP_WATCH_LEASE_TTL_SECS,
                        stuck_timeout_secs: STEP_WATCH_STUCK_TIMEOUT_SECS,
                    },
                    None,
                ) {
                    Ok(Some(lease)) => Some(lease),
                    Ok(None) => continue,
                    Err(error) => {
                        tracing::warn!(%error, project = %project, "step watch runner lease unavailable; skipping project");
                        continue;
                    }
                }
            } else {
                None
            };
            for row in rows {
                if let Some(lease) = &lease
                    && self
                        .renew_runner_lease(
                            &project,
                            STEP_WATCH_RUNNER_JOB,
                            &lease.lease_token,
                            STEP_WATCH_LEASE_TTL_SECS,
                            None,
                        )
                        .ok()
                        .flatten()
                        .is_none()
                {
                    tracing::warn!(project = %project, "step watch runner lease lost or expired; stopping polling");
                    break;
                }
                if self.observe_step(row).await.is_err() {
                    tracing::debug!("step observation was interrupted or superseded");
                }
            }
            if let Some(lease) = lease {
                let _ =
                    self.release_runner_lease(&project, STEP_WATCH_RUNNER_JOB, &lease.lease_token);
            }
        }
    }

    pub async fn review_step_watch(
        &self,
        id: &str,
        number: u32,
        body: ReviewStepWatch,
    ) -> Result<StepWatch> {
        self.scm_thread(id)?;
        let row = self
            .store
            .step_observation(id, &self.pull_repo(id)?, number)?;
        if row.card.id != body.id
            || row.card.head.as_ref() != Some(&body.head)
            || row.card.status != "failing"
            || row.card.coverage == "stale"
        {
            return Err(changed());
        }
        let card = self.observe_step(row).await?;
        if card.id != body.id
            || card.head.as_ref() != Some(&body.head)
            || card.status != "failing"
            || card.coverage != "current"
        {
            return Err(changed());
        }
        Ok(card)
    }
}

#[cfg(test)]
mod tests;
