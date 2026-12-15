use std::{collections::HashSet, path::Path, sync::Arc, time::Duration};

use orbyn_contracts::{
    CrewDecisionScopeInput, DecisionEvidenceCheckKind, DecisionEvidenceResult, DecisionSaveKind,
    DecisionScopeKind, DecisionSourceKind, FuturesChoice as Choice, FuturesDecision,
    FuturesExperiment as Experiment, FuturesFixture, FuturesModel, FuturesOperation as Operation,
    FuturesPolicy, FuturesPreview, FuturesProject, FuturesReadBehavior, FuturesStart,
    FuturesStatus as Status, FuturesStorage, Project, RecordDecisionRequest,
};
use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

use super::paradox::{self, Behavior, Fixture, Rule, Storage};
use crate::{
    app::Core,
    crew::guard::find_secret,
    error::{CoreError, Result},
    source_control::git::git_hardened_capped,
    util::{new_id, now, sha256_hex},
};

const BUDGET: Duration = Duration::from_secs(60);
const MODEL_VERSION: &str = "synthetic-v1";
const TIMEOUT: &str = "The local replay exceeded the time limit.";

fn fixture(kind: FuturesFixture, model: Option<&FuturesModel>) -> Fixture {
    let mut input = match kind {
        FuturesFixture::Theme => Fixture::theme(),
        FuturesFixture::Notifications => Fixture::notifications(),
        FuturesFixture::Permissions => Fixture::permissions(),
    };
    if let Some(model) = model {
        input.storage = match model.storage {
            FuturesStorage::ResolvedOnly => Storage::ResolvedOnly,
            FuturesStorage::ResolvedAndOverride => Storage::ResolvedAndOverride,
            FuturesStorage::ResolvedAndSource => Storage::ResolvedAndSource,
            FuturesStorage::Incomplete => Storage::Incomplete,
        };
        input.behavior = match model.behavior {
            FuturesReadBehavior::KeepSaved => Behavior::KeepSaved,
            FuturesReadBehavior::FollowDefault => Behavior::FollowDefault,
            FuturesReadBehavior::UseOverride => Behavior::UseOverride,
        };
        input.settled_policy = model.settled_policy.map(|policy| match policy {
            FuturesPolicy::ExplicitWins => Rule::ExplicitWins,
            FuturesPolicy::CurrentDefaultWins => Rule::CurrentDefaultWins,
        });
        input.has_legacy_rows = model.has_legacy_rows;
    }
    input
}

fn safe_line(text: &str, limit: usize) -> bool {
    let line = text.trim();
    !line.is_empty()
        && line.chars().count() <= limit
        && !text.chars().any(char::is_control)
        && find_secret(&json!(line)).is_none()
        && crate::redaction::Redactor::locked().spans(line).is_empty()
}

fn validate(operation: &Operation, model: Option<&mut FuturesModel>) -> Result<()> {
    if let Some(model) = model {
        if !matches!(operation, Operation::Paradox { .. }) {
            return Err(CoreError::Invalid(
                "Only Paradox accepts a settings model.".into(),
            ));
        }
        if !safe_line(&model.label, 120) {
            return Err(CoreError::Invalid(
                "Use a decision label of 1 to 120 characters on one line without secrets.".into(),
            ));
        }
        model.label = model.label.trim().to_owned();
    }
    if let Operation::Combine { behaviors, .. } = operation
        && (!(2..=4).contains(&behaviors.len())
            || behaviors.iter().collect::<HashSet<_>>().len() != behaviors.len())
    {
        return Err(CoreError::Invalid(
            "Select two to four distinct behaviors.".into(),
        ));
    }
    Ok(())
}

fn validate_decision(choice: &FuturesDecision) -> Result<()> {
    match (&choice.choice, &choice.rule) {
        (Choice::Custom, Some(rule)) if safe_line(rule, 300) => Ok(()),
        (Choice::Custom, _) | (_, Some(_)) => Err(CoreError::Invalid(
            "Only a custom choice takes a rule. Use one short line without secrets.".into(),
        )),
        _ => Ok(()),
    }
}

/// The fixture, skill selection, input commit and run limits all contribute to the identity.
/// Only synthetic inputs are replayed. A non-Git project's report never claims source coverage.
async fn revision(project: &Project) -> Result<String> {
    if !project.is_git {
        return Ok(MODEL_VERSION.into());
    }
    let root = Path::new(&project.path);
    let head = git_hardened_capped(root, &["rev-parse", "--verify", "HEAD^{commit}"], 128).await?;
    let status = git_hardened_capped(
        root,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain=v1",
            "--untracked-files=normal",
            "--ignore-submodules=none",
        ],
        256 * 1024,
    )
    .await?;
    if !status.is_empty() || !crate::crew::index_flags::flagged(root).await?.is_empty() {
        return Err(CoreError::Stale(
            "Use a clean checkout before exploring a revision.".into(),
        ));
    }
    let current =
        git_hardened_capped(root, &["rev-parse", "--verify", "HEAD^{commit}"], 128).await?;
    if current != head {
        return Err(mismatch());
    }
    Ok(String::from_utf8_lossy(&head).trim().to_owned())
}

struct Inputs {
    digest: String,
    revision: String,
    dna: Value,
}

fn mismatch() -> CoreError {
    CoreError::Stale("The experiment changed. Review the current result before continuing.".into())
}

fn incomplete(reason: &str) -> Value {
    json!({"outcome":"inconclusive", "reason":reason})
}

fn replay(operation: &Operation, model: Option<&FuturesModel>) -> Result<Value> {
    match operation {
        Operation::Paradox { fixture: kind } => {
            let input = fixture(*kind, model);
            let mut report = serde_json::to_value(paradox::run(&input))?;
            report["fixture"] = serde_json::to_value(input)?;
            report["scope"] = json!("Synthetic settings model only");
            report["providerCalls"] = json!(0);
            report["limitMs"] = json!(BUDGET.as_millis());
            Ok(report)
        }
        other => super::scenarios::run(other).map_err(CoreError::Invalid),
    }
}

fn replay_decision(record: &mut Experiment, choice: Choice) -> Result<()> {
    let Operation::Paradox { fixture: kind } = &record.operation else {
        return Ok(());
    };
    let mut input = fixture(*kind, record.model.as_ref());
    match choice {
        Choice::Preserve => {
            input.storage = Storage::ResolvedAndOverride;
            input.behavior = Behavior::UseOverride;
            input.settled_policy = Some(Rule::ExplicitWins);
        }
        Choice::Policy => {
            input.behavior = Behavior::FollowDefault;
            input.settled_policy = Some(Rule::CurrentDefaultWins);
        }
        _ => return Ok(()),
    }
    let report = record.report.as_mut().ok_or_else(mismatch)?;
    report["decisionReplay"] = serde_json::to_value(paradox::run(&input))?;
    report["decisionReplay"]["fixture"] = serde_json::to_value(input)?;
    Ok(())
}

impl Core {
    fn futures_access(&self, project: &str) -> Result<Project> {
        self.crew_preview_only()?;
        let owner = self.store.project(project)?;
        if !owner.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        Ok(owner)
    }

    async fn futures_inputs(
        self: &Arc<Self>,
        project: &str,
        operation: &Operation,
        thread_id: Option<&str>,
        model: Option<&FuturesModel>,
    ) -> Result<Inputs> {
        let mut owner = self.futures_access(project)?;
        if let Some(thread_id) = thread_id {
            let thread = self.store.thread(thread_id)?;
            if thread.project_id != project {
                return Err(CoreError::NotFound("thread".into()));
            }
            if thread
                .lifecycle
                .is_some_and(|life| life.archived_at.is_some())
            {
                return Err(CoreError::ThreadArchived);
            }
            if let Some(tree) = thread.worktree {
                owner.path = tree.path;
                owner.is_git = true;
            }
        }
        let thread_scope = thread_id.map(str::to_owned);
        let core = self.clone();
        let op = operation.clone();
        let id = owner.id.clone();
        let dna = tokio::task::spawn_blocking(move || {
            super::dna::resolve(&core, &id, &op, thread_scope.as_deref())
        })
        .await
        .map_err(|_| CoreError::Internal("Could not resolve project skills.".into()))?;
        // Skill discovery can overlap a permission change. Check again before reading Git.
        self.futures_access(project)?;
        let revision = revision(&owner).await?;
        let fixture_kind = match operation {
            Operation::Paradox { fixture }
            | Operation::Rehearse { fixture }
            | Operation::Combine { fixture, .. }
            | Operation::Stress { fixture } => *fixture,
        };
        // Keep the identity of older fixture-only experiments stable. For declared models
        // bind the normalized label as well as the complete effective fixture.
        let frozen = (
            MODEL_VERSION,
            project,
            thread_id,
            &revision,
            operation,
            fixture(fixture_kind, model),
            &dna,
            BUDGET.as_secs(),
        );
        let identity = match model {
            Some(model) => serde_json::to_vec(&(frozen, model))?,
            None => serde_json::to_vec(&frozen)?,
        };
        Ok(Inputs {
            revision,
            dna,
            digest: sha256_hex(&identity),
        })
    }

    pub fn crew_futures_project(&self, project: &str) -> Result<FuturesProject> {
        self.futures_access(project)?;
        self.store.futures_project(project)
    }

    /// Older clients can still request access, but cannot disable built-in Crew behavior.
    pub fn crew_futures_configure(&self, project: &str, enabled: bool) -> Result<FuturesProject> {
        self.futures_access(project)?;
        if !enabled {
            return Err(CoreError::Invalid(
                "Futures is built into Crew. Cancel individual experiments instead.".into(),
            ));
        }
        self.store.futures_project(project)
    }

    pub async fn crew_futures_preview(
        self: &Arc<Self>,
        project: &str,
        mut body: FuturesPreview,
    ) -> Result<Experiment> {
        validate(&body.operation, body.model.as_mut())?;
        if let Some(model) = &mut body.model {
            // Mask the person's extra display patterns before hashing or persisting any label.
            model.label = self.display_redactor()?.dotted(&model.label);
        }
        let inputs = tokio::time::timeout(
            BUDGET,
            self.futures_inputs(
                project,
                &body.operation,
                body.thread_id.as_deref(),
                body.model.as_ref(),
            ),
        )
        .await
        .map_err(|_| CoreError::Stale("The preview could not be verified in time.".into()))??;
        let created = now();
        let record = Experiment {
            id: new_id(),
            project_id: project.to_owned(),
            thread_id: body.thread_id,
            operation: body.operation,
            model: body.model,
            digest: inputs.digest,
            revision: inputs.revision,
            dna: Some(inputs.dna),
            status: Status::Proposed,
            report: None,
            decision: None,
            created_at: created.clone(),
            updated_at: created,
        };
        self.store.futures_insert(&record)?;
        Ok(record)
    }

    pub fn crew_futures_inspect(&self, project: &str, id: &str) -> Result<Experiment> {
        self.futures_access(project)?;
        self.store.futures_get(project, id)
    }

    async fn futures_check(self: &Arc<Self>, record: &Experiment) -> Result<()> {
        let current = self
            .futures_inputs(
                &record.project_id,
                &record.operation,
                record.thread_id.as_deref(),
                record.model.as_ref(),
            )
            .await;
        match current {
            Ok(inputs) if inputs.digest == record.digest => Ok(()),
            Ok(_) | Err(CoreError::Stale(_)) => {
                self.store
                    .futures_transition(&record.project_id, &record.id, "stale", |row| {
                        if row.status == record.status {
                            row.status = Status::Stale;
                        }
                        Ok(())
                    })?;
                Err(mismatch())
            }
            Err(error) => Err(error),
        }
    }

    pub async fn crew_futures_start(
        self: &Arc<Self>,
        project: &str,
        id: &str,
        body: FuturesStart,
    ) -> Result<Experiment> {
        self.futures_start_until(project, id, body, Instant::now() + BUDGET)
            .await
    }

    pub(super) async fn futures_start_until(
        self: &Arc<Self>,
        project: &str,
        id: &str,
        body: FuturesStart,
        deadline: Instant,
    ) -> Result<Experiment> {
        let record = self.crew_futures_inspect(project, id)?;
        if body.digest != record.digest {
            return Err(mismatch());
        }
        if record.status != Status::Proposed {
            return Ok(record);
        }
        // The deadline starts before admission. Never grant a fresh budget on dispatch,
        // on revalidation, or when waiting to persist the result.
        let admitted = if Instant::now() >= deadline {
            false
        } else {
            match timeout_at(deadline, self.futures_check(&record)).await {
                Ok(result) => {
                    result?;
                    true
                }
                Err(_) => false,
            }
        };
        let mut claimed = false;
        let current = self.store.futures_transition(project, id, "start", |row| {
            if row.status == Status::Proposed {
                if !admitted || Instant::now() >= deadline {
                    row.status = Status::Inconclusive;
                    row.report = Some(incomplete(TIMEOUT));
                } else {
                    row.status = Status::Running;
                    claimed = true;
                }
            }
            Ok(())
        })?;
        if !claimed {
            return Ok(current);
        }
        // Once admitted, finish the durable record even if the client disconnects.
        let core = self.clone();
        tokio::spawn(async move { core.futures_finish(current, deadline).await })
            .await
            .map_err(|_| CoreError::Internal("The Futures run was interrupted.".into()))?
    }

    pub(super) async fn futures_finish(
        self: Arc<Self>,
        current: Experiment,
        deadline: Instant,
    ) -> Result<Experiment> {
        let operation = current.operation.clone();
        let model = current.model.clone();
        let work = async {
            if Instant::now() >= deadline {
                return Ok(incomplete(TIMEOUT));
            }
            self.futures_access(&current.project_id)?;
            let output = tokio::task::spawn_blocking(move || replay(&operation, model.as_ref()))
                .await
                .map_err(|_| CoreError::Internal("The local replay failed.".into()))??;
            self.futures_check(&current).await?;
            Ok::<_, CoreError>(output)
        };
        let report = match timeout_at(deadline, work).await {
            Ok(Ok(output)) => output,
            Ok(Err(_)) => incomplete("The replay or input validation did not finish."),
            Err(_) => incomplete(TIMEOUT),
        };
        let result =
            self.store
                .futures_transition(&current.project_id, &current.id, "finish", |row| {
                    if row.status != Status::Running {
                        return Ok(());
                    }
                    let report = if Instant::now() >= deadline {
                        incomplete(TIMEOUT)
                    } else {
                        report
                    };
                    row.status = match report.get("outcome").and_then(Value::as_str) {
                        Some("decision") => Status::AwaitingDecision,
                        Some("completed" | "regression" | "preserved" | "settled") => {
                            Status::Completed
                        }
                        _ => Status::Inconclusive,
                    };
                    row.report = Some(report);
                    Ok(())
                });
        if result.is_err() {
            // A revoked grant must refuse the caller but must not leave a running row.
            self.store
                .futures_interrupt(&current.project_id, &current.id)?;
        }
        result
    }

    pub async fn crew_futures_decide(
        self: &Arc<Self>,
        project: &str,
        id: &str,
        mut body: FuturesDecision,
    ) -> Result<Experiment> {
        let record = self.crew_futures_inspect(project, id)?;
        validate_decision(&body)?;
        if matches!(body.choice, Choice::Preserve | Choice::Policy)
            && !matches!(record.operation, Operation::Paradox { .. })
        {
            return Err(CoreError::Invalid(
                "Only Paradox accepts a personal override or a default policy.".into(),
            ));
        }
        if let Some(rule) = &mut body.rule {
            *rule = self.display_redactor()?.dotted(rule.trim());
        }
        if body.digest != record.digest {
            return Err(mismatch());
        }
        if record.decision.as_ref() == Some(&body) {
            return Ok(record);
        }
        if record.status != Status::AwaitingDecision && record.status != Status::Deferred {
            return Err(mismatch());
        }
        tokio::time::timeout(BUDGET, self.futures_check(&record))
            .await
            .map_err(|_| {
                CoreError::Stale("The decision could not be verified in time.".into())
            })??;
        self.store.futures_transition_in_tx(project, id, "decide", |tx, row| {
            if row.decision.as_ref() == Some(&body) {
                return Ok(());
            }
            if *row != record {
                return Err(mismatch());
            }
            replay_decision(row, body.choice)?;
            row.status = if body.choice == Choice::Defer {
                Status::Deferred
            } else {
                Status::Recorded
            };
            let should_promote = body.save_kind == Some(DecisionSaveKind::ProjectRule)
                && matches!(body.choice, Choice::Preserve | Choice::Policy | Choice::Custom);
            if should_promote {
                let fixture_kind = match &row.operation {
                    Operation::Paradox { fixture }
                    | Operation::Rehearse { fixture }
                    | Operation::Combine { fixture, .. }
                    | Operation::Stress { fixture } => *fixture,
                };
                let setting_key = match fixture_kind {
                    FuturesFixture::Theme => "theme",
                    FuturesFixture::Notifications => "notifications",
                    FuturesFixture::Permissions => "permissions",
                };
                let (choice_kind, rule_summary) = match body.choice {
                    Choice::Preserve => (
                        "preserve".to_owned(),
                        format!("Preserve explicit user choice for {setting_key} over default changes"),
                    ),
                    Choice::Policy => (
                        "policy".to_owned(),
                        format!("Follow current default policy for {setting_key}"),
                    ),
                    Choice::Custom => (
                        "custom".to_owned(),
                        body.rule.clone().unwrap_or_default(),
                    ),
                    Choice::Defer | Choice::Dismiss => unreachable!(),
                };
                let title = row
                    .model
                    .as_ref()
                    .map(|m| m.label.clone())
                    .unwrap_or_else(|| format!("{setting_key} policy decision"));
                let decision_req = RecordDecisionRequest {
                    domain: "settings".into(),
                    setting_key: Some(setting_key.into()),
                    title,
                    rule_summary,
                    choice_kind,
                    rationale: Some(format!("Promoted from Futures experiment {}", row.id)),
                    assumptions: Some(vec!["Synthetic settings model replay".into()]),
                    invalidation_conditions: Some(vec![format!(
                        "Re-check when {setting_key} storage or default policy changes"
                    )]),
                    source_kind: Some(DecisionSourceKind::FuturesExperiment),
                    source_ref_id: Some(row.id.clone()),
                    origin_revision: Some(row.revision.clone()),
                    scopes: Some(vec![CrewDecisionScopeInput {
                        scope_kind: DecisionScopeKind::SettingKey,
                        scope_value: setting_key.into(),
                    }]),
                };
                let replay_outcome = row
                    .report
                    .as_ref()
                    .and_then(|r| r.get("decisionReplay"))
                    .and_then(|d| d.get("outcome"))
                    .and_then(Value::as_str);
                let evidence_result = match replay_outcome {
                    Some("settled" | "preserved" | "completed") => DecisionEvidenceResult::Pass,
                    Some("regression") => DecisionEvidenceResult::Fail,
                    _ => DecisionEvidenceResult::Unknown,
                };
                let check_id = format!("futures:{}", row.id);
                let initial_evidence = crate::store::crew_decisions::InitialEvidence {
                    check_id: &check_id,
                    check_kind: DecisionEvidenceCheckKind::FuturesReplay,
                    tested_revision: &row.revision,
                    config_digest: &row.digest,
                    result: evidence_result,
                    evidence_uri: None,
                };
                crate::store::crew_decisions::record_decision_in_tx(
                    tx,
                    project,
                    &decision_req,
                    "person",
                    Some(initial_evidence),
                )?;
            }
            row.decision = Some(body);
            Ok(())
        })
    }

    pub fn crew_futures_cancel(&self, project: &str, id: &str) -> Result<Experiment> {
        self.futures_access(project)?;
        self.store.futures_transition(project, id, "cancel", |row| {
            match row.status {
                Status::Running
                | Status::Proposed
                | Status::AwaitingDecision
                | Status::Deferred => row.status = Status::Cancelled,
                Status::Cancelled => {}
                _ => return Err(mismatch()),
            }
            Ok(())
        })
    }

    pub fn crew_futures_delete(&self, project: &str, id: &str) -> Result<()> {
        self.futures_access(project)?;
        self.store.futures_delete(project, id)
    }
}
