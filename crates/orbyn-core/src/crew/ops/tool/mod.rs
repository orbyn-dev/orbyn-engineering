//! The Crew tools. `crew_route` is the dry run of the router. It answers which engine a brief would go to and
//! why, and starts nothing: no thread, no run, no worktree, no engine started for limits
//! (they are read from the cache only), and nothing is stored. It is
//! behind the Crew Preview flag (`CoreConfig::crew_preview`, off by default), so with the
//! flag off the tool is neither listed nor callable.

use orbyn_contracts::{CrewError, CrewTimestamp, CrewToken, ErrorCode};
use serde_json::{Value, json};

use crate::app::Core;
use crate::crew::tiers::RouterConfig;
use crate::tools::mcp::McpBinding;

pub const ROUTE_TOOL: &str = "crew_route";
pub const START_TOOL: &str = "crew_start";
pub const DELEGATE_TOOL: &str = "crew_delegate";
pub(in crate::crew) const ACCEPT_STEP_TOOL: &str = "crew_accept_step";
pub const REPORT_TOOL: &str = "crew_report";
pub const RESUME_TOOL: &str = "crew_resume";
pub const STOP_TOOL: &str = "crew_stop";
pub const RESTORE_PLAN_TOOL: &str = "crew_restore_plan";
pub const RESTORE_CONTEXT_TOOL: &str = "crew_restore_context";
pub const CONTEXT_CANDIDATES_TOOL: &str = "crew_context_candidates";
pub const TELL_USER_TOOL: &str = "crew_tell_user";

/// Whether `name` is a Crew tool.
pub fn is_tool(name: &str) -> bool {
    [
        ROUTE_TOOL,
        START_TOOL,
        DELEGATE_TOOL,
        REPORT_TOOL,
        ACCEPT_STEP_TOOL,
        RESUME_TOOL,
        STOP_TOOL,
        RESTORE_PLAN_TOOL,
        RESTORE_CONTEXT_TOOL,
        CONTEXT_CANDIDATES_TOOL,
        TELL_USER_TOOL,
    ]
    .contains(&name)
        || crate::crew::LEASE_TOOLS.contains(&name)
        || crate::crew::BUS_TOOLS.contains(&name)
        || crate::crew::REVIEW_TOOLS.contains(&name)
        || crate::crew::MERGE_TOOLS.contains(&name)
        || crate::crew::counterexamples::is_tool(name)
}

/// The member id the lead thread has in a crew (the conformance fixtures call it `lead-01`).
pub(in crate::crew) const LEAD_MEMBER: &str = "lead-01";

/// The tool as `tools/list` shows it.
pub fn tool_specs() -> Vec<Value> {
    tool_specs_for_thread(true)
}

pub(crate) fn delegate_tool_spec() -> Value {
    json!({
        "name": DELEGATE_TOOL,
        "description": "Preview, Chief of Staff / Task Lead: primary tool to delegate tasks directly to a \
            configured Project Crew bot in this project (use this instead of built-in engine subagents \
            or legacy `crew_route`). `bot` is the bot id or name. `prompt` is the clear task brief. \
            `owned_paths` is an optional list of relative paths or `dir/**` prefixes (or `**` for whole \
            worktree) for parallel write-lease scoping. `target_repo` is an optional nested repository \
            slug (or `repo/<slug>`) under `<project>/repo/` when targeting a nested Git repository. \
            `dispatch_key` is an optional explicit attempt identity (1–128 chars of A-Z a-z 0-9 . _ : -): \
            the same key returns the prior assignment without creating or enqueuing another task; a new \
            key is an explicit new attempt. When omitted, the identity is derived from the run id and \
            canonical arguments, so a retransmission in the same run deduplicates while a later turn \
            or run is a new attempt; pass distinct keys for intentional identical work in one run. \
            Returns immediately; Orbyn automatically wakes the caller in a follow-up turn with \
            `<crew-bot-results>` once every bot delegated in the turn settles — end your turn cleanly \
            instead of polling with `orbyn_thread_wait`.",
        "inputSchema": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "bot": { "type": "string" },
                "prompt": { "type": "string" },
                "owned_paths": {
                    "type": "array",
                    "items": { "type": "string" },
                },
                "target_repo": { "type": "string" },
                "dispatch_key": {
                    "type": "string",
                    "maxLength": 128,
                    "pattern": "^[A-Za-z0-9._:-]+$",
                    "description": "Optional explicit attempt identity (1-128 chars of A-Z a-z 0-9 . _ : -; one line, no secrets). Same key returns the prior assignment; a new key starts a new attempt. Omitted derives identity from run id + canonical args: a retransmission in the same run deduplicates, a later turn/run is a new attempt, and intentional identical work in one run must pass distinct keys."
                },
                "history": {
                    "type": "array",
                    "maxItems": 8,
                    "items": { "type": "string" },
                    "description": "Optional finished run ids of this conversation whose user/assistant messages are captured at dispatch as reference data for continuation work. Default is the brief only; unfinished turns, later messages, other conversations and inherited authority are refused."
                },
            },
            "required": ["bot", "prompt"],
        },
    })
}

/// The goal actions are visible only to an eligible Team lead. Keep the helper's original
/// bot and prompt schema separate from the lead's plan and receipt calls.
pub(in crate::crew) fn enable_goal_actions(spec: &mut Value) {
    spec["description"] = json!(
        "Delegate with bot, prompt, optional owned_paths, target_repo and dispatch_key. dispatch_key is an optional explicit attempt identity (1-128 chars of A-Z a-z 0-9 . _ : -): the same key returns the prior assignment without enqueuing again; a new key is an explicit new attempt; when omitted it derives from the run id and canonical args (same-run retransmissions deduplicate, a later turn/run is a new attempt; pass distinct keys for intentional identical work in one run). For a person's Crew goal request, first use action=plan with steps (work, check, review and optional delivery), or action=plan with workflow_id to start the plan from a saved project workflow. Save the current goal's plan as a reusable template with action=save_workflow, goal_id, name and optional include_prompts (default true). Inspect with action=status. Dispatch each ready step with goal_id, step_id, reason, bot and prompt. End the turn after dispatching all ready work. Before verification use action=integrate with goal_id to merge the recorded writer commits. Request authorized delivery or verify an existing pull with action=deliver, goal_id, step_id, reason and delivery. Present selected final files with action=present, goal_id, step_id and path (observed changed files or files inside the step's write scope only). Ask a running step's worker once for a progress checkpoint with action=checkpoint, goal_id, step_id and optional note (up to 500 characters): this never cancels, stops or restarts work, and a real report or progress acknowledges it. Finish with action=complete, goal_id and summary. If a human decision is essential, use action=ask with goal_id and summary to pause."
    );
    let schema = &mut spec["inputSchema"];
    schema["required"] = json!([]);
    let fields = &mut schema["properties"];
    fields["action"] = json!({"type":"string", "enum":["plan","save_workflow","status","ask","integrate","deliver","present","checkpoint","complete"]});
    fields["steps"] = json!({"type":"array","minItems":3,"maxItems":24,"items":{
        "type":"object","additionalProperties":false,
        "properties":{
            "id":{"type":"string","maxLength":48},
            "title":{"type":"string","maxLength":200},
            "kind":{"type":"string","enum":["work","check","review","delivery"]},
            "depends_on":{"type":"array","items":{"type":"string"}}
        },
        "required":["id","title","kind","depends_on"]
    }});
    fields["workflow_id"] = json!({"type":"string","maxLength":80,"description":"Saved project workflow ID for action=plan; its roles, review gates, checks and prompt templates start the plan. Cannot be combined with steps."});
    fields["objective"] = json!({"type":"string","maxLength":200,"description":"Optional objective text substituted for {objective} in a workflow's prompt templates during action=plan with workflow_id. One line, no secrets."});
    fields["name"] = json!({"type":"string","maxLength":80,"description":"Name of the reusable workflow for action=save_workflow; unique per project, case-insensitively."});
    fields["include_prompts"] = json!({"type":"boolean","description":"For action=save_workflow: include or generate each step's prompt template (default true)."});
    fields["goal_id"] = json!({"type":"string"});
    fields["step_id"] = json!({"type":"string"});
    fields["reason"] = json!({"type":"string","maxLength":500});
    fields["summary"] = json!({"type":"string"});
    fields["note"] = json!({"type":"string","maxLength":500,"description":"Optional plain-text note from the Chief, shown to the worker and kept on the request; up to 500 characters, one line, and no secrets."});
    fields["path"] = json!({"type":"string", "maxLength":500, "description":"Workspace-relative path of one selected final file; it must be an observed changed file of the step or inside its write scope."});
    fields["delivery"] = json!({"type":"object","additionalProperties":false,
        "properties":{"pull":{"type":"integer","minimum":1},"head":{"type":"string"},"task_id":{"type":"string","description":"Reviewed Autopilot task for merge delivery"}},
        "required":["head"]
    });
}

/// Engines need a plain top-level object. The server accepts exactly one complete pair.
pub(in crate::crew) fn enable_goal_start(spec: &mut Value) {
    spec["description"] = json!(format!(
        "For an active merge goal supply only goal_id and head to start formal read-only verification. Outside a goal, supply brief and answer_key. {}",
        start_description()
    ));
    let schema = &mut spec["inputSchema"];
    schema["required"] = json!([]);
    schema["properties"]["goal_id"] = json!({"type":"string","minLength":1});
    schema["properties"]["head"] =
        json!({"type":"string","description":"Full verified Git commit ID"});
}

pub(crate) fn tool_specs_for_thread(include_legacy_route: bool) -> Vec<Value> {
    let mut tools = Vec::new();
    if include_legacy_route {
        tools.push(route_spec());
    }
    tools.extend([
        json!({
            "name": START_TOOL,
            "description": start_description(),
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "brief": crate::crew::draft::brief_schema(),
                    "answer_key": crate::crew::draft::answer_key_schema(),
                },
                "required": ["brief", "answer_key"],
            },
        }),
        delegate_tool_spec(),
        json!({
            "name": REPORT_TOOL,
            "description": "Preview: a Crew worker's result at the end of an attempt. `summary` is required; \
                `branch`, `commit`, `claims` and `not_verified` (what no check covers) are optional. \
                The core then checks the work and tells you the reason if a check fails.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "summary": { "type": "string" },
                    "branch": { "type": "string" },
                    "commit": { "type": "string" },
                    "claims": { "type": "array" },
                    "not_verified": { "type": "array" },
                },
                "required": ["summary"],
            },
        }),
        json!({
            "name": RESUME_TOOL,
            "description": "Preview, lead only: resume a task this thread leads that is waiting for a person. The task \
                returns to `running` and its worker is told to continue with the same thread, answer key and budget. A task \
                whose worker never ran, one waiting on a check a person makes, a review lane, a merge correction, a busy worker, one past \
                its time budget and one that already ended are refused; a refusal writes nothing. The person's cancel \
                stays theirs.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "task": { "type": "string" },
                },
                "required": ["task"],
            },
        }),
        json!({
            "name": STOP_TOOL,
            "description": "Preview, lead only: stop a task this thread leads that has not ended. The task ends \
                `stopped` with the reason `lead_stopped`: its leases are released, its worker's run is asked to stop \
                and its final result is written. A task that already ended is refused, and so is one the lifecycle cannot stop \
                (`briefed`, `routed`). The person's cancel is separate and stays theirs.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "task": { "type": "string" },
                },
                "required": ["task"],
            },
        }),
    ]);
    tools.push(crate::crew::channel_runner::context_restore::restore_context_chief_tool_spec());
    tools.extend(crate::crew::leases::specs());
    tools.extend(crate::crew::bus::specs());
    tools.extend(crate::crew::review::specs());
    tools.extend(crate::crew::autopilot::merge_tool_specs());
    tools.extend(crate::crew::counterexamples::tool_specs());
    tools
}

fn start_description() -> String {
    format!(
        "Preview: start a Crew task. `brief` is the brief the worker reads; `answer_key` is what the core \
        checks, and the worker never sees it. The core routes the brief, grants the files and runs a worker. \
        Only the lead calls this. Both are drafts: leave out id, author and the other envelope fields. \
        Put a check command only in the answer key, never in the brief text (the core refuses a brief that \
        leaks it). A bad draft returns every problem at once. A valid call: {}",
        crate::crew::draft::example()
    )
}

fn route_spec() -> Value {
    json!({
        "name": ROUTE_TOOL,
        "description": "Preview: which engine a brief would be routed to and why, without starting anything. \
            `brief` is a Crew brief draft (kind, outcome, inputs, files, allowed_effects, stop_when, budget, \
            optionally needs and engine). Naming an engine in the brief assigns it; it is still checked, never swapped. \
            `role` (builder, code_review, security_review, finding_check, second_key, scout, review), `lane` \
            (with review) and `author_engine` (for the other-vendor rule) are optional.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "brief": { "type": "object" },
                "role": { "type": "string" },
                "lane": { "type": "string" },
                "author_engine": { "type": "string" },
            },
            "required": ["brief"],
        },
    })
}

pub(in crate::crew) fn invalid(message: impl Into<String>) -> CrewError {
    CrewError::new(ErrorCode::InvalidObject, message)
}

pub(super) fn token(args: &Value, key: &str) -> Result<Option<CrewToken>, CrewError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => CrewToken::new(text.clone())
            .map(Some)
            .map_err(|why| invalid(format!("{key}: {why}"))),
        Some(_) => Err(invalid(format!("{key}: must be text"))),
    }
}

/// Whole seconds, so a stamp is a plain RFC 3339 time.
pub(in crate::crew) fn stamp_now() -> Result<CrewTimestamp, CrewError> {
    let now = time::OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .map_err(|e| invalid(e.to_string()))?;
    let text = now
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|e| invalid(e.to_string()))?;
    CrewTimestamp::new(text).map_err(invalid)
}

impl Core {
    /// Runs a Crew tool for the MCP service. A refusal is the protocol's error object, so the
    /// caller reads its code. The text and whether it is an error.
    pub async fn crew_tool_text(
        self: &std::sync::Arc<Self>,
        binding: &McpBinding,
        tool: &str,
        args: &Value,
    ) -> (String, bool) {
        if let Err(error) = self.note_tool(binding, tool) {
            tracing::warn!(%error, "could not record a tool call");
        }
        let answer = match tool {
            ROUTE_TOOL => self.crew_route_tool(binding, args).await,
            START_TOOL => self.crew_start_tool(binding, args).await,
            DELEGATE_TOOL => self.crew_delegate_tool(binding, args).await,
            ACCEPT_STEP_TOOL => self.crew_accept_step_tool(binding, args),
            REPORT_TOOL => self.crew_report_tool(binding, args).await,
            RESUME_TOOL => self.crew_resume_tool(binding, args).await,
            STOP_TOOL => self.crew_stop_tool(binding, args).await,
            RESTORE_PLAN_TOOL => self.crew_restore_plan_tool(binding, args).await,
            RESTORE_CONTEXT_TOOL => self.crew_restore_context_tool(binding, args).await,
            CONTEXT_CANDIDATES_TOOL => self.crew_context_candidates_tool(binding, args).await,
            TELL_USER_TOOL => self.crew_tell_user_tool(binding, args),
            merge if crate::crew::MERGE_TOOLS.contains(&merge) => {
                self.crew_merge_tool(binding, merge, args).await
            }
            lease if crate::crew::LEASE_TOOLS.contains(&lease) => {
                self.crew_lease_tool(binding, lease, args).await
            }
            bus if crate::crew::BUS_TOOLS.contains(&bus) => {
                self.crew_bus_tool(binding, bus, args).await
            }
            review if crate::crew::REVIEW_TOOLS.contains(&review) => {
                self.crew_review_tool(binding, review, args).await
            }
            counterexample if crate::crew::counterexamples::is_tool(counterexample) => {
                self.crew_counterexample_tool(binding, counterexample, args)
                    .await
            }
            other => Err(CrewError::new(ErrorCode::UnknownTool, other)),
        };
        match answer {
            Ok(answer) => (answer.to_string(), false),
            Err(error) => (json!(error).to_string(), true),
        }
    }

    /// The tier map the router uses.
    pub(in crate::crew) fn crew_router_config(&self) -> RouterConfig {
        self.config.crew_tiers.clone().unwrap_or_default()
    }

    /// Whether the Crew tools are on. Off, `crew_route` does not exist for any caller.
    pub fn crew_enabled(&self) -> bool {
        self.config.crew_preview
    }
}

mod route;

#[cfg(test)]
mod tests {
    use orbyn_contracts::PermissionMode;

    use super::*;
    use crate::app::CoreConfig;
    use crate::governance::approvals::RunScope;

    #[tokio::test]
    async fn crew_tool_text_rejects_unknown_tool_instead_of_routing() {
        let dir = crate::testing::TempDir::new();
        let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        cfg.crew_preview = true;
        let core = std::sync::Arc::new(Core::open(cfg).unwrap());
        let binding = McpBinding {
            scope: RunScope {
                run_id: "r".into(),
                thread_id: "th".into(),
                project_id: "p".into(),
                engine: "codex".into(),
                family: "codex".into(),
                mode: PermissionMode::FullAccess,
                write_scope: None,
            },
            permission_prompt: false,
            skills: Vec::new(),
        };
        let (body, is_err) = core
            .crew_tool_text(&binding, "crew_nonexistent_tool", &json!({}))
            .await;
        assert!(is_err, "unknown tool must return error: {body}");
        let parsed: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["code"], "unknown_tool", "{parsed}");
        assert_eq!(parsed["message"], "crew_nonexistent_tool", "{parsed}");
    }
}
