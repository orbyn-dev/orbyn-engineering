//! Persistent check definitions added from a closed Crew task's report (`orbyn-designs#894`).
//!
//! Saving a check stores a row in `crew_task_checks` and an audit event (`crew.task.add_check`) in one
//! transaction. It NEVER modifies `crew_answer_keys`, `crew_evidence`, `crew_gates`, or `.orbyn/crew.json`,
//! and NEVER triggers `crew_rerun_checks`, `crew_prove_head`, `judge`, or any worker/subprocess.

use std::path::PathBuf;

use orbyn_contracts::{
    self as wire, CheckKind, CheckParams, CrewCheck, CrewId, CrewShortText, reject_floats,
};
use serde_json::{Value, json};

use crate::app::Core;
use crate::crew::autopilot::Screened;
use crate::crew::flow::scrub::Scrub;
use crate::crew::guard::refuse_secret;
use crate::crew::lifecycle::is_final;
use crate::crew::{valid_id, wire_name};
use crate::error::{CoreError, Result};
use crate::store::{CrewTaskCheck, NewCrewTaskCheck};

/// Longest check label, `proves`, or `does_not_prove` text returned on the Run page.
pub(in crate::crew) const ADDED_CHECK_TEXT_MAX: usize = 200;

/// Human-readable one-line label for a typed check definition.
pub(crate) fn check_label(kind: CheckKind, params: &CheckParams) -> String {
    match params {
        CheckParams::Run(p) => p.run.clone(),
        CheckParams::FileScope(p) => {
            let globs: Vec<&str> = p.only.iter().map(|pat| pat.as_str()).collect();
            format!("file_scope: {}", globs.join(", "))
        }
        CheckParams::DiffSize(p) => match (p.max_files, p.max_lines) {
            (Some(files), Some(lines)) => {
                format!("diff_size: <= {files} files, <= {lines} lines")
            }
            (Some(files), None) => format!("diff_size: <= {files} files"),
            (None, Some(lines)) => format!("diff_size: <= {lines} lines"),
            (None, None) => "diff_size".to_owned(),
        },
        CheckParams::Schema(p) => format!("schema: {} -> {}", p.instance, p.schema),
        CheckParams::HttpProbe(p) => format!("http_probe: {} ({})", p.url, p.expect_status),
        CheckParams::Preview(p) => format!("preview: {} ({})", p.url, p.serve),
        CheckParams::Page(p) => format!("{}: {}", wire_name(&kind), p.url),
        CheckParams::Visual(p) => format!("visual_compare: {} ({})", p.frame, p.url),
        CheckParams::Budget(p) => {
            format!("performance_budget: {} <= {} ({})", p.metric, p.max, p.url)
        }
        CheckParams::Named(p) => {
            if let Some(name) = &p.name {
                format!("{}: {}", wire_name(&kind), name)
            } else if let Some(note) = &p.note {
                format!("{}: {}", wire_name(&kind), note)
            } else {
                wire_name(&kind)
            }
        }
        CheckParams::Empty(_) => wire_name(&kind),
    }
}

/// Converts a stored `crew_task_checks` row into a scrubbed [`wire::FlowRunAddedCheck`].
pub(crate) fn format_added_check(
    row: &CrewTaskCheck,
    scrub: &Scrub,
    truncated: &mut bool,
) -> Option<wire::FlowRunAddedCheck> {
    let kind: CheckKind = serde_json::from_value(Value::String(row.kind.clone())).ok()?;
    let params: Value = serde_json::from_str(&row.params).ok()?;
    let raw_label = CrewShortText::new("placeholder")
        .ok()
        .and_then(|proves| {
            let check = CrewCheck {
                id: CrewId::new("chk-saved").ok()?,
                kind,
                params,
                proves,
                does_not_prove: None,
            };
            check
                .typed_params()
                .ok()
                .map(|typed| check_label(kind, &typed))
        })
        .unwrap_or_else(|| wire_name(&kind));
    let (label, label_cut) = scrub.check_text(&raw_label, ADDED_CHECK_TEXT_MAX);
    let (proves, proves_cut) = scrub.check_text(&row.proves, ADDED_CHECK_TEXT_MAX);
    let mut dnp_cut = false;
    let does_not_prove = row.does_not_prove.as_deref().map(|text| {
        let (clean, cut) = scrub.check_text(text, ADDED_CHECK_TEXT_MAX);
        dnp_cut = cut;
        clean
    });
    *truncated |= label_cut || proves_cut || dnp_cut;
    Some(wire::FlowRunAddedCheck {
        id: row.id.clone(),
        kind,
        proves,
        does_not_prove,
        label,
        created_at: row.created_at.clone(),
    })
}

fn command_to_screen(params: &CheckParams) -> Option<&str> {
    match params {
        CheckParams::Run(p) => Some(&p.run),
        CheckParams::Preview(p) => Some(&p.serve),
        CheckParams::Visual(p) => Some(&p.serve),
        CheckParams::Budget(p) => Some(&p.serve),
        CheckParams::FileScope(_)
        | CheckParams::DiffSize(_)
        | CheckParams::Schema(_)
        | CheckParams::HttpProbe(_)
        | CheckParams::Page(_)
        | CheckParams::Named(_)
        | CheckParams::Empty(_) => None,
    }
}

impl Core {
    /// Saves a persistent check definition for a closed Crew work task without re-running the task.
    pub async fn crew_add_task_check(
        &self,
        task_id: &str,
        body: wire::AddTaskCheckBody,
        actor: &str,
    ) -> Result<wire::FlowRunAddedCheck> {
        self.crew_preview_only()?;
        valid_id(task_id)?;

        let Some(task) = self.store.crew_task(task_id)? else {
            return Err(CoreError::NotFound(format!("crew task {task_id}")));
        };
        if !self.store.crew_task_is_work(&task.id)? {
            return Err(CoreError::NotFound(format!("crew task {task_id}")));
        }
        let (_, project_path) = self.store.trusted_crew_task_project(&task.id)?;
        if !is_final(&task.state) {
            return Err(CoreError::CrewTaskBusy(
                "Only a closed task can save a persistent check.".into(),
            ));
        }

        let proves = CrewShortText::new(body.proves.trim())
            .map_err(|err| CoreError::Invalid(format!("proves: {err}")))?;
        let does_not_prove = body
            .does_not_prove
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                CrewShortText::new(s)
                    .map_err(|err| CoreError::Invalid(format!("does_not_prove: {err}")))
            })
            .transpose()?;

        reject_floats(&body.params).map_err(|err| CoreError::Invalid(err.message))?;
        let check = CrewCheck {
            id: CrewId::new("chk-new").map_err(CoreError::Invalid)?,
            kind: body.kind,
            params: body.params.clone(),
            proves: proves.clone(),
            does_not_prove: does_not_prove.clone(),
        };
        check
            .validate()
            .map_err(|err| CoreError::Invalid(err.message))?;
        let typed = check
            .typed_params()
            .map_err(|err| CoreError::Invalid(err.message))?;

        let secret_payload = json!({
            "proves": proves.as_str(),
            "does_not_prove": does_not_prove.as_ref().map(CrewShortText::as_str),
            "params": &body.params,
        });
        refuse_secret(&secret_payload).map_err(|err| CoreError::Invalid(err.message))?;

        if let Some(command) = command_to_screen(&typed) {
            let run = self.store.crew_run(&task.id)?;
            let key = self.store.crew_answer_key(&task.id)?;
            let protected = key
                .as_ref()
                .map_or(&[][..], |k| k.protected_paths.as_slice());
            let base = run.as_ref().and_then(|r| r.base_commit.as_deref());
            let screen_dir = run
                .as_ref()
                .and_then(|r| r.worktree.as_deref())
                .map(PathBuf::from)
                .filter(|path| path.exists())
                .unwrap_or_else(|| PathBuf::from(&project_path));
            if let Screened::Refused(rule) = self
                .crew_screen_command(&screen_dir, base, protected, command)
                .await
            {
                return Err(CoreError::Invalid(format!(
                    "Check command refused by rule {rule}."
                )));
            }
        }

        let kind_wire = wire_name(&body.kind);
        let params_json = serde_json::to_string(&body.params)?;
        let saved = self.store.add_crew_task_check(NewCrewTaskCheck {
            task_id: &task.id,
            kind: &kind_wire,
            proves: proves.as_str(),
            does_not_prove: does_not_prove.as_ref().map(CrewShortText::as_str),
            params_json: &params_json,
            actor,
        })?;

        let person = self.display_redactor()?;
        let scrub = Scrub::of_run(self, &person, &task.crew_id, &task.id)?;
        let mut truncated = false;
        format_added_check(&saved, &scrub, &mut truncated)
            .ok_or_else(|| CoreError::Internal("saved check could not be formatted".into()))
    }
}
