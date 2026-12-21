//! Reusable Crew workflows (plan templates): validation against the goal-plan rules, saving a
//! goal's plan as a bounded template, listing/deleting project workflows, and starting a goal plan
//! from a template with `{objective}` substitution.

use orbyn_contracts::{
    CrewBotRole, CrewGoal, CrewGoalPlan, CrewGoalStep, CrewWorkflow, CrewWorkflowCheck,
    CrewWorkflowCounts, CrewWorkflowRole, CrewWorkflowStep, CrewWorkflowStepKind,
    CrewWorkflowSummary, CrewWorkflowsResponse, ProjectCrewProfile, Thread,
};
use serde_json::json;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::{MAX_CREW_WORKFLOWS, crew_workflow_revision};
use crate::util::{new_id, now};

#[path = "workflows/binding.rs"]
mod binding;

#[path = "workflows/change_proposals.rs"]
pub mod change_proposals;

#[path = "workflows/change_proposals_guard.rs"]
mod change_proposals_guard;

#[path = "workflows/change_proposals_types.rs"]
mod change_proposals_types;

/// One workflow name, label, prompt, check command and step count are bounded; the name is unique
/// per project (case-insensitive) and every field is secret-scanned before it is stored.
const MAX_NAME_CHARS: usize = 80;
const MAX_PROMPT_CHARS: usize = 2000;
const MAX_COMMAND_CHARS: usize = 500;
const MAX_CHECK_COMMANDS: usize = 24;
const MAX_TEMPLATE_STEPS: usize = 24;
const MIN_TEMPLATE_STEPS: usize = 3;
const INDEPENDENT_REVIEW: &str = "independent";

const STALE_GOAL: &str = "The goal is no longer current. Read its current status.";
const WORKFLOW_NOT_FOUND: &str = "That workflow was not found in this project.";

fn kind_name(kind: CrewWorkflowStepKind) -> &'static str {
    match kind {
        CrewWorkflowStepKind::Work => "work",
        CrewWorkflowStepKind::Check => "check",
        CrewWorkflowStepKind::Review => "review",
        CrewWorkflowStepKind::Delivery => "delivery",
    }
}

fn role_from_bot(role: CrewBotRole) -> CrewWorkflowRole {
    match role {
        CrewBotRole::Builder => CrewWorkflowRole::Builder,
        CrewBotRole::Reviewer => CrewWorkflowRole::Reviewer,
        CrewBotRole::Designer => CrewWorkflowRole::Designer,
        CrewBotRole::Tester => CrewWorkflowRole::Tester,
        CrewBotRole::Researcher => CrewWorkflowRole::Researcher,
        CrewBotRole::Architect => CrewWorkflowRole::Architect,
        CrewBotRole::Custom => CrewWorkflowRole::Custom,
    }
}

fn default_role(kind: CrewWorkflowStepKind) -> CrewWorkflowRole {
    match kind {
        CrewWorkflowStepKind::Work => CrewWorkflowRole::Builder,
        CrewWorkflowStepKind::Check => CrewWorkflowRole::Tester,
        CrewWorkflowStepKind::Review => CrewWorkflowRole::Reviewer,
        CrewWorkflowStepKind::Delivery => CrewWorkflowRole::Lead,
    }
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.contains(['\n', '\r'])
        || name.chars().any(char::is_control)
    {
        return Err(CoreError::Invalid(format!(
            "Use a workflow name of 1–{MAX_NAME_CHARS} characters on one line."
        )));
    }
    Ok(name.to_owned())
}

fn kind_of(step: &CrewWorkflowStep) -> &'static str {
    kind_name(step.kind)
}

/// Checks the template-only fields that the shared plan rules do not know about: role per kind,
/// the independent review flag, check definitions and prompt bounds. Secrets are scanned on the
/// whole template by the caller.
fn validate_extras(steps: &[CrewWorkflowStep]) -> Result<()> {
    for step in steps {
        let kind = step.kind;
        let id = step.id.as_str();
        match kind {
            CrewWorkflowStepKind::Check => {
                if step.role != CrewWorkflowRole::Tester {
                    return Err(CoreError::Invalid(format!(
                        "Assign check step {id} to a Tester."
                    )));
                }
            }
            CrewWorkflowStepKind::Review => {
                if step.role != CrewWorkflowRole::Reviewer {
                    return Err(CoreError::Invalid(format!(
                        "Assign review step {id} to an independent Reviewer."
                    )));
                }
            }
            CrewWorkflowStepKind::Delivery => {
                if step.role != CrewWorkflowRole::Lead {
                    return Err(CoreError::Invalid(
                        "Only the lead owns a delivery step.".into(),
                    ));
                }
            }
            CrewWorkflowStepKind::Work => {
                if matches!(
                    step.role,
                    CrewWorkflowRole::Lead | CrewWorkflowRole::Reviewer | CrewWorkflowRole::Tester
                ) {
                    return Err(CoreError::Invalid(format!(
                        "Keep Reviewer and Tester independent from work step {id}."
                    )));
                }
            }
        }
        let is_review = kind == CrewWorkflowStepKind::Review;
        if step.review != is_review {
            return Err(CoreError::Invalid(
                "Mark exactly the review steps as independent review.".into(),
            ));
        }
        if is_review {
            if step.review_kind.as_deref() != Some(INDEPENDENT_REVIEW) {
                return Err(CoreError::Invalid(
                    "Mark exactly the review steps as independent review.".into(),
                ));
            }
        } else if step.review_kind.is_some() {
            return Err(CoreError::Invalid(
                "Mark exactly the review steps as independent review.".into(),
            ));
        }
        if kind != CrewWorkflowStepKind::Check {
            if step.check.is_some() {
                return Err(CoreError::Invalid(
                    "Check definitions belong only on check steps.".into(),
                ));
            }
        } else if let Some(check) = &step.check {
            if !matches!(check.kind.as_str(), "project" | "command") {
                return Err(CoreError::Invalid(format!(
                    "Check step {id} needs a check definition of kind project or command."
                )));
            }
            if check.commands.len() > MAX_CHECK_COMMANDS {
                return Err(CoreError::Invalid(format!(
                    "Command check definitions list 1 to {MAX_CHECK_COMMANDS} non-empty commands."
                )));
            }
            if check.kind == "command" && check.commands.is_empty() {
                return Err(CoreError::Invalid(format!(
                    "Command check definitions list 1 to {MAX_CHECK_COMMANDS} non-empty commands."
                )));
            }
            for command in &check.commands {
                if command.trim().is_empty()
                    || command.trim() != command
                    || command.chars().count() > MAX_COMMAND_CHARS
                    || command.contains(['\n', '\r'])
                    || command.chars().any(char::is_control)
                {
                    return Err(CoreError::Invalid(format!(
                        "Command check definitions list 1 to {MAX_CHECK_COMMANDS} non-empty commands."
                    )));
                }
            }
        }
        if let Some(prompt) = &step.prompt_template
            && (prompt.trim().is_empty()
                || prompt.chars().count() > MAX_PROMPT_CHARS
                || prompt.contains('\0'))
        {
            return Err(CoreError::Invalid(format!(
                "Use a prompt template of up to {MAX_PROMPT_CHARS} characters for step {id}."
            )));
        }
    }
    Ok(())
}

/// Validates one workflow template against the same plan rules used for a goal plan, plus the
/// template fields (roles, review flag, check definition, prompt bound), name and secrets.
pub(crate) fn validate_workflow(
    name: &str,
    steps: &[CrewWorkflowStep],
    base: &CrewGoalPlan,
) -> Result<()> {
    let _ = clean_name(name)?;
    if !(MIN_TEMPLATE_STEPS..=MAX_TEMPLATE_STEPS).contains(&steps.len()) {
        return Err(CoreError::Invalid(format!(
            "Provide {MIN_TEMPLATE_STEPS} to {MAX_TEMPLATE_STEPS} steps including work, check and review."
        )));
    }
    // Secret-scanned before the shared plan rules speak, so every field of the template reports the
    // workflow voice and no secret ever reaches a stored row.
    crate::crew::guard::refuse_secret(&json!({ "name": name, "steps": steps })).map_err(|_| {
        CoreError::Invalid("Remove secrets from workflow fields before saving.".into())
    })?;
    // The shared plan rules see the same graph, kinds and labels under the plan's delivery mode.
    let plan = CrewGoalPlan {
        objective: base.objective.clone(),
        acceptance: base.acceptance.clone(),
        delivery: base.delivery.clone(),
        steps: steps
            .iter()
            .map(|step| CrewGoalStep {
                id: step.id.clone(),
                title: step.label.clone(),
                kind: kind_of(step).to_owned(),
                depends_on: step.depends_on.clone(),
                ..Default::default()
            })
            .collect(),
    };
    crate::crew::goal::plan::validate(&plan)
        .map_err(|error| CoreError::Invalid(error.public_message()))?;
    validate_extras(steps)?;
    Ok(())
}

fn default_prompt(kind: CrewWorkflowStepKind, label: &str) -> String {
    match kind {
        CrewWorkflowStepKind::Work => format!("Work on {{objective}}: {label}."),
        CrewWorkflowStepKind::Check => format!("Verify {{objective}}: {label}."),
        CrewWorkflowStepKind::Review => format!("Review {{objective}}: {label}."),
        CrewWorkflowStepKind::Delivery => format!("Deliver {{objective}}: {label}."),
    }
}

fn template_prompt(
    prompt: Option<&str>,
    objective: &str,
    kind: CrewWorkflowStepKind,
    label: &str,
) -> String {
    match prompt {
        Some(existing) if existing.contains("{objective}") => existing.to_owned(),
        Some(existing) if !objective.trim().is_empty() => {
            existing.replace(objective, "{objective}")
        }
        Some(existing) => existing.to_owned(),
        None => default_prompt(kind, label),
    }
}

/// Converts a goal's current plan into a reusable template. Roles keep a recorded attempt's bot
/// role when known (otherwise the kind default), check steps keep the goal's configured checks,
/// and prompts are kept or generated with `{objective}` unless `include_prompts` is false.
pub(crate) fn workflow_from_goal(
    goal: &CrewGoal,
    profile: Option<&ProjectCrewProfile>,
    name: &str,
    include_prompts: bool,
) -> Result<CrewWorkflow> {
    let name = clean_name(name)?;
    let mut steps = Vec::with_capacity(goal.plan.steps.len());
    for step in &goal.plan.steps {
        let kind = match step.kind.as_str() {
            "work" => CrewWorkflowStepKind::Work,
            "check" => CrewWorkflowStepKind::Check,
            "review" => CrewWorkflowStepKind::Review,
            "delivery" => CrewWorkflowStepKind::Delivery,
            _ => {
                return Err(CoreError::Invalid(
                    "Each step must be work, check, review or delivery.".into(),
                ));
            }
        };
        let role = step
            .role
            .or_else(|| {
                goal.attempts
                    .iter()
                    .rev()
                    .find(|attempt| attempt.step_id == step.id)
                    .and_then(|attempt| {
                        profile
                            .and_then(|profile| {
                                profile.roster.iter().find(|bot| bot.id == attempt.bot_id)
                            })
                            .map(|bot| role_from_bot(bot.role))
                    })
            })
            .unwrap_or_else(|| default_role(kind));
        let review = kind == CrewWorkflowStepKind::Review;
        let check = if kind == CrewWorkflowStepKind::Check {
            Some(step.check.clone().unwrap_or_else(|| CrewWorkflowCheck {
                kind: "project".into(),
                commands: goal.checks.clone(),
            }))
        } else {
            None
        };
        let prompt_template = include_prompts.then(|| {
            template_prompt(
                step.prompt_template.as_deref(),
                &goal.plan.objective,
                kind,
                &step.title,
            )
        });
        steps.push(CrewWorkflowStep {
            id: step.id.clone(),
            label: step.title.clone(),
            kind,
            role,
            depends_on: step.depends_on.clone(),
            review,
            review_kind: review.then(|| INDEPENDENT_REVIEW.to_owned()),
            check,
            prompt_template,
        });
    }
    validate_workflow(&name, &steps, &goal.plan)?;
    let stamp = now();
    let revision = crew_workflow_revision(&name, &steps);
    Ok(CrewWorkflow {
        id: new_id(),
        project_id: String::new(),
        name,
        version: 1,
        revision,
        steps,
        created_at: stamp.clone(),
        updated_at: stamp,
    })
}

/// Builds a new goal plan from a saved template: plan objective/acceptance/delivery stay those of
/// the person's current goal request, while every step keeps the template's role, review gate,
/// check definition and prompt (with `{objective}` substituted by `objective_override` when given).
pub(crate) fn plan_from_workflow(
    workflow: &CrewWorkflow,
    base: &CrewGoalPlan,
    objective_override: Option<&str>,
) -> Result<CrewGoalPlan> {
    let substitution = match objective_override.map(str::trim) {
        Some(value) if !value.is_empty() => {
            if value.chars().count() > 200
                || value.contains(['\n', '\r'])
                || value.chars().any(char::is_control)
            {
                return Err(CoreError::Invalid(
                    "Use an objective of up to 200 characters on one line.".into(),
                ));
            }
            crate::crew::guard::refuse_secret(&json!(value))
                .map_err(|_| CoreError::Invalid("Remove secrets from the objective.".into()))?;
            value.to_owned()
        }
        Some(_) => {
            return Err(CoreError::Invalid(
                "Use an objective of up to 200 characters on one line.".into(),
            ));
        }
        None => base.objective.clone(),
    };
    let substituted: Vec<CrewWorkflowStep> = workflow
        .steps
        .iter()
        .map(|step| CrewWorkflowStep {
            prompt_template: step
                .prompt_template
                .as_deref()
                .map(|prompt| prompt.replace("{objective}", &substitution)),
            ..step.clone()
        })
        .collect();
    validate_workflow(&workflow.name, &substituted, base)?;
    let steps = substituted
        .into_iter()
        .map(|step| CrewGoalStep {
            id: step.id,
            title: step.label,
            kind: kind_name(step.kind).to_owned(),
            depends_on: step.depends_on,
            role: Some(step.role),
            review: step.review,
            review_kind: step.review_kind,
            check: step.check,
            prompt_template: step.prompt_template,
        })
        .collect();
    Ok(CrewGoalPlan {
        objective: base.objective.clone(),
        acceptance: base.acceptance.clone(),
        delivery: base.delivery.clone(),
        steps,
    })
}

/// The list row of one saved workflow: ordered steps inline plus counts by kind.
pub(crate) fn summary(workflow: CrewWorkflow) -> CrewWorkflowSummary {
    let mut counts = CrewWorkflowCounts {
        work: 0,
        check: 0,
        review: 0,
        delivery: 0,
    };
    for step in &workflow.steps {
        match step.kind {
            CrewWorkflowStepKind::Work => counts.work += 1,
            CrewWorkflowStepKind::Check => counts.check += 1,
            CrewWorkflowStepKind::Review => counts.review += 1,
            CrewWorkflowStepKind::Delivery => counts.delivery += 1,
        }
    }
    CrewWorkflowSummary {
        id: workflow.id,
        project_id: workflow.project_id,
        name: workflow.name,
        version: workflow.version,
        revision: workflow.revision,
        step_count: u32::try_from(workflow.steps.len()).unwrap_or(u32::MAX),
        counts,
        steps: workflow.steps,
        created_at: workflow.created_at,
        updated_at: workflow.updated_at,
    }
}

impl Core {
    /// `GET /api/crew/projects/{id}/workflows`: a project's saved workflows, newest name order,
    /// with the ordered steps inline and kind counts. Local, preview-gated.
    pub fn crew_project_workflows(&self, project_id: &str) -> Result<CrewWorkflowsResponse> {
        self.crew_preview_only()?;
        self.store.project(project_id)?;
        let workflows = self
            .store
            .list_crew_workflows(project_id)?
            .into_iter()
            .map(summary)
            .collect();
        Ok(CrewWorkflowsResponse {
            project_id: project_id.to_owned(),
            workflows,
        })
    }

    /// `DELETE /api/crew/projects/{id}/workflows/{workflow_id}`: Person local-only, project-scoped.
    pub fn crew_delete_project_workflow(&self, project_id: &str, workflow_id: &str) -> Result<()> {
        self.crew_preview_only()?;
        self.store.project(project_id)?;
        self.store.delete_crew_workflow(project_id, workflow_id)
    }

    /// Saves the current goal's plan as a project workflow template. The caller has already checked
    /// that this is a live interactive Team lead; the goal must be the thread's current goal.
    pub fn crew_save_goal_workflow(
        &self,
        thread: &Thread,
        goal_id: &str,
        name: &str,
        include_prompts: bool,
    ) -> Result<CrewWorkflow> {
        self.crew_preview_only()?;
        let name = clean_name(name)?;
        let goal = self
            .store
            .crew_goal(&thread.id)?
            .filter(|goal| goal.id == goal_id)
            .ok_or_else(|| CoreError::Invalid(STALE_GOAL.into()))?;
        if goal.plan.steps.is_empty() {
            return Err(CoreError::Invalid(
                "The goal has no plan steps to save yet.".into(),
            ));
        }
        let existing = self.store.list_crew_workflows(&thread.project_id)?;
        if existing.len() >= MAX_CREW_WORKFLOWS {
            return Err(CoreError::Invalid(format!(
                "This project already has {MAX_CREW_WORKFLOWS} saved workflows. Delete one before saving another."
            )));
        }
        if existing
            .iter()
            .any(|workflow| workflow.name.eq_ignore_ascii_case(&name))
        {
            return Err(CoreError::Invalid(format!(
                "A workflow named \"{name}\" already exists in this project."
            )));
        }
        let profile = self.ready_team_profile_for_thread(thread);
        let mut workflow = workflow_from_goal(&goal, profile.as_ref(), &name, include_prompts)?;
        workflow.project_id = thread.project_id.clone();
        self.store.insert_crew_workflow(&workflow)?;
        Ok(workflow)
    }

    /// Loads one saved workflow for planning from the given project. Another project's workflow is
    /// refused with the same sentence as an unknown one (no cross-project probing).
    pub fn crew_workflow_for_plan(
        &self,
        project_id: &str,
        workflow_id: &str,
    ) -> Result<CrewWorkflow> {
        self.crew_preview_only()?;
        self.store
            .crew_workflow(project_id, workflow_id)
            .map_err(|error| match error {
                CoreError::NotFound(_) => CoreError::Invalid(WORKFLOW_NOT_FOUND.into()),
                other => other,
            })
    }
}

#[cfg(test)]
#[path = "workflows/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "workflows/binding_tests.rs"]
mod binding_tests;

#[cfg(test)]
#[path = "workflows/change_proposals_tests.rs"]
mod change_proposals_tests;

#[cfg(test)]
#[path = "workflows/change_proposals_guard_tests.rs"]
mod change_proposals_guard_tests;

#[cfg(test)]
#[path = "workflows/supervised_bugfix_e2e_tests.rs"]
mod supervised_bugfix_e2e_tests;
