//! The Crew tools. `crew_route` is the dry run of the router. It answers which engine a brief would go to and
//! why, and starts nothing: no thread, no run, no worktree, no engine started for limits
//! (they are read from the cache only), and nothing is stored. It is
//! behind the Crew Preview flag (`CoreConfig::crew_preview`, off by default), so with the
//! flag off the tool is neither listed nor callable.

use orbyn_contracts::{
    AuthState, BotEffort, Brief, BriefAssigner, BriefKind, CrewAuthor, CrewBotConfig, CrewBotRole,
    CrewError, CrewHash, CrewId, CrewMember, CrewObject, CrewRole, CrewTimestamp, CrewToken,
    ErrorCode, RejectionWhy, RouteAssigner, RouteDecision, RouteEffort, RouteReason,
    RouteRejection, RouteRequested, RouteRole, RouteScore,
};
use serde_json::{Value, json};

use super::guard::refuse_secret;
use super::router::{RouteFailure, RouteInput, route};
use super::score::EvalHistory;
use super::stamp::Stamper;
use super::tiers::RouterConfig;
use crate::app::Core;
use crate::tools::mcp::McpBinding;

pub const ROUTE_TOOL: &str = "crew_route";
pub const START_TOOL: &str = "crew_start";
pub const DELEGATE_TOOL: &str = "crew_delegate";
pub(super) const ACCEPT_STEP_TOOL: &str = "crew_accept_step";
pub const REPORT_TOOL: &str = "crew_report";
pub const RESUME_TOOL: &str = "crew_resume";
pub const STOP_TOOL: &str = "crew_stop";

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
    ]
    .contains(&name)
        || super::LEASE_TOOLS.contains(&name)
        || super::BUS_TOOLS.contains(&name)
        || super::REVIEW_TOOLS.contains(&name)
        || super::MERGE_TOOLS.contains(&name)
}

/// The member id the lead thread has in a crew (the conformance fixtures call it `lead-01`).
pub(super) const LEAD_MEMBER: &str = "lead-01";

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
            },
            "required": ["bot", "prompt"],
        },
    })
}

/// The goal actions are visible only to an eligible Team lead. Keep the helper's original
/// bot and prompt schema separate from the lead's plan and receipt calls.
pub(super) fn enable_goal_actions(spec: &mut Value) {
    spec["description"] = json!(
        "Delegate with bot, prompt, optional owned_paths and target_repo. For a person's Crew goal request, first use action=plan with steps (work, check, review and optional delivery). Inspect with action=status. Dispatch each ready step with goal_id, step_id, reason, bot and prompt. End the turn after dispatching all ready work. Before verification use action=integrate with goal_id to merge the recorded writer commits. Request authorized delivery or verify an existing pull with action=deliver, goal_id, step_id, reason and delivery. Finish with action=complete, goal_id and summary. If a human decision is essential, use action=ask with goal_id and summary to pause."
    );
    let schema = &mut spec["inputSchema"];
    schema["required"] = json!([]);
    let fields = &mut schema["properties"];
    fields["action"] =
        json!({"type":"string", "enum":["plan","status","ask","integrate","deliver","complete"]});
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
    fields["goal_id"] = json!({"type":"string"});
    fields["step_id"] = json!({"type":"string"});
    fields["reason"] = json!({"type":"string","maxLength":500});
    fields["summary"] = json!({"type":"string"});
    fields["delivery"] = json!({"type":"object","additionalProperties":false,
        "properties":{"pull":{"type":"integer","minimum":1},"head":{"type":"string"},"task_id":{"type":"string","description":"Reviewed Autopilot task for merge delivery"}},
        "required":["head"]
    });
}

/// Engines need a plain top-level object. The server accepts exactly one complete pair.
pub(super) fn enable_goal_start(spec: &mut Value) {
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
                    "brief": super::draft::brief_schema(),
                    "answer_key": super::draft::answer_key_schema(),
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
    tools.extend(super::leases::specs());
    tools.extend(super::bus::specs());
    tools.extend(super::review::specs());
    tools.extend(super::autopilot::merge_tool_specs());
    tools
}

fn start_description() -> String {
    format!(
        "Preview: start a Crew task. `brief` is the brief the worker reads; `answer_key` is what the core \
        checks, and the worker never sees it. The core routes the brief, grants the files and runs a worker. \
        Only the lead calls this. Both are drafts: leave out id, author and the other envelope fields. \
        Put a check command only in the answer key, never in the brief text (the core refuses a brief that \
        leaks it). A bad draft returns every problem at once. A valid call: {}",
        super::draft::example()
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

pub(super) fn invalid(message: impl Into<String>) -> CrewError {
    CrewError::new(ErrorCode::InvalidObject, message)
}

fn token(args: &Value, key: &str) -> Result<Option<CrewToken>, CrewError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => CrewToken::new(text.clone())
            .map(Some)
            .map_err(|why| invalid(format!("{key}: {why}"))),
        Some(_) => Err(invalid(format!("{key}: must be text"))),
    }
}

/// Whole seconds, so a stamp is a plain RFC 3339 time.
pub(super) fn stamp_now() -> Result<CrewTimestamp, CrewError> {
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
            START_TOOL => self.crew_start_tool(binding, args).await,
            DELEGATE_TOOL => self.crew_delegate_tool(binding, args).await,
            ACCEPT_STEP_TOOL => self.crew_accept_step_tool(binding, args),
            REPORT_TOOL => self.crew_report_tool(binding, args).await,
            RESUME_TOOL => self.crew_resume_tool(binding, args).await,
            STOP_TOOL => self.crew_stop_tool(binding, args).await,
            merge if super::MERGE_TOOLS.contains(&merge) => {
                self.crew_merge_tool(binding, merge, args).await
            }
            lease if super::LEASE_TOOLS.contains(&lease) => {
                self.crew_lease_tool(binding, lease, args).await
            }
            bus if super::BUS_TOOLS.contains(&bus) => self.crew_bus_tool(binding, bus, args).await,
            review if super::REVIEW_TOOLS.contains(&review) => {
                self.crew_review_tool(binding, review, args).await
            }
            _ => self.crew_route_tool(binding, args).await,
        };
        match answer {
            Ok(answer) => (answer.to_string(), false),
            Err(error) => (json!(error).to_string(), true),
        }
    }

    /// The tier map the router uses.
    pub(super) fn crew_router_config(&self) -> RouterConfig {
        self.config.crew_tiers.clone().unwrap_or_default()
    }

    /// Whether the Crew tools are on. Off, `crew_route` does not exist for any caller.
    pub fn crew_enabled(&self) -> bool {
        self.config.crew_preview
    }

    /// The dry run. Its refusals are Crew errors (SPEC.md section 9); a brief nobody can take
    /// is not an error but an answer, with every rejection and its reason.
    pub async fn crew_route_tool(
        &self,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        if !self.crew_enabled() {
            return Err(CrewError::new(ErrorCode::UnknownTool, "crew_route"));
        }
        // The router's view is the lead's: a worker's binding cannot ask it.
        if !matches!(self.crew_caller(binding)?, super::start::Caller::Lead) {
            return Err(CrewError::new(
                ErrorCode::NotAuthorized,
                "only the lead routes a brief",
            ));
        }
        let Some(fields) = args.as_object() else {
            return Err(invalid("arguments: an object"));
        };
        if let Some(extra) = fields
            .keys()
            .find(|key| !["brief", "role", "lane", "author_engine"].contains(&key.as_str()))
        {
            return Err(invalid(format!("{extra}: not an argument of crew_route")));
        }
        let draft = fields
            .get("brief")
            .ok_or_else(|| invalid("brief: required"))?;
        let thread = self
            .store
            .thread(&binding.scope.thread_id)
            .map_err(|e| invalid(e.public_message()))?;
        let stamper = Stamper {
            crew_id: CrewId::new(thread.id.clone()).map_err(invalid)?,
            engine: CrewToken::new(binding.scope.family.clone())
                .map_err(|why| invalid(format!("engine: {why}")))?,
            member: CrewMember::new(LEAD_MEMBER).map_err(invalid)?,
            now: stamp_now()?,
        };
        let brief = stamper.brief(draft)?;
        let role: Option<RouteRole> = match fields.get("role") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                serde_json::from_value(value.clone())
                    .map_err(|_| invalid("role: not a route role"))?,
            ),
        };
        let lane = token(args, "lane")?;
        let author_engine = token(args, "author_engine")?;
        // H2, after the shape: nothing the lead sent holds a secret.
        refuse_secret(args)?;

        let machine = self
            .crew_machine(Some(&thread.project_id))
            .await
            .map_err(|e| invalid(e.public_message()))?;
        if let Some(answer) = self.route_from_ready_profile(
            &thread,
            &brief,
            role,
            lane.as_ref(),
            &stamper.now,
            &machine,
        )? {
            refuse_secret(&answer)?;
            return Ok(answer);
        }
        // The dry run reads the repository's data classes the way a start does, so it never says yes to what a start refuses.
        // A thread with no commit (a fresh `git init`, or a folder that is not a repository) has no file to read, so the dry run says
        // nothing about classes. A start there is refused: it cannot read the rules, and the checks it needs need a commit too.
        let (base, classes) = self.crew_path_classes(&thread, &brief, false).await;
        let classes = base.is_some().then_some(classes);
        // A dry run has no task, so a merge may be owed the lane: it keeps the lead tier like a real launch with no merge entry.
        let lane_keeps_lead = match &lane {
            Some(lane) => {
                self.lane_keeps_lead(
                    std::path::Path::new(&thread.cwd),
                    base.as_deref(),
                    None,
                    lane,
                )
                .await
            }
            None => false,
        };
        let input = RouteInput {
            brief: &brief,
            run_id: CrewId::new(crate::util::new_id()).map_err(invalid)?,
            created_at: stamper.now.clone(),
            role,
            lane,
            lane_keeps_lead,
            author_engine,
            lead_engine: CrewToken::new(thread.engine.clone()).ok(),
            default_engine: machine.default_engine.clone(),
            classes: classes.as_ref(),
        };
        let answer = match route(
            &input,
            &machine.views,
            &self.crew_router_config_with_mappings(&thread.project_id)?,
            &EvalHistory::default(),
        ) {
            Ok(decision) => {
                let alternatives: Vec<&orbyn_contracts::RouteScore> = decision
                    .scores
                    .iter()
                    .filter(|s| s.engine != decision.engine)
                    .collect();
                json!({
                    "dry_run": true,
                    "routed": true,
                    "decision": CrewObject::RouteDecision(decision.clone()).to_value(),
                    "alternatives": alternatives,
                    "left_out": machine.left_out,
                })
            }
            Err(RouteFailure::Invalid(error)) => return Err(error),
            Err(RouteFailure::Refused(refusal)) => json!({
                "dry_run": true,
                "routed": false,
                "refusal": {
                    "message": refusal.message,
                    "requested": refusal.requested,
                    "rejected": refusal.rejected,
                },
                "left_out": machine.left_out,
            }),
        };
        // The answer is made of this machine's engines and models; prove it holds no secret.
        refuse_secret(&answer)?;
        Ok(answer)
    }

    fn route_from_ready_profile(
        &self,
        thread: &orbyn_contracts::Thread,
        brief: &Brief,
        role: Option<RouteRole>,
        lane: Option<&CrewToken>,
        created_at: &CrewTimestamp,
        machine: &super::gather::Machine,
    ) -> Result<Option<Value>, CrewError> {
        let Some(profile) = self.ready_team_profile_for_thread(thread) else {
            return Ok(None);
        };
        let enabled_bots: Vec<&CrewBotConfig> = profile
            .roster
            .iter()
            .filter(|b| b.enabled && !b.id.eq_ignore_ascii_case("chief"))
            .collect();
        let preferred_roles = preferred_bot_roles(role, brief.kind);
        let mut role_bots: Vec<&CrewBotConfig> = Vec::new();
        for wanted in preferred_roles {
            for bot in &enabled_bots {
                if bot.role == *wanted {
                    role_bots.push(*bot);
                }
            }
        }
        if role_bots.is_empty() {
            for bot in &enabled_bots {
                if bot.role == CrewBotRole::Custom {
                    role_bots.push(*bot);
                }
            }
        }
        if role_bots.is_empty() {
            return Ok(None);
        }
        let requested = brief.engine.as_ref().map(|req| RouteRequested {
            engine: req.id.clone(),
            model: req
                .model
                .as_ref()
                .map(|m| super::filters::short(m.as_str())),
        });

        let (bot, matching_view, model_text) = if let Some(req) = brief.engine.as_ref() {
            if let Some(matched) = role_bots.iter().copied().find_map(|b| {
                if !b.provider.eq_ignore_ascii_case(req.id.as_str()) {
                    return None;
                }
                let (view, model_text) = resolve_bot_view_and_model(b, &machine.views);
                let model_matches = req
                    .model
                    .as_ref()
                    .is_none_or(|m| model_text.eq_ignore_ascii_case(m.as_str()));
                model_matches.then_some((b, view, model_text))
            }) {
                matched
            } else {
                let message = if let Some(req_model) = req.model.as_ref() {
                    format!(
                        "No enabled Project Crew bot for this role is configured on provider '{}' with model '{}'. Call `{}` with one of the configured bots instead.",
                        req.id, req_model, DELEGATE_TOOL
                    )
                } else {
                    format!(
                        "No enabled Project Crew bot for this role is configured on provider '{}'. Call `{}` with one of the configured bots instead.",
                        req.id, DELEGATE_TOOL
                    )
                };
                return Ok(Some(json!({
                    "dry_run": true,
                    "routed": false,
                    "delegate_tool": DELEGATE_TOOL,
                    "refusal": {
                        "message": message,
                        "requested": requested,
                        "rejected": [],
                    },
                    "left_out": machine.left_out,
                })));
            }
        } else {
            let Some(first) = role_bots.first().copied() else {
                return Ok(None);
            };
            let (view, model_text) = resolve_bot_view_and_model(first, &machine.views);
            (first, view, model_text)
        };

        let Some(view) = matching_view else {
            let engine = CrewToken::new(bot.provider.to_ascii_lowercase())
                .unwrap_or_else(|_| CrewToken::new("unknown").expect("fixed token"));
            let message = format!("{} isn't installed.", bot.provider);
            return Ok(Some(json!({
                "dry_run": true,
                "routed": false,
                "delegate_tool": DELEGATE_TOOL,
                "refusal": {
                    "message": message,
                    "requested": requested,
                    "rejected": [RouteRejection {
                        engine,
                        why: RejectionWhy::NotInstalled,
                        text: super::filters::short(message.clone()),
                    }],
                },
                "left_out": machine.left_out,
            })));
        };

        let unavailable = if view.turned_off {
            Some((
                RejectionWhy::Disabled,
                format!("{} is turned off in Settings.", view.name),
            ))
        } else if !view.installed {
            Some((
                RejectionWhy::NotInstalled,
                format!("{} isn't installed.", view.name),
            ))
        } else if matches!(view.auth, AuthState::LoggedOut) {
            Some((
                RejectionWhy::NotSignedIn,
                format!("{} isn't signed in.", view.name),
            ))
        } else if matches!(view.auth, AuthState::Unknown) {
            Some((
                RejectionWhy::NotSignedIn,
                format!("{}'s sign-in couldn't be confirmed.", view.name),
            ))
        } else {
            view.broken.as_deref().map(|note| {
                let cut: String = note.chars().take(300).collect();
                (
                    RejectionWhy::CompatibilityBroken,
                    format!(
                        "{}'s installed version is known to be broken: {cut}",
                        view.name
                    ),
                )
            })
        };
        if let Some((why, message)) = unavailable {
            return Ok(Some(json!({
                "dry_run": true,
                "routed": false,
                "delegate_tool": DELEGATE_TOOL,
                "refusal": {
                    "message": message,
                    "requested": requested,
                    "rejected": [RouteRejection {
                        engine: view.id.clone(),
                        why,
                        text: super::filters::short(message.clone()),
                    }],
                },
                "left_out": machine.left_out,
            })));
        }

        let resolved_role = role.unwrap_or_else(|| super::tiers::role_for_kind(brief.kind));
        let decision_engine = view.id.clone();
        let assigned_by = match brief.engine.as_ref().map(|r| r.assigned_by) {
            Some(BriefAssigner::Person) => RouteAssigner::Person,
            Some(BriefAssigner::Lead) => RouteAssigner::Lead,
            None => RouteAssigner::Router,
        };
        let mut decision = RouteDecision {
            v: 0,
            id: CrewHash::new(format!("sha256:{}", "0".repeat(64))).expect("fixed hash"),
            crew_id: brief.crew_id.clone(),
            author: CrewAuthor {
                role: CrewRole::Core,
                engine: CrewToken::new("orbyn").expect("fixed token"),
                member: None,
            },
            created_at: created_at.clone(),
            run_id: CrewId::new(crate::util::new_id()).map_err(invalid)?,
            brief: brief.id.clone(),
            engine: decision_engine.clone(),
            model: super::filters::short(model_text),
            effort: match bot.effort {
                BotEffort::Low => RouteEffort::Low,
                BotEffort::Default
                | BotEffort::Medium
                | BotEffort::High
                | BotEffort::ExtraHigh
                | BotEffort::Max => RouteEffort::Medium,
            },
            tier: super::tiers::role_tier(resolved_role, false),
            role: resolved_role,
            assigned_by,
            requested,
            reasons: vec![RouteReason {
                code: CrewToken::new("project_crew_profile").expect("fixed token"),
                text: super::filters::short(format!(
                    "Project Crew bot '{}' ({:?}) handles this role; call crew_delegate(bot=\"{}\").",
                    bot.name, bot.role, bot.id
                )),
            }],
            rejected: Vec::new(),
            scores: vec![RouteScore {
                engine: decision_engine,
                score: 1000,
                used_defaults: true,
                pass_rate: None,
            }],
            lane: if resolved_role == RouteRole::Review {
                Some(
                    lane.cloned()
                        .unwrap_or_else(|| CrewToken::new("review").expect("fixed token")),
                )
            } else {
                None
            },
        };
        decision.id = CrewObject::RouteDecision(decision.clone()).computed_id()?;
        decision.validate()?;

        Ok(Some(json!({
            "dry_run": true,
            "routed": true,
            "delegate_tool": DELEGATE_TOOL,
            "recommended_bot": {
                "bot_id": bot.id,
                "bot_name": bot.name,
                "role": bot.role,
                "provider": bot.provider,
                "model": model_text,
            },
            "note": format!(
                "This project uses configured Project Crew bots. Call `crew_delegate` with `bot: \"{}\"` directly instead of legacy `crew_route`.",
                bot.id
            ),
            "decision": CrewObject::RouteDecision(decision).to_value(),
            "alternatives": [],
            "left_out": machine.left_out,
        })))
    }
}

fn resolve_bot_view_and_model<'a>(
    bot: &'a CrewBotConfig,
    views: &'a [super::view::EngineView],
) -> (Option<&'a super::view::EngineView>, &'a str) {
    let view = views.iter().find(|view| {
        view.id.as_str().eq_ignore_ascii_case(&bot.provider)
            || view.family.eq_ignore_ascii_case(&bot.provider)
    });
    let trimmed = bot.model.trim();
    let model =
        if trimmed.is_empty() || crate::agents::selection::is_default_model_sentinel(trimmed) {
            view.and_then(|v| v.models.as_deref())
                .and_then(|models| {
                    models
                        .iter()
                        .find(|m| m.is_default)
                        .or_else(|| models.first())
                })
                .map_or("default", |m| m.id.as_str())
        } else {
            trimmed
        };
    (view, model)
}

fn preferred_bot_roles(role: Option<RouteRole>, kind: BriefKind) -> &'static [CrewBotRole] {
    match role {
        Some(
            RouteRole::CodeReview
            | RouteRole::SecurityReview
            | RouteRole::FindingCheck
            | RouteRole::Review,
        ) => &[
            CrewBotRole::Reviewer,
            CrewBotRole::Researcher,
            CrewBotRole::Architect,
            CrewBotRole::Tester,
        ],
        Some(RouteRole::SecondKey) => &[
            CrewBotRole::Reviewer,
            CrewBotRole::Architect,
            CrewBotRole::Researcher,
        ],
        Some(RouteRole::Scout) => &[
            CrewBotRole::Researcher,
            CrewBotRole::Reviewer,
            CrewBotRole::Architect,
        ],
        Some(RouteRole::Builder) => &[
            CrewBotRole::Builder,
            CrewBotRole::Designer,
            CrewBotRole::Tester,
            CrewBotRole::Architect,
            CrewBotRole::Custom,
        ],
        None => match kind {
            BriefKind::Review => &[
                CrewBotRole::Reviewer,
                CrewBotRole::Researcher,
                CrewBotRole::Architect,
                CrewBotRole::Tester,
            ],
            BriefKind::Research => &[
                CrewBotRole::Researcher,
                CrewBotRole::Reviewer,
                CrewBotRole::Architect,
            ],
            BriefKind::Plan => &[
                CrewBotRole::Architect,
                CrewBotRole::Researcher,
                CrewBotRole::Builder,
            ],
            BriefKind::Test => &[
                CrewBotRole::Tester,
                CrewBotRole::Reviewer,
                CrewBotRole::Builder,
            ],
            BriefKind::Ui => &[CrewBotRole::Designer, CrewBotRole::Builder],
            BriefKind::Implement | BriefKind::Docs => &[
                CrewBotRole::Builder,
                CrewBotRole::Architect,
                CrewBotRole::Custom,
            ],
        },
    }
}
