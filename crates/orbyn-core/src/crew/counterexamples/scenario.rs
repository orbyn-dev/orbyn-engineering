//! Scenarios: declarative, allowlisted and versioned. A scenario is over a code-owned fixture
//! and synthetic items; it never carries a selector, path, URL, script or command. A
//! correction-derived draft stays provisional until a person accepts it, and a scenario only
//! becomes binding project policy through the person-owned decision route.

use std::sync::Arc;

use orbyn_contracts::{
    CounterexampleFixture, CounterexampleScenario, ScenarioDecision, ScenarioDraft, ScenarioItem,
    ScenarioOrigin, ScenarioRevise, ScenarioRule, ScenarioRunStart, ScenarioSource, ScenarioSpec,
    ScenarioStatus, ScenarioStep,
};

/// Result of creating a Counterexamples scenario through production entrypoints.
pub struct CounterexampleCreateOutcome {
    pub scenario: CounterexampleScenario,
    pub run_started: bool,
    pub provisional_job_key: Option<String>,
}

use crate::app::Core;
use crate::crew::guard::find_secret;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now, sha256_hex};

const FORMAT: &str = "orbyn-counterexamples-scenario-v1";
const TITLE_MAX: usize = 160;
const ITEM_KEY_MAX: usize = 16;
const ITEM_TEXT_MAX: usize = 80;
const ITEM_MIN: usize = 2;
const ITEM_MAX: usize = 4;
const STEP_MAX: usize = 8;
const SOURCE_ID_MAX: usize = 128;

/// The allowlisted, code-owned fixtures. The version identifies the browser harness contract.
pub fn fixture_version(fixture: CounterexampleFixture) -> &'static str {
    match fixture {
        CounterexampleFixture::ReviewsSwitchIdentity
        | CounterexampleFixture::IssuesSwitchIdentity
        | CounterexampleFixture::InboxDraftPreservation
        | CounterexampleFixture::ChiefModelInheritance
        | CounterexampleFixture::ReviewsSwitchIdentityFixture => "1",
    }
}

/// The digest a runner must report for the fixture it observed. A different digest means no result.
pub fn fixture_digest(fixture: CounterexampleFixture) -> &'static str {
    match fixture {
        CounterexampleFixture::ReviewsSwitchIdentity => {
            "18374e65d693c93ddc12b80305a3aeaaa7b76b80e1fb0949a0cb9a169f201bb6"
        }
        CounterexampleFixture::IssuesSwitchIdentity => {
            "20afcb4564fb99d156a386dab89973fa74000ad32beef061637f70b715a110f6"
        }
        // Code-owned P6 fixtures: Inbox -> Chat draft preservation and Chief inheritance.
        CounterexampleFixture::InboxDraftPreservation => {
            "b29c7d656f7e27cbe055133205f203a2d69c4fb05ecc50802ca5b4444ec9695c"
        }
        CounterexampleFixture::ChiefModelInheritance => {
            "2309e72f689d350b316316f832a3a3c78198a4a19da433028f15ac8a0acc3b87"
        }
        // Code-owned calibration fixture: the hand-authored broken Reviews page. It is not the
        // production app; see docs/counterexamples.md.
        CounterexampleFixture::ReviewsSwitchIdentityFixture => {
            "e09a5af287802e6207365cbae5e22db918de42a7ae9006ec3ae83d05dcae79ea"
        }
    }
}

pub fn fixture_name(fixture: CounterexampleFixture) -> &'static str {
    match fixture {
        CounterexampleFixture::ReviewsSwitchIdentity => "reviews.switch-identity",
        CounterexampleFixture::IssuesSwitchIdentity => "issues.switch-identity",
        CounterexampleFixture::InboxDraftPreservation => "inbox.draft-preservation",
        CounterexampleFixture::ChiefModelInheritance => "chief.model-inheritance",
        CounterexampleFixture::ReviewsSwitchIdentityFixture => "reviews.switch-identity-fixture",
    }
}

pub(super) fn safe_text(text: &str, max: usize, field: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(CoreError::Invalid(format!("{field} cannot be empty.")));
    }
    if text.chars().count() > max {
        return Err(CoreError::Invalid(format!(
            "Use at most {max} characters for {field}."
        )));
    }
    if text.chars().any(char::is_control) {
        return Err(CoreError::Invalid(format!(
            "{field} cannot contain control characters."
        )));
    }
    if find_secret(&serde_json::json!(text)).is_some()
        || !crate::redaction::Redactor::locked().spans(text).is_empty()
    {
        return Err(CoreError::Invalid(format!(
            "Use no secrets or credentials in {field}."
        )));
    }
    Ok(text.to_owned())
}

fn item_key(key: &str) -> Result<String> {
    let key = key.trim();
    let valid = !key.is_empty()
        && key.chars().count() <= ITEM_KEY_MAX
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !valid {
        return Err(CoreError::Invalid(
            "Item keys are 1 to 16 lower-case letters, digits, '-' or '_'.".into(),
        ));
    }
    Ok(key.to_owned())
}

/// Validates and normalizes the declarative scenario voice. Only the allowlisted fixture,
/// bounded synthetic items and allowlisted steps are accepted.
pub fn normalize_spec(spec: &ScenarioSpec) -> Result<ScenarioSpec> {
    if !(ITEM_MIN..=ITEM_MAX).contains(&spec.items.len()) {
        return Err(CoreError::Invalid(format!(
            "A scenario names {ITEM_MIN} to {ITEM_MAX} synthetic items."
        )));
    }
    let mut items: Vec<ScenarioItem> = Vec::with_capacity(spec.items.len());
    for item in &spec.items {
        let key = item_key(&item.key)?;
        if items.iter().any(|existing| existing.key == key) {
            return Err(CoreError::Invalid("Each item needs its own key.".into()));
        }
        items.push(ScenarioItem {
            key,
            label: safe_text(&item.label, ITEM_TEXT_MAX, "an item label")?,
            title: safe_text(&item.title, ITEM_TEXT_MAX, "an item title")?,
        });
    }
    if spec.steps.is_empty() || spec.steps.len() > STEP_MAX {
        return Err(CoreError::Invalid(format!(
            "A scenario has 1 to {STEP_MAX} allowlisted steps."
        )));
    }
    let mut steps = Vec::with_capacity(spec.steps.len());
    for (index, step) in spec.steps.iter().enumerate() {
        match step {
            ScenarioStep::Open => {
                if index != 0 {
                    return Err(CoreError::Invalid(
                        "A scenario opens its surface first.".into(),
                    ));
                }
                steps.push(ScenarioStep::Open);
            }
            ScenarioStep::Select { item } | ScenarioStep::WaitFor { item } => {
                let key = item_key(item)?;
                if !items.iter().any(|one| one.key == key) {
                    return Err(CoreError::Invalid(format!(
                        "Step names unknown item '{key}'."
                    )));
                }
                steps.push(match step {
                    ScenarioStep::Select { .. } => ScenarioStep::Select { item: key },
                    _ => ScenarioStep::WaitFor { item: key },
                });
            }
        }
    }
    if !matches!(steps.first(), Some(ScenarioStep::Open)) {
        return Err(CoreError::Invalid(
            "A scenario opens its surface first.".into(),
        ));
    }
    let selects: Vec<&str> = steps
        .iter()
        .filter_map(|step| match step {
            ScenarioStep::Select { item } => Some(item.as_str()),
            _ => None,
        })
        .collect();
    let waits: Vec<&str> = steps
        .iter()
        .filter_map(|step| match step {
            ScenarioStep::WaitFor { item } => Some(item.as_str()),
            _ => None,
        })
        .collect();
    let fixture_rule_matches = match (spec.fixture, spec.rule) {
        (CounterexampleFixture::InboxDraftPreservation, ScenarioRule::Preservation) => true,
        (CounterexampleFixture::ChiefModelInheritance, ScenarioRule::Inheritance) => true,
        (
            CounterexampleFixture::InboxDraftPreservation
            | CounterexampleFixture::ChiefModelInheritance,
            _,
        ) => false,
        (_, ScenarioRule::Preservation | ScenarioRule::Inheritance) => false,
        _ => true,
    };
    if !fixture_rule_matches {
        return Err(CoreError::Invalid(
            "Use preservation with the Inbox draft fixture and inheritance with the Chief selection fixture.".into(),
        ));
    }
    match spec.rule {
        ScenarioRule::Identity => {
            let distinct: std::collections::HashSet<&str> = selects.iter().copied().collect();
            if selects.len() < 2 || distinct.len() < 2 {
                return Err(CoreError::Invalid(
                    "An identity scenario selects at least two different items.".into(),
                ));
            }
        }
        ScenarioRule::Completion => {
            if selects.is_empty() || waits.is_empty() || !waits.iter().any(|w| selects.contains(w))
            {
                return Err(CoreError::Invalid(
                    "A completion scenario selects an item and waits for it.".into(),
                ));
            }
        }
        ScenarioRule::Preservation | ScenarioRule::Inheritance => {
            if selects.len() != 1 || !waits.iter().any(|w| selects.contains(w)) {
                return Err(CoreError::Invalid(
                    "A preservation or inheritance scenario selects one item and waits for it."
                        .into(),
                ));
            }
        }
    }
    Ok(ScenarioSpec {
        fixture: spec.fixture,
        items,
        rule: spec.rule,
        steps,
        cache: spec.cache,
    })
}

/// The canonical scenario digest: format, fixture and its digest, title and normalized spec.
pub fn scenario_digest(title: &str, spec: &ScenarioSpec) -> String {
    let identity = serde_json::to_vec(&(
        FORMAT,
        fixture_version(spec.fixture),
        fixture_digest(spec.fixture),
        title,
        spec,
    ))
    .unwrap_or_default();
    sha256_hex(&identity)
}

impl Core {
    pub(crate) fn counterexample_access(&self, project: &str) -> Result<()> {
        self.crew_preview_only()?;
        let owner = self.store.project(project)?;
        if !owner.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        Ok(())
    }

    fn counterexample_source(
        &self,
        project: &str,
        draft: &ScenarioDraft,
    ) -> Result<ScenarioSource> {
        let has_thread = draft.thread_id.is_some();
        let has_message = draft.message_id.is_some();
        if draft.decision_id.is_some() && (has_thread || has_message) {
            return Err(CoreError::Invalid(
                "A scenario names one source: a correction or an accepted decision.".into(),
            ));
        }
        if has_message && !has_thread {
            return Err(CoreError::Invalid(
                "A selected message also names its thread.".into(),
            ));
        }
        let thread_id = match &draft.thread_id {
            Some(thread_id) => {
                let id = safe_text(thread_id, SOURCE_ID_MAX, "the source thread")?;
                let thread = self.store.thread(&id)?;
                if thread.project_id != project {
                    return Err(CoreError::NotFound("thread".into()));
                }
                Some(id)
            }
            None => None,
        };
        let message_id = match &draft.message_id {
            Some(message_id) => {
                let id = safe_text(message_id, SOURCE_ID_MAX, "the source message")?;
                let Some(thread_id) = thread_id.as_deref() else {
                    return Err(CoreError::Invalid(
                        "A selected message also names its thread.".into(),
                    ));
                };
                let Some(message) = self.store.thread_message(thread_id, &id)? else {
                    return Err(CoreError::NotFound("message".into()));
                };
                // A correction-derived source must be an explicit person message in its thread:
                // never an assistant/bot message, a Crew note or an injected tag prompt.
                if !self.is_person_correction_message(&message) {
                    return Err(CoreError::Invalid(
                        "A correction-derived scenario's source must be an explicit person message in its thread.".into(),
                    ));
                }
                Some(id)
            }
            None => None,
        };
        if has_thread && message_id.is_none() {
            return Err(CoreError::Invalid(
                "A correction names the person's message in its thread.".into(),
            ));
        }
        let decision_id = match &draft.decision_id {
            Some(decision_id) => {
                let id = safe_text(decision_id, SOURCE_ID_MAX, "the source decision")?;
                let exists = self
                    .store
                    .list_decisions(project)?
                    .iter()
                    .any(|decision| decision.id == id);
                if !exists {
                    return Err(CoreError::NotFound("decision".into()));
                }
                Some(id)
            }
            None => None,
        };
        let kind = if decision_id.is_some() {
            ScenarioOrigin::Decision
        } else if thread_id.is_some() {
            ScenarioOrigin::Correction
        } else {
            ScenarioOrigin::Manual
        };
        Ok(ScenarioSource {
            kind,
            thread_id,
            message_id,
            decision_id,
        })
    }

    fn counterexample_spec(&self, spec: &ScenarioSpec) -> Result<ScenarioSpec> {
        let redactor = self.display_redactor()?;
        let mut spec = spec.clone();
        for item in &mut spec.items {
            item.label = redactor.dotted(item.label.trim());
            item.title = redactor.dotted(item.title.trim());
        }
        normalize_spec(&spec)
    }

    /// Creates a scenario family at version 1. A person's explicit write is active; a
    /// correction-derived proposal is a draft until a person accepts it.
    pub fn crew_counterexample_create(
        &self,
        project: &str,
        draft: ScenarioDraft,
        active: bool,
    ) -> Result<CounterexampleScenario> {
        self.counterexample_access(project)?;
        let redactor = self.display_redactor()?;
        let title = safe_text(&redactor.dotted(draft.title.trim()), TITLE_MAX, "the title")?;
        let spec = self.counterexample_spec(&draft.spec)?;
        let source = self.counterexample_source(project, &draft)?;
        let digest = scenario_digest(&title, &spec);
        let created = now();
        let record = CounterexampleScenario {
            id: new_id(),
            project_id: project.to_owned(),
            version: 1,
            title,
            fixture_digest: fixture_digest(spec.fixture).to_owned(),
            spec,
            digest,
            status: if active {
                ScenarioStatus::Active
            } else {
                ScenarioStatus::Draft
            },
            source,
            superseded_by: None,
            created_at: created.clone(),
            updated_at: created,
        };
        self.store.counterexample_add_scenario(&record, None)
    }

    /// Creates a scenario and, for eligible `Draft` proposals bound to an explicit correction or
    /// decision under an active autonomous policy permitting `Counterexamples`, starts a provisional
    /// run in the background without promoting the draft to permanent policy.
    pub async fn crew_counterexample_create_with_autostart(
        self: &Arc<Self>,
        project: &str,
        draft: ScenarioDraft,
        active: bool,
    ) -> Result<CounterexampleCreateOutcome> {
        let scenario = self.crew_counterexample_create(project, draft, active)?;
        let eligible = scenario.status == ScenarioStatus::Draft
            && scenario.source.kind != ScenarioOrigin::Manual
            && ((scenario.source.thread_id.is_some() && scenario.source.message_id.is_some())
                || scenario.source.decision_id.is_some())
            && self.allows_provisional_counterexample_start(project, scenario.spec.fixture);
        if !eligible {
            return Ok(CounterexampleCreateOutcome {
                scenario,
                run_started: false,
                provisional_job_key: None,
            });
        }
        let body = ScenarioRunStart {
            digest: scenario.digest.clone(),
            thread_id: scenario.source.thread_id.clone(),
        };
        let (run_started, provisional_job_key) = match self
            .counterexample_start_provisional_with_job(project, &scenario.id, body)
            .await
        {
            Ok((_, job_key)) => (true, (!job_key.is_empty()).then_some(job_key)),
            Err(error) => {
                tracing::debug!(
                    %error,
                    scenario = %scenario.id,
                    "provisional counterexample auto-start skipped or blocked"
                );
                (false, None)
            }
        };
        Ok(CounterexampleCreateOutcome {
            scenario,
            run_started,
            provisional_job_key,
        })
    }

    /// Appends one revision. The previous version becomes superseded and its evidence stale.
    pub fn crew_counterexample_revise(
        &self,
        project: &str,
        id: &str,
        body: ScenarioRevise,
    ) -> Result<CounterexampleScenario> {
        self.counterexample_access(project)?;
        let current = self.store.counterexample_scenario(project, id, None)?;
        if current.digest != body.digest {
            return Err(CoreError::Stale(
                "The scenario changed. Reopen it before revising.".into(),
            ));
        }
        if current.status == ScenarioStatus::Retired {
            return Err(CoreError::Invalid(
                "A retired scenario cannot be revised; create a new one.".into(),
            ));
        }
        let redactor = self.display_redactor()?;
        let title = safe_text(&redactor.dotted(body.title.trim()), TITLE_MAX, "the title")?;
        let spec = self.counterexample_spec(&body.spec)?;
        let digest = scenario_digest(&title, &spec);
        if digest == current.digest {
            return Err(CoreError::Invalid(
                "Revise something in the scenario or leave it as it is.".into(),
            ));
        }
        let created = now();
        let record = CounterexampleScenario {
            id: current.id.clone(),
            project_id: project.to_owned(),
            version: current.version + 1,
            title,
            fixture_digest: fixture_digest(spec.fixture).to_owned(),
            spec,
            digest,
            status: current.status,
            source: current.source.clone(),
            superseded_by: None,
            created_at: created.clone(),
            updated_at: created,
        };
        self.store
            .counterexample_add_scenario(&record, Some((current.version, &body.digest)))
    }

    pub fn crew_counterexample_scenario(
        &self,
        project: &str,
        id: &str,
        version: Option<u32>,
    ) -> Result<CounterexampleScenario> {
        self.counterexample_access(project)?;
        self.store.counterexample_scenario(project, id, version)
    }

    /// A person accepts a draft version. Only the current version's digest is accepted.
    pub fn crew_counterexample_accept(
        &self,
        project: &str,
        id: &str,
        body: ScenarioDecision,
    ) -> Result<CounterexampleScenario> {
        self.counterexample_access(project)?;
        let current = self.store.counterexample_scenario(project, id, None)?;
        if current.digest != body.digest {
            return Err(CoreError::Stale(
                "The scenario changed. Reopen it before accepting.".into(),
            ));
        }
        self.store.counterexample_set_scenario_status(
            project,
            id,
            current.version,
            &body.digest,
            ScenarioStatus::Active,
        )
    }

    /// A person retires the current version. Its evidence stays readable and is marked stale.
    pub fn crew_counterexample_retire(
        &self,
        project: &str,
        id: &str,
        body: ScenarioDecision,
    ) -> Result<CounterexampleScenario> {
        self.counterexample_access(project)?;
        let current = self.store.counterexample_scenario(project, id, None)?;
        if current.digest != body.digest {
            return Err(CoreError::Stale(
                "The scenario changed. Reopen it before retiring it.".into(),
            ));
        }
        self.store.counterexample_set_scenario_status(
            project,
            id,
            current.version,
            &body.digest,
            ScenarioStatus::Retired,
        )
    }

    /// A person removes a scenario family and all its versions. A bound active finding must be
    /// dismissed or verified first; recorded evidence stays as it was.
    pub fn crew_counterexample_delete_scenario(&self, project: &str, id: &str) -> Result<()> {
        self.counterexample_access(project)?;
        self.store.counterexample_delete_scenario(project, id)
    }
}
