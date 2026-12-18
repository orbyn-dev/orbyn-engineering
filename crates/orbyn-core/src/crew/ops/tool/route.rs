use orbyn_contracts::{
    AuthState, BotEffort, Brief, BriefAssigner, BriefKind, CrewAuthor, CrewBotConfig, CrewBotRole,
    CrewError, CrewHash, CrewId, CrewMember, CrewObject, CrewRole, CrewTimestamp, CrewToken,
    ErrorCode, RejectionWhy, RouteAssigner, RouteDecision, RouteEffort, RouteReason,
    RouteRejection, RouteRequested, RouteRole, RouteScore,
};
use serde_json::{Value, json};

use super::{DELEGATE_TOOL, LEAD_MEMBER, invalid, stamp_now, token};
use crate::app::Core;
use crate::crew::guard::refuse_secret;
use crate::crew::router::{RouteFailure, RouteInput, route_via_registry};
use crate::crew::score::EvalHistory;
use crate::crew::stamp::Stamper;
use crate::tools::mcp::McpBinding;

impl Core {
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
        if !matches!(self.crew_caller(binding)?, crate::crew::start::Caller::Lead) {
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
        let answer = match route_via_registry(
            self.integration_registry(),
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
        machine: &crate::crew::gather::Machine,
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
                .map(|m| crate::crew::filters::short(m.as_str())),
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
                        text: crate::crew::filters::short(message.clone()),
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
                        text: crate::crew::filters::short(message.clone()),
                    }],
                },
                "left_out": machine.left_out,
            })));
        }

        let resolved_role = role.unwrap_or_else(|| crate::crew::tiers::role_for_kind(brief.kind));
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
            model: crate::crew::filters::short(model_text),
            effort: match bot.effort {
                BotEffort::Low => RouteEffort::Low,
                BotEffort::Default
                | BotEffort::Medium
                | BotEffort::High
                | BotEffort::ExtraHigh
                | BotEffort::Max => RouteEffort::Medium,
            },
            tier: crate::crew::tiers::role_tier(resolved_role, false),
            role: resolved_role,
            assigned_by,
            requested,
            reasons: vec![RouteReason {
                code: CrewToken::new("project_crew_profile").expect("fixed token"),
                text: crate::crew::filters::short(format!(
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
    views: &'a [crate::crew::view::EngineView],
) -> (Option<&'a crate::crew::view::EngineView>, &'a str) {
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
