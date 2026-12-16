//! Running an Orbyn tool: the approval gate, then the call, then the audit record.

use super::definitions::TOOLS;
use super::{
    device_tool_summary, is_device_tool, number, pull_check_name, pull_merge_args,
    pull_respond_args, pull_review, text,
};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::governance::approvals::{ActionAsk, Verdict};
use crate::store::AuditRecord;
use crate::tools::mcp::McpBinding;
use orbyn_contracts::{ActionKind, CreateThread, Thread};
use serde_json::{Value, json};

mod device;
mod issues;
mod preview;
mod project;
mod pulls;
mod sem;
mod threads;

fn tool_effect_summary(name: &str, args: &Value) -> Result<String> {
    Ok(match name {
        "orbyn_project_create" => format!(
            "Add existing folder {} to Orbyn as untrusted; keep all files",
            text(args, "path")?
        ),
        "orbyn_project_delete" => format!(
            "Remove project {} at {} from Orbyn; keep all files",
            text(args, "project_id")?,
            text(args, "path")?
        ),
        "orbyn_pull_request_comment" => format!(
            "Comment on pull request #{} of this project",
            number(args, "number")?
        ),
        "orbyn_issue_create" => format!(
            "Create issue \"{}\" in this project's tracker",
            text(args, "title")?
        ),
        "orbyn_issue_comment" => format!(
            "Comment on issue {} in this project's tracker",
            text(args, "key")?
        ),
        "orbyn_issue_set_state" => format!(
            "Move issue {} to state {} in this project's tracker",
            text(args, "key")?,
            text(args, "state")?
        ),
        "orbyn_pull_request_respond" => {
            let (_, body, resolved) = pull_respond_args(args)?;
            let what = if body.is_some() {
                match resolved {
                    Some(true) => "Reply to and resolve a review thread",
                    Some(false) => "Reply to and unresolve a review thread",
                    None => "Reply to a review thread",
                }
            } else if resolved == Some(true) {
                "Resolve a review thread"
            } else {
                "Unresolve a review thread"
            };
            format!(
                "{what} on pull request #{} of this project",
                number(args, "number")?
            )
        }
        "orbyn_pull_request_update" => {
            let named: Vec<&str> = ["title", "body", "draft"]
                .into_iter()
                .filter(|field| args.get(*field).is_some_and(|value| !value.is_null()))
                .collect();
            format!(
                "Update pull request #{} of this project ({})",
                number(args, "number")?,
                named.join(", ")
            )
        }
        "orbyn_pull_request_review" => {
            let review = pull_review(args)?;
            format!(
                "Submit a {} review on pull request #{} of this project",
                review.event.replace('_', " "),
                number(args, "number")?
            )
        }
        "orbyn_pull_request_merge" => {
            let (method, _, delete_branch) = pull_merge_args(args)?;
            let mut summary = format!(
                "Merge pull request #{} of this project ({method})",
                number(args, "number")?
            );
            if delete_branch {
                summary.push_str(" and delete its branch");
            }
            summary
        }
        "orbyn_pull_request_ci_rerun" => format!(
            "Re-run the failed jobs of check {} on pull request #{} of this project",
            pull_check_name(args)?,
            number(args, "number")?
        ),
        // A device tool checks its own arguments here, before the gate asks, so a
        // value the service would refuse never becomes an approval request.
        name if is_device_tool(name) => device_tool_summary(name, args)?,
        _ => format!("Use {name}"),
    })
}

impl Core {
    /// Runs one of Orbyn's tools for `binding`'s run. A tool with an effect is
    /// refused unless the gate allows it, and the gate's reason comes back.
    pub async fn call_orbyn_tool(
        &self,
        binding: &McpBinding,
        name: &str,
        args: &Value,
    ) -> Result<Value> {
        let tool = TOOLS
            .iter()
            .find(|tool| tool.name == name)
            .ok_or_else(|| CoreError::NotFound(format!("tool {name}")))?;
        // The device tools are listed only where this machine has platform tools, so
        // elsewhere the name is unknown, as if the table never held it.
        if is_device_tool(name) && !self.devices.tools_available() {
            return Err(CoreError::NotFound(format!("tool {name}")));
        }
        self.refuse_for_crew_worker(binding, name, args)?;
        let permit = self.crew_workspace_permit(
            &binding.scope.project_id,
            &binding.scope.thread_id,
            &binding.scope.run_id,
            name,
        )?;
        let preview = self.project_tool_preview(binding, name, args).await?;
        let args = preview.as_ref().unwrap_or(args);
        if tool.effect {
            let summary = tool_effect_summary(name, args)?;
            let ask = ActionAsk {
                kind: ActionKind::Tool,
                target: name.to_owned(),
                summary,
                detail: args.clone(),
                paths: Vec::new(),
            };
            if let Verdict::Deny(reason) = self.gate.request(&binding.scope, ask).await {
                return Err(CoreError::PolicyDenied(reason));
            }
        }
        // The device tools carry the deepest chain on the tool surface, so they run before the
        // general dispatcher's large frame exists, and their own future lives on the heap: a
        // debug build's transport call must fit a normal thread's stack (#1515).
        if is_device_tool(name) {
            return Box::pin(self.run_device_tool(binding, name, args)).await;
        }
        self.run_orbyn_tool(binding, name, args, permit.as_ref())
            .await
    }

    /// A new thread in the caller's project with a first message.
    pub(in crate::tools::mcp::tools) async fn launch(
        &self,
        own: &Thread,
        spec: &Value,
        worktree: Option<String>,
    ) -> Result<Value> {
        let string = |key: &str| spec.get(key).and_then(Value::as_str).map(str::to_owned);
        let thread = self
            .create_thread(CreateThread {
                project_id: Some(own.project_id.clone()),
                engine: string("engine").unwrap_or_else(|| own.engine.clone()),
                model: None,
                title: string("title"),
                worktree,
                skill_profile: own.skill_profile.clone(),
                base_branch: string("base_branch"),
                effort: None,
                options: std::collections::BTreeMap::new(),
                branch_name_seed: None,
            })
            .await?;
        self.runs.enqueue(&thread.id, text(spec, "prompt")?, &[])?;
        Ok(json!({ "thread_id": thread.id }))
    }

    /// A checkout file as an attachment. Trust, `..`, links and `.git` are the same
    /// checks as any file route, and a thread can only draw on its own checkout.
    pub(in crate::tools::mcp::tools) fn attach_from_checkout(
        &self,
        own: &Thread,
        target: &str,
        path: &str,
    ) -> Result<orbyn_contracts::Attachment> {
        let bytes = self.open_raw_file(&own.id, path, true)?;
        let mut body = Vec::new();
        std::io::Read::read_to_end(&mut &bytes.file, &mut body)?;
        self.add_attachment(target, &bytes.name, "application/octet-stream", &body)
    }

    pub(in crate::tools::mcp::tools) async fn run_orbyn_tool(
        &self,
        binding: &McpBinding,
        name: &str,
        args: &Value,
        permit: Option<&crate::crew::workspaces::WorkspacePermit>,
    ) -> Result<Value> {
        let actor = format!("engine:{}", binding.scope.engine);
        let own = self.store.thread(&binding.scope.thread_id)?;
        if name.starts_with("orbyn_preview") {
            if self.preference("enable_agent_browser_access", Some(&own.project_id))?
                == json!(false)
            {
                return Err(CoreError::Invalid(
                    "Agents can't use the browser here. It's turned off in Settings.".into(),
                ));
            }
            return self
                .run_preview_tool(&own, &actor, name, args, permit)
                .await;
        }
        if let Some(permit) = permit {
            permit.recheck(self)?;
        }
        if name.starts_with("orbyn_pull_") {
            return self.run_pull_tool(&own, &actor, name, args).await;
        }
        if name.starts_with("orbyn_issue_") {
            return self.run_issue_tool(&own, name, args).await;
        }
        if name.starts_with("sem_") {
            return self.run_sem_tool(binding, &own, name, args).await;
        }
        match name {
            "orbyn_thread_list"
            | "orbyn_thread_read"
            | "orbyn_thread_search"
            | "orbyn_thread_wait"
            | "orbyn_queue_list"
            | "orbyn_pending_requests"
            | "orbyn_task_status"
            | "orbyn_thread_launch"
            | "orbyn_threads_create"
            | "orbyn_thread_send"
            | "orbyn_attachment_add"
            | "orbyn_attachment_discard"
            | "orbyn_thread_organize"
            | "orbyn_thread_configure"
            | "orbyn_thread_update"
            | "orbyn_workflow_stop"
            | "orbyn_thread_interrupt"
            | "orbyn_task_cancel"
            | "orbyn_delegate_task" => {
                self.run_thread_tool(binding, &own, &actor, name, args)
                    .await
            }
            _ => {
                self.run_project_tool(binding, &own, &actor, name, args)
                    .await
            }
        }
    }

    /// Records a call before it happens, whichever way the gate then goes.
    pub(crate) fn note_tool(&self, binding: &McpBinding, name: &str) -> Result<()> {
        self.store.append_audit(&AuditRecord {
            actor: format!("engine:{}", binding.scope.engine),
            action: "tool.call".into(),
            target: name.to_owned(),
            decision: None,
            source: "engine".into(),
            thread_id: Some(binding.scope.thread_id.clone()),
            run_id: Some(binding.scope.run_id.clone()),
            detail: Value::Null,
        })?;
        Ok(())
    }
}
