//! Versioned Crew workflow binding validation and zero-side-effect dry-run preview.

use std::collections::BTreeSet;

use orbyn_contracts::{
    CrewGoalPlan, CrewWorkflowBinding, CrewWorkflowDryRunPreview, CrewWorkflowRole,
    CrewWorkflowStep, CrewWorkflowStepKind, ProjectCrewProfileState,
};
use serde_json::json;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::crew_workflow_revision;

use super::{role_from_bot, validate_workflow};

fn role_name(role: CrewWorkflowRole) -> &'static str {
    match role {
        CrewWorkflowRole::Lead => "lead",
        CrewWorkflowRole::Builder => "builder",
        CrewWorkflowRole::Reviewer => "reviewer",
        CrewWorkflowRole::Designer => "designer",
        CrewWorkflowRole::Tester => "tester",
        CrewWorkflowRole::Researcher => "researcher",
        CrewWorkflowRole::Architect => "architect",
        CrewWorkflowRole::Custom => "custom",
    }
}

fn delivery_mode_for_steps(steps: &[CrewWorkflowStep]) -> &'static str {
    if steps
        .iter()
        .any(|step| step.kind == CrewWorkflowStepKind::Delivery)
    {
        "pr"
    } else {
        "patch"
    }
}

fn validate_objective_template(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > 200
        || trimmed.contains(['\n', '\r'])
        || trimmed.chars().any(char::is_control)
    {
        return Err(CoreError::Invalid(
            "Use an objective of up to 200 characters on one line.".into(),
        ));
    }
    crate::crew::guard::refuse_secret(&json!(trimmed))
        .map_err(|_| CoreError::Invalid("Remove secrets from the objective.".into()))?;
    Ok(trimmed.to_owned())
}

fn collect_preview_fields(
    project_id: &str,
    workflow_name: &str,
    workflow_version: u32,
    steps: &[CrewWorkflowStep],
    objective_template: Option<&str>,
) -> (Vec<String>, Vec<String>, Vec<String>, String) {
    let mut dependencies = Vec::new();
    let mut seen_roles = BTreeSet::new();
    let mut roles = Vec::new();
    let mut checks = Vec::new();

    for step in steps {
        for dep in &step.depends_on {
            dependencies.push(format!("{} <- {}", step.id, dep));
        }
        let name = role_name(step.role);
        if seen_roles.insert(name) {
            roles.push(name.to_owned());
        }
        if step.kind == CrewWorkflowStepKind::Check {
            match &step.check {
                Some(check) if !check.commands.is_empty() => {
                    for cmd in &check.commands {
                        checks.push(format!("{}: {} ({})", step.id, cmd, check.kind));
                    }
                }
                Some(check) => {
                    checks.push(format!("{}: {}", step.id, check.kind));
                }
                None => {
                    checks.push(format!("{}: project", step.id));
                }
            }
        }
    }

    let mut scope_summary = format!(
        "Project {project_id} · workflow \"{workflow_name}\" v{workflow_version} ({} steps)",
        steps.len()
    );
    if let Some(objective) = objective_template
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        scope_summary.push_str(&format!(" · objective: {objective}"));
    }
    (dependencies, roles, checks, scope_summary)
}

impl Core {
    /// Evaluates a versioned Crew workflow binding against `project_id` with zero side effects:
    /// checks project ownership, version/revision pinning, DAG/template validity, and enabled
    /// project roster roles.
    pub(crate) fn evaluate_crew_workflow_binding(
        &self,
        project_id: &str,
        binding: &CrewWorkflowBinding,
    ) -> Result<CrewWorkflowDryRunPreview> {
        let workflow = match self.store.crew_workflow(project_id, &binding.workflow_id) {
            Ok(workflow) => workflow,
            Err(CoreError::NotFound(_)) => {
                return Ok(CrewWorkflowDryRunPreview {
                    workflow_id: binding.workflow_id.clone(),
                    workflow_version: binding.workflow_version,
                    workflow_revision: binding.workflow_revision.clone(),
                    project_id: project_id.to_owned(),
                    valid: false,
                    errors: vec!["Workflow was not found in this project.".into()],
                    step_count: 0,
                    dependencies: Vec::new(),
                    roles: Vec::new(),
                    checks: Vec::new(),
                    scope_summary: format!("Project {project_id}: workflow not found"),
                });
            }
            Err(other) => return Err(other),
        };

        let mut errors = Vec::new();
        let computed_revision = crew_workflow_revision(&workflow.name, &workflow.steps);

        if binding.workflow_version != workflow.version {
            errors.push(format!(
                "Workflow version mismatch: binding pins v{}, but saved workflow is v{}.",
                binding.workflow_version, workflow.version
            ));
        }
        if binding.workflow_revision.trim().is_empty()
            || binding.workflow_revision != workflow.revision
            || binding.workflow_revision != computed_revision
        {
            errors.push(
                "Workflow revision mismatch: binding revision does not match the saved workflow."
                    .into(),
            );
        }

        let (validated_objective, objective_for_validation) =
            match binding.objective_template.as_deref() {
                Some(raw) => match validate_objective_template(raw) {
                    Ok(clean) => (Some(clean.clone()), clean),
                    Err(error) => {
                        errors.push(error.public_message());
                        (None, "Workflow dry-run objective".to_owned())
                    }
                },
                None => (None, "Workflow dry-run objective".to_owned()),
            };

        let base = CrewGoalPlan {
            objective: objective_for_validation,
            acceptance: "Workflow binding validation".into(),
            delivery: delivery_mode_for_steps(&workflow.steps).to_owned(),
            steps: Vec::new(),
        };
        if let Err(error) = validate_workflow(&workflow.name, &workflow.steps, &base) {
            errors.push(error.public_message());
        }

        let profile = self.store.project_crew_profile(project_id)?;
        let requires_roster_roles = workflow
            .steps
            .iter()
            .any(|step| step.role != CrewWorkflowRole::Lead);
        if requires_roster_roles
            && profile
                .as_ref()
                .is_some_and(|profile| profile.state != ProjectCrewProfileState::Ready)
        {
            errors.push(
                "Project Crew profile is not ready (configure or refresh the Crew profile before binding workflows)."
                    .into(),
            );
        }
        let enabled_roles: BTreeSet<&'static str> = profile
            .as_ref()
            .filter(|profile| profile.state == ProjectCrewProfileState::Ready)
            .map(|profile| {
                profile
                    .roster
                    .iter()
                    .filter(|bot| bot.enabled)
                    .map(|bot| role_name(role_from_bot(bot.role)))
                    .collect()
            })
            .unwrap_or_default();

        let mut checked_missing = BTreeSet::new();
        for step in &workflow.steps {
            if step.role == CrewWorkflowRole::Lead {
                continue;
            }
            let name = role_name(step.role);
            if !enabled_roles.contains(name) && checked_missing.insert(name) {
                errors.push(format!(
                    "Missing enabled Crew role \"{name}\" in project roster."
                ));
            }
        }

        let (dependencies, roles, checks, scope_summary) = collect_preview_fields(
            project_id,
            &workflow.name,
            workflow.version,
            &workflow.steps,
            validated_objective.as_deref(),
        );

        Ok(CrewWorkflowDryRunPreview {
            workflow_id: workflow.id,
            workflow_version: workflow.version,
            workflow_revision: computed_revision,
            project_id: project_id.to_owned(),
            valid: errors.is_empty(),
            errors,
            step_count: u32::try_from(workflow.steps.len()).unwrap_or(u32::MAX),
            dependencies,
            roles,
            checks,
            scope_summary,
        })
    }

    /// Fail-closed verification of a workflow binding for automation save and fire-time checks.
    pub(crate) fn verify_crew_workflow_binding(
        &self,
        project_id: &str,
        binding: &CrewWorkflowBinding,
    ) -> Result<CrewWorkflowDryRunPreview> {
        self.crew_preview_only()?;
        let preview = self.evaluate_crew_workflow_binding(project_id, binding)?;
        if !preview.valid {
            return Err(CoreError::Invalid(preview.errors.join(" ")));
        }
        Ok(preview)
    }

    /// Validates and normalizes an optional workflow binding before persisting a scheduled task.
    pub(crate) fn prepare_crew_workflow_binding(
        &self,
        project_id: &str,
        binding: &mut Option<CrewWorkflowBinding>,
    ) -> Result<()> {
        if let Some(binding) = binding.as_mut() {
            self.verify_crew_workflow_binding(project_id, binding)?;
            if let Some(objective) = &mut binding.objective_template {
                *objective = objective.trim().to_owned();
            }
        }
        Ok(())
    }

    /// `POST /api/crew/projects/{id}/workflows/dry-run`: zero-side-effect preview of a versioned
    /// workflow binding for a project. Local, preview-gated.
    pub fn crew_workflow_dry_run(
        &self,
        project_id: &str,
        binding: &CrewWorkflowBinding,
    ) -> Result<CrewWorkflowDryRunPreview> {
        self.crew_preview_only()?;
        self.store.project(project_id)?;
        self.evaluate_crew_workflow_binding(project_id, binding)
    }
}
