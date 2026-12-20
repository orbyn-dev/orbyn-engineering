use std::path::Path;

use orbyn_contracts::Thread;
use serde_json::Value;

use super::super::{optional_text, text};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::tools::mcp::McpBinding;

/// Resolves the strict checkout/worktree path from the caller's `McpBinding`.
fn mcp_sem_checkout<'a>(binding: &'a McpBinding, own: &'a Thread) -> &'a Path {
    binding
        .scope
        .write_scope
        .as_ref()
        .map(|w| w.checkout.as_path())
        .unwrap_or_else(|| Path::new(&own.cwd))
}

/// Parses an optional `mode` argument for `sem_find`.
fn sem_find_mode(args: &Value) -> Result<crate::vcs::sem::SemFindMode> {
    use crate::vcs::sem::SemFindMode;
    match optional_text(args, "mode")?.as_deref() {
        None | Some("") | Some("exact") => Ok(SemFindMode::Exact),
        Some("callers") => Ok(SemFindMode::Callers),
        Some("refs") => Ok(SemFindMode::Refs),
        Some("context") => Ok(SemFindMode::Context),
        Some(other) => Err(CoreError::Invalid(format!(
            "Unknown sem_find mode '{other}'; expected exact, callers, refs, or context."
        ))),
    }
}

/// Parses an optional boolean argument, defaulting `None`/`null` to `false`.
fn optional_bool(args: &Value, key: &str) -> Result<bool> {
    match args.get(key).filter(|value| !value.is_null()) {
        None => Ok(false),
        Some(value) => value
            .as_bool()
            .ok_or_else(|| CoreError::Invalid(format!("{key} must be true or false."))),
    }
}

impl Core {
    pub(super) async fn run_sem_tool(
        &self,
        binding: &McpBinding,
        own: &Thread,
        name: &str,
        args: &Value,
    ) -> Result<Value> {
        Ok(match name {
            "sem_find" => {
                let query = text(args, "query")?;
                let mode = sem_find_mode(args)?;
                let file = optional_text(args, "file")?;
                let checkout = mcp_sem_checkout(binding, own);
                let res = self
                    .sem_find_in(checkout, query, mode, file.as_deref())
                    .await?;
                serde_json::to_value(res).map_err(|e| CoreError::Internal(e.to_string()))?
            }
            "sem_diff" => {
                let range = optional_text(args, "range")?;
                let staged = optional_bool(args, "staged")?;
                let checkout = mcp_sem_checkout(binding, own);
                let res = self.sem_diff_in(checkout, range.as_deref(), staged).await?;
                serde_json::to_value(res).map_err(|e| CoreError::Internal(e.to_string()))?
            }
            "sem_impact" => {
                let target = optional_text(args, "target")?;
                let diff = optional_text(args, "diff")?;
                let file = optional_text(args, "file")?;
                let tests = optional_bool(args, "tests")?;
                let checkout = mcp_sem_checkout(binding, own);
                let res = self
                    .sem_impact_in(
                        checkout,
                        target.as_deref(),
                        diff.as_deref(),
                        file.as_deref(),
                        tests,
                    )
                    .await?;
                if res.available
                    && !res.affected_files.is_empty()
                    && let Err(error) =
                        self.record_semantic_impact_drift(&own.project_id, &res.affected_files)
                {
                    tracing::debug!(%error, "sem impact feature drift was not recorded");
                }
                serde_json::to_value(res).map_err(|e| CoreError::Internal(e.to_string()))?
            }
            "sem_certify" => {
                let range = optional_text(args, "range")?;
                let checkout = mcp_sem_checkout(binding, own);
                let res = self.sem_certify_in(checkout, range.as_deref()).await?;
                serde_json::to_value(res).map_err(|e| CoreError::Internal(e.to_string()))?
            }
            other => return Err(CoreError::NotFound(format!("tool {other}"))),
        })
    }
}
