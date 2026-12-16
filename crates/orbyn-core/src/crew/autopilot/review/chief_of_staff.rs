use orbyn_contracts::ActionKind;
use serde_json::Value;

use super::read_tool::is_sem_read_tool;
use crate::app::Core;
use crate::crew::autopilot::{hard, shell};
use crate::governance::approvals::{ActionAsk, Review, RunScope};

/// Maximum number of distinct files Chief of Staff may directly edit in one Team-mode run
/// before edits must be delegated via `crew_delegate`.
pub(crate) const MAX_COS_DIRECT_EDIT_FILES: usize = 2;

enum CosWriteCheck {
    None,
    UnboundedPatch(&'static str),
    Files(Vec<String>),
}

impl Core {
    /// Denies built-in engine subagent tools (`subagent`, `Agent`, `Task`, `spawn_agent`, etc.)
    /// when a Ready Team-mode parent thread has enabled Project Crew bots, redirecting the Chief
    /// of Staff to delegate via the `crew_delegate` MCP tool instead. Runs before policy and
    /// permission-mode acceptance so it holds even in `FullAccess` mode across all engines routed
    /// through `ApprovalGate`.
    pub(super) fn deny_chief_of_staff_internal_subagent(
        &self,
        scope: &RunScope,
        ask: &ActionAsk,
    ) -> Option<Review> {
        if !matches!(ask.kind, ActionKind::Tool | ActionKind::Network) || !self.crew_enabled() {
            return None;
        }
        let tool_name = detect_internal_subagent_tool(ask)?;
        let thread = self.store.thread(&scope.thread_id).ok()?;
        if thread
            .lifecycle
            .as_ref()
            .is_some_and(|l| l.relation.as_deref() == Some("subagent"))
            || self.is_crew_worker_thread(&thread.id)
            || self.is_channel_bot_thread(&thread.id)
        {
            return None;
        }
        let profile = self.ready_team_profile_for_thread(&thread)?;
        let enabled: Vec<&str> = profile
            .roster
            .iter()
            .filter(|b| b.enabled && !b.id.eq_ignore_ascii_case("chief"))
            .map(|b| b.id.as_str())
            .collect();
        if enabled.is_empty() {
            return None;
        }
        Some(Review::Deny(format!(
            "This thread is in Team mode with Project Crew bots enabled ({}). \
             Do not spawn built-in engine subagents (`{tool_name}`) — delegate via the \
             `crew_delegate` MCP tool instead.",
            enabled.join(", ")
        )))
    }

    /// Enforces Team-mode Chief of Staff write boundaries when a Ready Team-mode parent thread
    /// has an enabled specialist writer Crew bot: allows small clear edits up to
    /// [`MAX_COS_DIRECT_EDIT_FILES`] distinct files per run and denies substantial inline writes
    /// (3+ distinct files or bulk `patch`/`git apply` mutations), redirecting the coordinator to
    /// `crew_delegate`. Solo mode, non-Ready profiles, subagent/worker threads, and rosters with
    /// no enabled writer bot pass through unchanged.
    pub(super) fn deny_chief_of_staff_excessive_writes(
        &self,
        scope: &RunScope,
        ask: &ActionAsk,
    ) -> Option<Review> {
        if !self.crew_enabled() {
            return None;
        }
        let check = chief_of_staff_write_targets(scope, ask);
        if matches!(check, CosWriteCheck::None) {
            return None;
        }
        let thread = self.store.thread(&scope.thread_id).ok()?;
        let writers = self.chief_of_staff_writer_bots(&thread)?;
        let writer_list = writers.join(", ");
        let primary_writer = writers.first().map(String::as_str).unwrap_or("build");
        match check {
            CosWriteCheck::None => None,
            CosWriteCheck::UnboundedPatch(cmd) => Some(Review::Deny(format!(
                "Coordinator boundary (Team mode): Chief of Staff cannot run bulk patch command \
                 `{cmd}` inline while specialist writer bot(s) are enabled ({writer_list}). \
                 Delegate implementation via `crew_delegate(bot=\"{primary_writer}\", prompt=\"...\", owned_paths=[...])`, \
                 or switch the thread to Solo mode to edit directly."
            ))),
            CosWriteCheck::Files(paths) => {
                let mut reg = self
                    .crew
                    .channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut distinct: std::collections::BTreeSet<String> = reg
                    .cos_edited_files
                    .get(&scope.run_id)
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default();
                if let Ok(kept) = self.store.kept_changes(&scope.run_id) {
                    for change in kept {
                        distinct.insert(change.path);
                    }
                }
                for path in &paths {
                    distinct.insert(path.clone());
                }
                if distinct.len() > MAX_COS_DIRECT_EDIT_FILES {
                    return Some(Review::Deny(format!(
                        "Coordinator boundary (Team mode): Chief of Staff direct edits are capped at \
                         {MAX_COS_DIRECT_EDIT_FILES} distinct files per turn (attempting {} files). \
                         Delegate substantial changes via `crew_delegate(bot=\"{primary_writer}\", prompt=\"...\", owned_paths=[...])` \
                         (enabled writer bots: {writer_list}), or switch the thread to Solo mode to edit directly.",
                        distinct.len()
                    )));
                }
                let entry = reg
                    .cos_edited_files
                    .entry(scope.run_id.clone())
                    .or_default();
                for path in paths {
                    *entry.entry(path).or_insert(0) += 1;
                }
                None
            }
        }
    }

    /// Releases a provisional Chief-of-Staff direct-edit reservation when the approval gate
    /// ultimately denies, expires, or cancels the action.
    pub(crate) fn release_chief_of_staff_write_reservation(
        &self,
        scope: &RunScope,
        ask: &ActionAsk,
    ) {
        let CosWriteCheck::Files(paths) = chief_of_staff_write_targets(scope, ask) else {
            return;
        };
        let mut reg = self
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(entry) = reg.cos_edited_files.get_mut(&scope.run_id) else {
            return;
        };
        for path in paths {
            if let Some(count) = entry.get_mut(&path) {
                if *count <= 1 {
                    entry.remove(&path);
                } else {
                    *count -= 1;
                }
            }
        }
        if entry.is_empty() {
            reg.cos_edited_files.remove(&scope.run_id);
        }
    }
}

/// Normalizes a write target path for per-run distinct-file counting.
fn normalize_cos_write_path(raw: &str, scope: &RunScope) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || matches!(trimmed, "/dev/null" | "NUL" | "nul") {
        return None;
    }
    if let Some(write_scope) = &scope.write_scope
        && let (Ok(checkout), Some(resolved)) = (
            crate::util::canonicalize(&write_scope.checkout),
            write_scope.resolved(trimmed),
        )
        && let Ok(rel) = resolved.strip_prefix(&checkout)
    {
        let s = rel.to_string_lossy().replace('\\', "/");
        if !s.is_empty() {
            return Some(s);
        }
    }
    let normalized = trimmed.replace('\\', "/");
    let normalized = normalized.trim_start_matches("./");
    (!normalized.is_empty()).then(|| normalized.to_owned())
}

/// Extracts repository write targets touched by `ask` for Chief-of-Staff coordinator accounting.
fn chief_of_staff_write_targets(scope: &RunScope, ask: &ActionAsk) -> CosWriteCheck {
    match ask.kind {
        ActionKind::FileChange => {
            let raw_targets: Vec<&str> = if ask.paths.is_empty() {
                vec![ask.target.as_str()]
            } else {
                ask.paths.iter().map(String::as_str).collect()
            };
            let mut out = Vec::new();
            for raw in raw_targets {
                if let Some(norm) = normalize_cos_write_path(raw, scope)
                    && !out.contains(&norm)
                {
                    out.push(norm);
                }
            }
            if out.is_empty() {
                CosWriteCheck::None
            } else {
                CosWriteCheck::Files(out)
            }
        }
        ActionKind::Command => {
            let commands = shell::simple_commands(&ask.target);
            if commands.is_empty() {
                return CosWriteCheck::None;
            }
            for cmd in &commands {
                if cmd.program == "patch" {
                    return CosWriteCheck::UnboundedPatch("patch");
                }
                if cmd.program == "git" && cmd.args.iter().any(|a| a == "apply" || a == "am") {
                    return CosWriteCheck::UnboundedPatch("git apply");
                }
            }
            let Some(worktree) = scope.write_scope.as_ref().map(|w| w.checkout.as_path()) else {
                return CosWriteCheck::None;
            };
            let mut cwd = Some(
                scope
                    .write_scope
                    .as_ref()
                    .map_or_else(|| worktree.to_path_buf(), |w| w.engine_cwd.clone()),
            );
            let mut out = Vec::new();
            for cmd in &commands {
                if matches!(cmd.program.as_str(), "cd" | "pushd" | "chdir" | "popd") {
                    let word = cmd
                        .args
                        .iter()
                        .find(|a| !a.starts_with('-'))
                        .map(String::as_str);
                    cwd = shell::change_dir(cwd.as_deref(), word);
                    continue;
                }
                // Coordinator git workflows (`git status`, `git checkout`, `git merge`,
                // `git worktree`, etc.) are not counted as direct source-file edits.
                if cmd.program == "git" {
                    continue;
                }
                for word in hard::writes(cmd) {
                    if let Some(rel) = shell::relative_from(&word, cwd.as_deref(), worktree)
                        && !rel.is_empty()
                        && !out.contains(&rel)
                    {
                        out.push(rel);
                    }
                }
            }
            if out.is_empty() {
                CosWriteCheck::None
            } else {
                CosWriteCheck::Files(out)
            }
        }
        _ => CosWriteCheck::None,
    }
}

pub(super) fn is_exempt_mcp_or_crew_tool(tool: &str) -> bool {
    let lower = tool.trim().to_ascii_lowercase();
    lower.starts_with("mcp__")
        || lower.starts_with("orbyn_")
        || lower.starts_with("crew_")
        || is_sem_read_tool(&lower)
        || lower.contains("crew_delegate")
}

/// Inspects an `ActionAsk` (both MCP/Claude `detail["tool"]` and ACP `detail["toolCall"]` /
/// `rawInput` / `_meta` shapes) and returns the matched internal subagent tool label when
/// the ask invokes an engine's built-in subagent primitive rather than an Orbyn MCP / Crew tool.
fn detect_internal_subagent_tool(ask: &ActionAsk) -> Option<String> {
    let explicit_names = [
        ask.detail.get("tool").and_then(Value::as_str),
        ask.detail.pointer("/toolCall/name").and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/toolName")
            .and_then(Value::as_str),
        ask.detail.pointer("/toolCall/tool").and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/title")
            .and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/rawInput/variant")
            .and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/rawInput/tool")
            .and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/rawInput/tool_name")
            .and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/rawInput/toolName")
            .and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/_meta/tool")
            .and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/_meta/toolName")
            .and_then(Value::as_str),
        Some(ask.target.as_str()),
    ];
    if explicit_names
        .iter()
        .flatten()
        .any(|name| is_exempt_mcp_or_crew_tool(name))
    {
        return None;
    }
    for candidate in explicit_names.into_iter().flatten() {
        if is_internal_subagent_tool(candidate) {
            return Some(candidate.trim().to_owned());
        }
    }
    if let Some(id) = ask
        .detail
        .pointer("/toolCall/toolCallId")
        .and_then(Value::as_str)
    {
        let lower = id.trim().to_ascii_lowercase();
        if lower.starts_with("invoke_subagent")
            || lower.starts_with("subagent_")
            || lower.starts_with("spawn_agent_")
            || lower.starts_with("define_subagent_")
        {
            let label = ask
                .detail
                .pointer("/toolCall/title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("subagent");
            return Some(label.to_owned());
        }
    }
    let meta_kind = ask
        .detail
        .pointer("/toolCall/_meta/kiro/kind")
        .or_else(|| ask.detail.pointer("/toolCall/_meta/kind"))
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    if matches!(
        meta_kind.as_deref(),
        Some("agent-subtask" | "subagent" | "task")
    ) {
        let label = ask
            .detail
            .pointer("/toolCall/title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("subagent");
        return Some(label.to_owned());
    }
    if let Some(input) = ask
        .detail
        .pointer("/toolCall/rawInput")
        .or_else(|| ask.detail.get("input"))
        .and_then(Value::as_object)
    {
        for key in ["subagent_type", "subagentType", "agent_type", "agentType"] {
            if let Some(kind) = input
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(format!("subagent ({kind})"));
            }
        }
        if let Some(subagent) = input.get("subagent")
            && (subagent.as_bool() == Some(true)
                || subagent
                    .as_str()
                    .map(str::trim)
                    .is_some_and(|s| !s.is_empty()))
        {
            let label = subagent
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("subagent");
            return Some(label.to_owned());
        }
        if let Some(agent) = input
            .get("agent")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let has_task_payload = ["prompt", "description", "task", "instructions"]
                .iter()
                .any(|k| {
                    input
                        .get(*k)
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty())
                });
            let lower = agent.to_ascii_lowercase();
            if has_task_payload
                || lower == "explore"
                || lower == "general"
                || lower.starts_with("orbyn-")
                || is_internal_subagent_tool(agent)
            {
                return Some(format!("subagent ({agent})"));
            }
        }
    }
    None
}

/// Returns true when `tool` names an engine's built-in internal subagent primitive rather than
/// an Orbyn MCP / Crew delegation tool. Also handles descriptive ACP `toolCall.title` strings
/// such as `"Task: audit skills"` or `"subagent (explore)"` by inspecting the leading token.
pub(super) fn is_internal_subagent_tool(tool: &str) -> bool {
    let trimmed = tool.trim();
    if trimmed.is_empty() || is_exempt_mcp_or_crew_tool(trimmed) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let head = lower
        .split(|c: char| c.is_whitespace() || matches!(c, ':' | '(' | '[' | '/'))
        .next()
        .unwrap_or("");
    matches!(
        head,
        "subagent"
            | "sub-agent"
            | "agent"
            | "task"
            | "explore"
            | "define_subagent"
            | "definesubagent"
            | "spawn_agent"
            | "spawnagent"
            | "delegate_task"
            | "delegatetask"
            | "runsubagent"
            | "run_subagent"
            | "invoke_subagent"
            | "invokesubagent"
            | "dispatch_agent"
            | "dispatchagent"
            | "create_subagent"
            | "createsubagent"
    )
}
