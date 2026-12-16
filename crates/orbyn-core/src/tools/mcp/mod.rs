//! The per-run MCP server: hand-written JSON-RPC behind `POST /mcp/:thread_token`.
//! A token is random per run, reaches only that run's engine and dies with the run.

pub mod apps;
pub(crate) mod code;
mod flight;
pub mod tools;

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use orbyn_contracts::{ActionKind, ComputerAction, Question, QuestionOption};
use serde_json::{Value, json};

use crate::agents::driver::MCP_SERVER_NAME;
use crate::app::Core;
use crate::conversation::questions::QuestionDesk;
use crate::error::Result;
use crate::governance::approvals::{ActionAsk, ApprovalGate, RunScope, Verdict};
use crate::governance::computer::{Caller, ComputerGateway};
use crate::tools::output_reduction::reduce;
use crate::tools::skills::SkillService;
use crate::util::{random_token, sha256_hex};

const PROTOCOL_VERSION: &str = "2025-06-18";
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const QUESTION_TOOL: &str = "AskUserQuestion";
/// Tools this server provides. Each governs itself, so `approve` does not ask again.
pub(crate) const OWN_TOOL_PREFIX: &str = "mcp__orbyn_engineering__";

/// Engines give up on a tool call at about a minute, so a reply has to be sent first. `crew_review` keeps
/// inside this itself: it reads the call's own deadline (`call_deadline`), stops starting lanes in time and
/// names the lanes it started.
#[cfg(not(test))]
pub(crate) const TOOL_BUDGET: Duration = Duration::from_secs(45);

/// The budget a tool call gets in a test build. A test is not an engine: it calls the service on a machine shared with
/// other work, and nothing on the other side gives up, so the engine-facing 45 seconds would let a loaded machine decide
/// the test. Crew tools run real git and real checks and live under this cap, so a shared box could turn their work into
/// `did not finish in time`. Production keeps 45 seconds; only the test build gets its own clock.
#[cfg(test)]
pub(crate) const TOOL_BUDGET: Duration = Duration::from_secs(10 * 60);

tokio::task_local! {
    /// When the `within` timer of the running tool call fires: the same instant, so a tool that paces itself
    /// (`crew_review`) stops before the timer drops the call.
    static CALL_DEADLINE: std::time::Instant;
}

/// The deadline of the tool call running on this task, or `None` outside a budgeted call.
pub(crate) fn call_deadline() -> Option<std::time::Instant> {
    CALL_DEADLINE.try_with(|deadline| *deadline).ok()
}
/// A tool that can wait on a person gets longer, and a late answer does nothing: the
/// wait is dropped, which expires the approval. Claude's `approve` is a run's own
/// permission prompt, on the approval timeout rather than this.
#[cfg(not(test))]
const GATED_BUDGET: Duration = Duration::from_secs(240);
/// The test build gets its own clock here too: a person-based wait in a test has no person on the other side either.
#[cfg(test)]
const GATED_BUDGET: Duration = Duration::from_secs(10 * 60);
/// The production budgets are part of the contract and a test build cannot see them, so this pins them at compile time:
/// a change to 45 or 240 seconds fails the build instead of slipping through a filtered test run.
#[cfg(not(test))]
const _: () = {
    assert!(TOOL_BUDGET.as_secs() == 45);
    assert!(GATED_BUDGET.as_secs() == 240);
};
/// The largest reply a tool sends back, in bytes.
pub(super) const MAX_RESULT_BYTES: usize = 256 * 1024;
/// The largest request accepted, in bytes. A prompt can be 120,000 characters.
pub const MAX_REQUEST_BYTES: usize = 512 * 1024;

/// The token is unknown or already revoked.
#[derive(Debug)]
pub struct InvalidToken;

#[derive(Clone, Debug)]
pub struct McpBinding {
    pub scope: RunScope,
    /// `approve` is Claude's private permission callback; others never see it.
    pub permission_prompt: bool,
    pub skills: Vec<String>,
}

pub struct McpService {
    /// Keyed by digest, so a lookup reveals nothing about stored tokens.
    tokens: Mutex<HashMap<String, Arc<McpBinding>>>,
    gate: Arc<ApprovalGate>,
    questions: Arc<QuestionDesk>,
    skills: Arc<SkillService>,
    computer: Arc<ComputerGateway>,
    /// Set once the core exists, which is built after this service. Weak, since
    /// the core owns this service.
    host: OnceLock<Weak<Core>>,
}

impl McpService {
    /// Whether the Crew Preview tools exist. They are off until the flag is on, and then
    /// they are listed and callable for every run.
    fn crew_enabled(&self) -> bool {
        self.host
            .get()
            .and_then(Weak::upgrade)
            .is_some_and(|core| core.crew_enabled())
    }

    /// Whether this machine has a platform's device tools, so the agent device tools
    /// exist; without them the list hides them and a call is unknown.
    fn devices_available(&self) -> bool {
        self.host
            .get()
            .and_then(Weak::upgrade)
            .is_some_and(|core| core.devices.tools_available())
    }

    /// Whether the Code Mode tools exist for `engine`: off until `CoreConfig::code_mode`, then only for an engine whose
    /// own switch is on.
    fn code_mode_enabled(&self, engine: &str) -> bool {
        self.host
            .get()
            .and_then(Weak::upgrade)
            .is_some_and(|core| core.code_mode_on(engine))
    }

    pub fn new(
        gate: Arc<ApprovalGate>,
        questions: Arc<QuestionDesk>,
        skills: Arc<SkillService>,
        computer: Arc<ComputerGateway>,
    ) -> Self {
        Self {
            tokens: Mutex::new(HashMap::new()),
            gate,
            questions,
            skills,
            computer,
            host: OnceLock::new(),
        }
    }

    /// Connects Orbyn's own tools and Crew. Until then they refuse rather than guess.
    pub fn bind_host(&self, core: &Arc<Core>) {
        let _ = self.host.set(Arc::downgrade(core));
        core.runs.bind_crew(core);
        if core.config.crew_preview {
            core.gate
                .bind_review(Arc::new(crate::crew::GateReview(Arc::downgrade(core))));
        }
        // A Crew worker's lease is not a Preview feature of the gate: it is bound whether or not
        // Autopilot's review above was, so a write outside the lease is refused either way.
        core.gate
            .bind_lease(Arc::new(crate::crew::LeaseGuard(Arc::downgrade(core))));
    }

    pub fn register(&self, binding: McpBinding) -> Result<String> {
        let token = random_token()?;
        self.lock()
            .insert(sha256_hex(token.as_bytes()), Arc::new(binding));
        Ok(token)
    }

    /// Points an existing token at a new binding. False when the token is gone.
    pub fn rebind(&self, token: &str, binding: McpBinding) -> bool {
        match self.lock().get_mut(&sha256_hex(token.as_bytes())) {
            Some(slot) => {
                *slot = Arc::new(binding);
                true
            }
            None => false,
        }
    }

    pub fn revoke(&self, token: &str) {
        self.lock().remove(&sha256_hex(token.as_bytes()));
    }

    /// Drops a run's token when the task that holds it can no longer do so.
    pub fn revoke_run(&self, run_id: &str) {
        self.lock()
            .retain(|_, binding| binding.scope.run_id != run_id);
    }

    pub fn is_valid(&self, token: &str) -> bool {
        self.lock().contains_key(&sha256_hex(token.as_bytes()))
    }

    /// The scope a raw per-run token is bound to, or `None` for an unknown,
    /// rebound-away or revoked one. Lookup is by digest, so nothing holds the
    /// raw token here, and the token is never returned.
    pub fn scope(&self, token: &str) -> Option<RunScope> {
        self.binding(token).map(|binding| binding.scope.clone())
    }

    fn binding(&self, token: &str) -> Option<Arc<McpBinding>> {
        self.lock().get(&sha256_hex(token.as_bytes())).cloned()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<McpBinding>>> {
        self.tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Handles one message. `Ok(None)` is a notification, which has no response.
    pub async fn handle(
        &self,
        token: &str,
        message: &Value,
    ) -> Result<Option<Value>, InvalidToken> {
        let binding = self.binding(token).ok_or(InvalidToken)?;
        let Some(id) = message.get("id").filter(|id| !id.is_null()) else {
            return Ok(None);
        };
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let reply = match method {
            "initialize" => Ok(json!({
                "protocolVersion": params
                    .get("protocolVersion")
                    .cloned()
                    .unwrap_or(json!(PROTOCOL_VERSION)),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": MCP_SERVER_NAME, "version": env!("CARGO_PKG_VERSION") },
            })),
            "ping" => Ok(json!({})),
            "tools/list" => {
                let mut tools = tool_list(binding.permission_prompt, self.devices_available());
                if self.crew_enabled() {
                    if let Some(core) = self.host.get().and_then(Weak::upgrade) {
                        tools.extend(core.crew_tool_specs_for_thread(&binding.scope.thread_id));
                        tools.extend(core.crew_accept_step_spec(&binding));
                    } else {
                        tools.extend(crate::crew::tool_specs_for_thread(true));
                    }
                }
                if self.code_mode_enabled(&binding.scope.engine) {
                    tools.extend(code::specs());
                }
                Ok(json!({ "tools": tools }))
            }
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                match budget_for(name) {
                    Some(budget) => {
                        within_deadline(budget, Box::pin(self.call_tool(&binding, &params))).await
                    }
                    None => self.call_tool(&binding, &params).await,
                }
            }
            _ => Err((METHOD_NOT_FOUND, format!("Unknown method {method}."))),
        };
        Ok(Some(match reply {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, text)) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": code, "message": text },
            }),
        }))
    }

    async fn call_tool(
        &self,
        binding: &McpBinding,
        params: &Value,
    ) -> Result<Value, (i64, String)> {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or(json!({}));
        let text_arg = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_owned);
        match name {
            "approve" if binding.permission_prompt => {
                Ok(text_result(&self.approve(binding, &args).await, false))
            }
            "skill_search" => {
                let query = text_arg("query").unwrap_or_default();
                let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
                let limit = args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(crate::tools::skills_index::DISCOVERY_MAX_SUGGESTIONS as u64)
                    as usize;
                match self.skills.search_for_run(
                    &binding.scope,
                    &query,
                    offset,
                    limit,
                    &binding.skills,
                ) {
                    Ok(found) => Ok(text_result(&found.to_string(), false)),
                    Err(error) => Ok(text_result(&error.public_message(), true)),
                }
            }
            "skill_load" => {
                let Some(skill) = text_arg("name") else {
                    return Err((INVALID_PARAMS, "skill_load needs a name.".into()));
                };
                let file = text_arg("file");
                match self
                    .skills
                    .load_for_run(&binding.scope, &skill, file.as_deref(), &binding.skills)
                    .await
                {
                    Ok(served) => {
                        if let Some(core) = self.host.get().and_then(Weak::upgrade) {
                            if let Err(error) = core.record_mcp_skill_read(
                                &binding.scope.run_id,
                                &binding.scope.project_id,
                                &skill,
                                &served.delivered_digest,
                                served.truncated,
                            ) {
                                tracing::debug!(
                                    %error,
                                    skill = %skill,
                                    "could not record MCP skill read telemetry"
                                );
                            }
                        }
                        // The service already capped the delivered bytes and hashed
                        // exactly them for the receipt; capping again would deliver a
                        // different string from the one the receipt accounts for.
                        Ok(text_result_exact(&served.text, false))
                    }
                    Err(error) => Ok(text_result(&error.public_message(), true)),
                }
            }
            tool if crate::crew::is_tool(tool) && self.crew_enabled() => {
                let Some(core) = self.host.get().and_then(Weak::upgrade) else {
                    return Ok(text_result("This service is not ready.", true));
                };
                let (text, failed) = core.crew_tool_text(binding, tool, &args).await;
                Ok(text_result(&text, failed))
            }
            tool if code::is_tool(tool) && self.code_mode_enabled(&binding.scope.engine) => {
                let Some(core) = self.host.get().and_then(Weak::upgrade) else {
                    return Ok(text_result("This service is not ready.", true));
                };
                let (text, failed) = core.code_tool_text(binding, tool, &args).await;
                Ok(text_result(&text, failed))
            }
            other if crate::tools::mcp_tools::is_tool(other) => {
                let Some(core) = self.host.get().and_then(Weak::upgrade) else {
                    return Ok(text_result("This service is not ready.", true));
                };
                if let Err(error) = core.note_tool(binding, other) {
                    tracing::warn!(%error, "could not record a tool call");
                }
                match core.call_orbyn_tool(binding, other, &args).await {
                    Ok(result) => Ok(text_result(&result.to_string(), false)),
                    Err(error) => Ok(text_result(&error.public_message(), true)),
                }
            }
            other if other.starts_with("computer_") => {
                if let Some(why) = (self.host.get().and_then(Weak::upgrade))
                    .and_then(|core| core.crew_worker_refusal(binding, other, &args))
                {
                    return Ok(text_result(&why, true));
                }
                let Some(action) = computer_action(other, &args) else {
                    return Err((METHOD_NOT_FOUND, format!("Unknown tool {other}.")));
                };
                match self.computer.act(Caller::Run(&binding.scope), action).await {
                    Ok(result) => Ok(text_result(&json!(result).to_string(), false)),
                    Err(error) => Ok(text_result(&error.public_message(), true)),
                }
            }
            other => Err((METHOD_NOT_FOUND, format!("Unknown tool {other}."))),
        }
    }

    /// Answers Claude's permission prompt with the JSON the CLI parses.
    async fn approve(&self, binding: &McpBinding, args: &Value) -> String {
        let tool = args
            .get("tool_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let input = args.get("input").cloned().unwrap_or(json!({}));
        if tool == QUESTION_TOOL {
            return self.ask_question(binding, input).await;
        }
        if tool.starts_with(OWN_TOOL_PREFIX) {
            return allow_json(&input);
        }
        let ask = classify_tool(&tool, &input);
        match self.gate.request(&binding.scope, ask).await {
            Verdict::Allow | Verdict::AllowWith(_) => allow_json(&input),
            Verdict::Deny(reason) => deny_json(&reason),
        }
    }
}

impl McpService {
    /// Claude's question tool is answered through its input: the person's choices
    /// go back as `answers`, keyed by question text, in one comma-joined string.
    async fn ask_question(&self, binding: &McpBinding, mut input: Value) -> String {
        let questions = parse_questions(&input);
        if questions.is_empty() {
            return deny_json("This question has nothing to show.");
        }
        match self.questions.ask(&binding.scope.run_id, questions).await {
            Some(answers) => {
                let joined: serde_json::Map<String, Value> = answers
                    .into_iter()
                    .map(|(question, values)| (question, json!(values.join(", "))))
                    .collect();
                input["answers"] = Value::Object(joined);
                allow_json(&input)
            }
            None => deny_json("The user dismissed this question without answering."),
        }
    }
}

/// The questions of an `AskUserQuestion` input, by question text.
pub(crate) fn parse_questions(input: &Value) -> Vec<Question> {
    let text = |value: &Value, key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    input
        .get("questions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|item| Question {
            id: text(item, "question"),
            header: text(item, "header"),
            question: text(item, "question"),
            options: item
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|option| QuestionOption {
                    label: text(option, "label"),
                    description: text(option, "description"),
                })
                .collect(),
            multi_select: item.get("multiSelect").and_then(Value::as_bool) == Some(true),
            allow_other: true,
            secret: false,
        })
        .filter(|question| !question.id.is_empty())
        .collect()
}

fn allow_json(input: &Value) -> String {
    json!({ "behavior": "allow", "updatedInput": input }).to_string()
}

fn deny_json(message: &str) -> String {
    json!({ "behavior": "deny", "message": message }).to_string()
}

/// How long a tool may take. `None` is for Claude's permission prompt.
fn budget_for(name: &str) -> Option<Duration> {
    if name == "approve" {
        None
    } else if matches!(
        name,
        "orbyn_workflow_stop" | "orbyn_project_create" | "orbyn_project_delete"
    ) {
        // New project mutations and delegated stopping include the gate in 45s.
        Some(TOOL_BUDGET)
    } else if name.starts_with("computer_") || crate::tools::mcp_tools::has_effect(name) {
        Some(GATED_BUDGET)
    } else {
        Some(TOOL_BUDGET)
    }
}

/// `within`, with the call's deadline readable by the tool through `call_deadline`. The deadline is taken
/// at the instant the timer starts, so the two cannot differ.
pub(crate) async fn within_deadline(
    budget: Duration,
    call: impl Future<Output = Result<Value, (i64, String)>>,
) -> Result<Value, (i64, String)> {
    CALL_DEADLINE
        .scope(std::time::Instant::now() + budget, within(budget, call))
        .await
}

/// Runs a tool call inside its budget. Going over drops the call, and a call waiting on
/// an approval expires it as it drops.
async fn within(
    budget: Duration,
    call: impl Future<Output = Result<Value, (i64, String)>>,
) -> Result<Value, (i64, String)> {
    match tokio::time::timeout(budget, call).await {
        Ok(reply) => reply,
        Err(_) => Ok(text_result("This tool did not finish in time.", true)),
    }
}

/// Keeps a reply under the limit, on a character boundary, and says so.
pub(super) fn capped(text: &str) -> std::borrow::Cow<'_, str> {
    if text.len() <= MAX_RESULT_BYTES {
        return text.into();
    }
    let mut end = MAX_RESULT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[cut off at {MAX_RESULT_BYTES} bytes]", &text[..end]).into()
}

fn text_result(text: &str, is_error: bool) -> Value {
    if text.len() > MAX_RESULT_BYTES {
        // Where Orbyn controls tool output, shorten a long diagnostic before broader
        // compaction with a marked reduction that keeps the beginning, end and error
        // markers. Replaying the same output produces the same reduction.
        let reduced = reduce(text, MAX_RESULT_BYTES, None);
        return text_result_exact(&reduced.text, is_error);
    }
    text_result_exact(text, is_error)
}

/// A result whose text is already the exact delivered string (for example a skill
/// response the service capped and receipted itself). Never caps a second time.
fn text_result_exact(text: &str, is_error: bool) -> Value {
    let mut result = json!({ "content": [{ "type": "text", "text": text }] });
    if is_error {
        result["isError"] = json!(true);
    }
    result
}

fn string_list(input: &Value, key: &str) -> Option<String> {
    let items = input.get(key).and_then(Value::as_array)?;
    if items.is_empty() {
        return None;
    }
    let strings = items
        .iter()
        .map(Value::as_str)
        .collect::<Option<Vec<&str>>>()?;
    Some(strings.join("\n"))
}

fn command_target(tool: &str, input: &Value) -> String {
    let field = |key: &str| input.get(key).and_then(Value::as_str).map(str::to_owned);
    field("command")
        .or_else(|| {
            input
                .pointer("/metadata/command")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .or_else(|| field("resource"))
        .or_else(|| string_list(input, "resources"))
        .or_else(|| string_list(input, "patterns"))
        .unwrap_or_else(|| tool.to_owned())
}

/// Maps a Claude or OpenCode tool call to the action policy reasons about.
pub fn classify_tool(tool: &str, input: &Value) -> ActionAsk {
    let field = |key: &str| input.get(key).and_then(Value::as_str).map(str::to_owned);
    let (kind, target) = match tool {
        "Bash" | "bash" | "shell" | "Shell" => (ActionKind::Command, command_target(tool, input)),
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" | "write" | "edit" => (
            ActionKind::FileChange,
            field("file_path")
                .or_else(|| field("notebook_path"))
                .or_else(|| field("path"))
                .or_else(|| field("resource"))
                .unwrap_or_else(|| tool.to_owned()),
        ),
        "WebFetch" | "webfetch" => (
            ActionKind::Network,
            field("url")
                .or_else(|| field("resource"))
                .unwrap_or_else(|| tool.to_owned()),
        ),
        "WebSearch" | "websearch" => (
            ActionKind::Network,
            field("query")
                .or_else(|| field("resource"))
                .unwrap_or_else(|| tool.to_owned()),
        ),
        _ => (ActionKind::Tool, tool.to_owned()),
    };
    let summary = match kind {
        ActionKind::Command => format!("Run {target}"),
        ActionKind::FileChange => format!("Change {target}"),
        ActionKind::Network => format!("Reach {target}"),
        _ => format!("Use {target}"),
    };
    ActionAsk {
        kind,
        target,
        summary,
        detail: json!({ "tool": tool, "input": input }),
        paths: Vec::new(),
    }
}

fn computer_action(tool: &str, args: &Value) -> Option<ComputerAction> {
    let field = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let (action, target) = match tool {
        "computer_browser_navigate" => ("browser.navigate".to_owned(), field("url")),
        "computer_browser_text" => ("browser.text".to_owned(), String::new()),
        "computer_browser_screenshot" => ("browser.screenshot".to_owned(), String::new()),
        "computer_browser_click" => ("browser.click".to_owned(), field("selector")),
        "computer_desktop" => (format!("desktop.{}", field("command")), field("target")),
        _ => return None,
    };
    Some(ComputerAction {
        action,
        target,
        args: args.get("args").cloned().unwrap_or(Value::Null),
    })
}

fn tool_list(permission_prompt: bool, devices_available: bool) -> Vec<Value> {
    let object = |properties: Value, required: Value| json!({ "type": "object", "properties": properties, "required": required });
    let mut tools: Vec<Value> = crate::tools::mcp_tools::tool_specs(devices_available).collect();
    tools.extend([
        json!({
            "name": "skill_search",
            "description": "Search this project's Orbyn engineering skills by keyword. Returns up to 8 ranked optional suggestions within a 1,000-token budget for the rendered catalog, with source, path and digests; pass offset (next_offset) to see more. Every eligible entry stays searchable. Load one with skill_load.",
            "inputSchema": object(
                json!({
                    "query": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0, "description": "Skip this many ranked matches; use next_offset from the previous page." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 8, "description": "Suggestions per page, at most 8; the token budget may return fewer." },
                }),
                json!(["query"]),
            ),
        }),
        json!({
            "name": "skill_load",
            "description": "Read a skill's SKILL.md, or a file it references, from this attempt's pinned revision. A result over the MCP result limit is shortened and clearly marked partial; never treat a partial response as the full file.",
            "inputSchema": object(
                json!({ "name": { "type": "string" }, "file": { "type": "string" } }),
                json!(["name"]),
            ),
        }),
        json!({
            "name": "computer_browser_navigate",
            "description": "Open a URL in the governed browser. Requires approval by policy.",
            "inputSchema": object(json!({ "url": { "type": "string" } }), json!(["url"])),
        }),
        json!({
            "name": "computer_browser_text",
            "description": "Read the current page's text. Requires approval by policy.",
            "inputSchema": object(json!({}), json!([])),
        }),
        json!({
            "name": "computer_browser_screenshot",
            "description": "Capture the current page. Requires approval by policy.",
            "inputSchema": object(json!({}), json!([])),
        }),
        json!({
            "name": "computer_browser_click",
            "description": "Click a CSS selector on the current page. Requires approval by policy.",
            "inputSchema": object(json!({ "selector": { "type": "string" } }), json!(["selector"])),
        }),
        json!({
            "name": "computer_desktop",
            "description": "Run one agent-desktop command. Requires approval by policy.",
            "inputSchema": object(
                json!({
                    "command": { "type": "string" },
                    "target": { "type": "string" },
                    "args": { "type": "array", "items": { "type": "string" } },
                }),
                json!(["command"]),
            ),
        }),
    ]);
    if permission_prompt {
        tools.insert(
            0,
            json!({
                "name": "approve",
                "description": "Ask Orbyn whether a tool use is allowed.",
                "inputSchema": object(
                    json!({
                        "tool_name": { "type": "string" },
                        "input": { "type": "object" },
                        "tool_use_id": { "type": "string" },
                    }),
                    json!(["tool_name", "input"]),
                ),
            }),
        );
    }
    tools
}

#[cfg(test)]
mod schema_tests;
#[cfg(test)]
mod scope_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_tool_over_its_budget_answers_rather_than_hanging() {
        let reply = within(Duration::from_millis(5), std::future::pending()).await;
        let reply = reply.unwrap();
        assert_eq!(reply["isError"], true);
    }

    /// The test build's budgets are its own: a test calls the service directly and shares the machine, so the
    /// engine-facing 45 seconds must never be what ends its tool call. Production keeps 45 and 240.
    #[test]
    fn the_test_build_gives_every_call_its_own_clock() {
        assert!(
            TOOL_BUDGET >= Duration::from_secs(10 * 60),
            "{TOOL_BUDGET:?}"
        );
        assert!(
            GATED_BUDGET >= Duration::from_secs(10 * 60),
            "{GATED_BUDGET:?}"
        );
    }

    #[test]
    fn only_the_permission_prompt_has_no_budget() {
        assert_eq!(budget_for("approve"), None);
        assert_eq!(budget_for("skill_search"), Some(TOOL_BUDGET));
        assert_eq!(budget_for("orbyn_thread_list"), Some(TOOL_BUDGET));
        assert_eq!(budget_for("orbyn_workflow_stop"), Some(TOOL_BUDGET));
        assert_eq!(budget_for("orbyn_project_create"), Some(TOOL_BUDGET));
        assert_eq!(budget_for("orbyn_project_delete"), Some(TOOL_BUDGET));
        assert_eq!(budget_for("orbyn_thread_send"), Some(GATED_BUDGET));
        assert_eq!(budget_for("computer_click"), Some(GATED_BUDGET));
    }

    #[test]
    fn a_long_reply_is_reduced_on_a_character_boundary_with_a_marked_digest() {
        let text = "é".repeat(MAX_RESULT_BYTES);
        let result = text_result(&text, false);
        let shown = result["content"][0]["text"].as_str().unwrap();
        assert!(shown.len() <= MAX_RESULT_BYTES, "{}", shown.len());
        assert!(shown.starts_with(crate::tools::output_reduction::REDUCED_PREFIX));
        assert!(shown.contains("original unavailable (not retained)"));
        assert!(shown.contains(&crate::util::sha256_hex(text.as_bytes())));
        assert!(shown.ends_with("same reduction]\n"));
        assert!(!shown.contains('\u{FFFD}'));
        assert_eq!(text_result("short", false)["content"][0]["text"], "short");
    }

    #[test]
    fn claude_tools_map_to_policy_actions() {
        let bash = classify_tool("Bash", &json!({ "command": "ls -la" }));
        assert_eq!(bash.kind, ActionKind::Command);
        assert_eq!(bash.target, "ls -la");
        let edit = classify_tool("Edit", &json!({ "file_path": "/a/b.rs" }));
        assert_eq!(edit.kind, ActionKind::FileChange);
        assert_eq!(edit.target, "/a/b.rs");
        let fetch = classify_tool("WebFetch", &json!({ "url": "https://x.test" }));
        assert_eq!(fetch.kind, ActionKind::Network);
        assert_eq!(classify_tool("Mystery", &json!({})).kind, ActionKind::Tool);
    }

    #[test]
    fn lowercase_and_opencode_shell_tools_classify_command_targets() {
        let bash = classify_tool("bash", &json!({ "command": "git status" }));
        assert_eq!(bash.kind, ActionKind::Command);
        assert_eq!(bash.target, "git status");

        let metadata = classify_tool("shell", &json!({ "metadata": { "command": "pwd" } }));
        assert_eq!(metadata.kind, ActionKind::Command);
        assert_eq!(metadata.target, "pwd");

        let resource = classify_tool("bash", &json!({ "resource": "ls -la" }));
        assert_eq!(resource.kind, ActionKind::Command);
        assert_eq!(resource.target, "ls -la");

        let single_resources = classify_tool(
            "shell",
            &json!({ "resources": ["pwd && ls -la && git status --short --branch | head -50"] }),
        );
        assert_eq!(single_resources.kind, ActionKind::Command);
        assert_eq!(
            single_resources.target,
            "pwd && ls -la && git status --short --branch | head -50"
        );

        let multi_resources = classify_tool("shell", &json!({ "resources": ["ls", "rm -rf ."] }));
        assert_eq!(multi_resources.kind, ActionKind::Command);
        assert_eq!(multi_resources.target, "ls\nrm -rf .");

        let patterns = classify_tool("bash", &json!({ "patterns": ["pwd", "ls"] }));
        assert_eq!(patterns.kind, ActionKind::Command);
        assert_eq!(patterns.target, "pwd\nls");

        let lowercase_write = classify_tool("write", &json!({ "path": "src/main.rs" }));
        assert_eq!(lowercase_write.kind, ActionKind::FileChange);
        assert_eq!(lowercase_write.target, "src/main.rs");

        let lowercase_read = classify_tool("read", &json!({ "file_path": "README.md" }));
        assert_eq!(lowercase_read.kind, ActionKind::Tool);
        assert_eq!(lowercase_read.target, "read");
    }

    #[test]
    fn approve_is_listed_only_for_the_permission_prompt() {
        let names = |tools: Vec<Value>| -> Vec<String> {
            tools
                .iter()
                .map(|tool| tool["name"].as_str().unwrap().to_owned())
                .collect()
        };
        assert!(names(tool_list(true, false)).contains(&"approve".to_owned()));
        assert!(!names(tool_list(false, false)).contains(&"approve".to_owned()));
    }

    #[test]
    fn computer_tools_become_gateway_actions() {
        let action = computer_action(
            "computer_desktop",
            &json!({ "command": "click", "target": "@s1:e2" }),
        )
        .unwrap();
        assert_eq!(action.action, "desktop.click");
        assert_eq!(action.target, "@s1:e2");
        assert!(computer_action("computer_unknown", &json!({})).is_none());
    }

    #[tokio::test]
    async fn mcp_tools_list_hides_legacy_crew_tools_on_channel_bots_and_hides_delegate_at_depth_one()
     {
        use crate::CoreConfig;
        use crate::crew::channel_runner::ActiveChannelBotRun;
        use crate::store::NewProject;
        use crate::testing::TempDir;
        use orbyn_contracts::{CrewBotRole, DelegationOrigin, PermissionMode};

        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        let core = Arc::new(Core::open(config).unwrap());
        core.mcp.bind_host(&core);
        let project = core
            .store
            .add_project(NewProject {
                path: "/project",
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();

        {
            let mut reg = core
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child.insert(
                "bot-depth-0".to_owned(),
                ActiveChannelBotRun {
                    parent_thread_id: "parent-1".to_owned(),
                    project_id: project.id.clone(),
                    bot_id: "build".to_owned(),
                    bot_name: "Builder".to_owned(),
                    role: CrewBotRole::Builder,
                    worktree_isolated: false,
                    task_id: "task-0".to_owned(),
                    depth: 0,
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: Some("run-p".to_owned()),
                    caller_thread_id: None,
                    worktree: None,
                    owned_paths: Vec::new(),
                    engine: "claude".to_owned(),
                    reports_subagents: true,
                    native_subagents: Default::default(),
                    waiting_approval: false,
                    turn_budget: 20,
                    turns_used: 0,
                    step_count: 0,
                    turn_budget_hit: false,
                },
            );
            reg.active_by_child.insert(
                "bot-depth-1".to_owned(),
                ActiveChannelBotRun {
                    parent_thread_id: "parent-1".to_owned(),
                    project_id: project.id.clone(),
                    bot_id: "research".to_owned(),
                    bot_name: "Researcher".to_owned(),
                    role: CrewBotRole::Researcher,
                    worktree_isolated: false,
                    task_id: "task-1".to_owned(),
                    depth: 1,
                    origin: DelegationOrigin::Bot {
                        bot_id: "build".to_owned(),
                    },
                    batch_run_id: Some("run-b".to_owned()),
                    caller_thread_id: Some("bot-depth-0".to_owned()),
                    worktree: None,
                    owned_paths: Vec::new(),
                    engine: "claude".to_owned(),
                    reports_subagents: true,
                    native_subagents: Default::default(),
                    waiting_approval: false,
                    turn_budget: 20,
                    turns_used: 0,
                    step_count: 0,
                    turn_budget_hit: false,
                },
            );
        }

        let list_crew_tools = |thread_id: &str| {
            let core = Arc::clone(&core);
            let project_id = project.id.clone();
            let thread_id = thread_id.to_owned();
            async move {
                let token = core
                    .mcp
                    .register(McpBinding {
                        scope: RunScope {
                            run_id: "run-1".into(),
                            thread_id,
                            project_id,
                            engine: "claude".into(),
                            family: "claude".into(),
                            write_scope: None,
                            mode: PermissionMode::FullAccess,
                        },
                        permission_prompt: false,
                        skills: Vec::new(),
                    })
                    .unwrap();
                let resp = core
                    .mcp
                    .handle(
                        &token,
                        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
                    )
                    .await
                    .unwrap()
                    .unwrap();
                resp["result"]["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|t| t["name"].as_str())
                    .filter(|name| name.starts_with("crew_"))
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            }
        };

        assert_eq!(list_crew_tools("bot-depth-0").await, vec!["crew_delegate"]);
        assert!(list_crew_tools("bot-depth-1").await.is_empty());

        core.runs.shutdown().await;
    }
}
