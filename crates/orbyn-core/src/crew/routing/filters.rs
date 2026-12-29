//! The hard filters. The first one an engine fails is the reason it is rejected, in the
//! order of docs/crew.md (Router v0, step 1): installed, signed in, compatible, able to
//! be managed and to ask for approvals when the brief writes, able to meet the brief's
//! `needs`, a model for the tier, and quota left.

use orbyn_contracts::{
    Brief, BriefEffect, CrewShortText, EngineCapabilities, EngineCrewRole, EngineTier, LeaseMode,
    ModelInfo, RejectionWhy, RouteRejection, RouteTier,
};

use crate::agents::provider_facts::{Unavailable, WriteBlock};

use crate::crew::classes::{PathClasses, engine_words};
use crate::crew::tiers::{
    RouterConfig, Unfit, acp_model_for, model_for_tier, model_named, tier_of_model,
};
use crate::crew::view::EngineView;

/// What the brief asks of an engine, read once.
pub struct Want {
    pub writes: bool,
    pub needs: Vec<String>,
    pub image: bool,
    pub tier: RouteTier,
    /// The role checks someone else's work, so the engine's model must fill a mapped tier: an engine with no mapping is a
    /// builder only, even when the role's tier is the worker tier.
    pub reviewer: bool,
    /// The engine would run a crew worker or reviewer, which is confined: one that the run start would refuse is out. An
    /// approver run is not confined, so it keeps this false.
    pub crew_worker: bool,
}

impl Want {
    pub fn of(brief: &Brief, tier: RouteTier, reviewer: bool) -> Self {
        let needs: Vec<String> = brief
            .needs
            .iter()
            .flatten()
            .map(|need| need.as_str().to_owned())
            .collect();
        Self {
            writes: brief.allowed_effects.contains(&BriefEffect::WriteLeased)
                || brief.files.iter().any(|f| f.mode == LeaseMode::Write),
            image: needs.iter().any(|need| need == "image"),
            needs,
            tier,
            reviewer,
            crew_worker: true,
        }
    }
}

/// An engine that passed every filter, with the model it would run.
#[derive(Clone, Debug)]
pub struct Admitted<'a> {
    pub view: &'a EngineView,
    pub model: String,
    pub tier: RouteTier,
}

/// Cuts a sentence to the protocol's text limit.
pub fn short(text: impl Into<String>) -> CrewShortText {
    let text: String = text.into();
    let cut: String = text.chars().take(1000).collect();
    CrewShortText::new(if cut.is_empty() { "-".to_owned() } else { cut })
        .expect("1 to 1000 characters")
}

pub fn rejection(view: &EngineView, why: RejectionWhy, text: impl Into<String>) -> RouteRejection {
    RouteRejection {
        engine: view.id.clone(),
        why,
        text: short(text),
    }
}

/// An engine whose worker run would be refused at its start is never routed to: this is the same answer the run start gives
/// (`host::confine::worker_refusal`), read once when the machine was gathered. It names the engine and the plain reason.
pub fn crew_refusal(view: &EngineView) -> Option<RouteRejection> {
    let refusal = view.crew_refusal.as_ref()?;
    Some(rejection(
        view,
        RejectionWhy::MissingCapability,
        refusal.plain(&view.name),
    ))
}

/// A need the engine itself meets, or `None` for one the router does not know.
fn engine_need(name: &str, caps: &EngineCapabilities) -> Option<bool> {
    Some(match name {
        "mcp" => caps.mcp,
        "streaming" => caps.streaming,
        "approvals" => caps.approvals,
        "resume" => caps.resume,
        "sandbox" => caps.sandbox,
        "managed" => caps.managed,
        "goal_control" => caps.goal_control,
        "decline_feedback" => caps.decline_feedback,
        _ => return None,
    })
}

fn unfit_text(
    view: &EngineView,
    tier: RouteTier,
    unfit: &Unfit,
    asked: Option<&str>,
) -> (RejectionWhy, String) {
    let name = &view.name;
    match unfit {
        Unfit::NoModels => (
            RejectionWhy::MissingCapability,
            format!("{name} lists no models on this machine."),
        ),
        Unfit::Named => (
            RejectionWhy::MissingCapability,
            format!(
                "{name} has no model named {} here.",
                asked.unwrap_or("that")
            ),
        ),
        Unfit::Input(kind) => (
            RejectionWhy::MissingCapability,
            format!("None of {name}'s models takes {kind} input."),
        ),
        Unfit::Tier(RouteTier::Lead) => (
            RejectionWhy::TierBelowLead,
            format!("{name} has no lead-tier model here, so it can't take this role."),
        ),
        Unfit::Tier(_) => (
            RejectionWhy::MissingCapability,
            format!(
                "{name} has no model for the {} tier here.",
                if tier == RouteTier::Scout {
                    "scout"
                } else {
                    "worker"
                }
            ),
        ),
    }
}

/// The data-class rule of the repository, ahead of every other filter and of scoring: an engine a matching class does not allow
/// is out, and so is every engine while the repository's `.orbyn/crew.json` cannot be trusted. `engines` are the views the
/// message names the allowed engines from.
pub fn class_screen(
    view: &EngineView,
    classes: &PathClasses,
    engines: &[EngineView],
) -> Result<(), RouteRejection> {
    let Some(block) = classes.block_of(&view.id) else {
        return Ok(());
    };
    let differ = classes
        .differs()
        .map_or_else(String::new, |words| format!(" {words}"));
    let fix = if classes.setup_problem() {
        "this is fixed"
    } else {
        "the file is fixed and committed"
    };
    let text = if classes.invalid() {
        format!(
            "Blocked by rule: {} \u{2014} {}. Every engine waits until {fix}.{differ}",
            block.rule, block.reason
        )
    } else {
        format!(
            "Blocked by rule: {} \u{2014} allowed engines: {}. {}{differ}",
            block.rule,
            engine_words(&block.allowed, engines),
            block.reason
        )
    };
    Err(rejection(view, RejectionWhy::PathClass, text))
}

/// Runs every filter in order. `named` is the model the lead or person asked for on this
/// engine, which still has to be listed and still has to meet the role's tier.
pub fn screen<'a>(
    view: &'a EngineView,
    want: &Want,
    named: Option<&str>,
    config: &RouterConfig,
) -> Result<Admitted<'a>, RouteRejection> {
    let name = &view.name;
    if view.turned_off {
        return Err(rejection(
            view,
            RejectionWhy::Disabled,
            format!("{name} is turned off in Settings."),
        ));
    }
    let facts = view.facts();
    match facts.unavailable() {
        None => {}
        Some(Unavailable::NotInstalled) => {
            return Err(rejection(
                view,
                RejectionWhy::NotInstalled,
                format!("{name} isn't installed."),
            ));
        }
        Some(Unavailable::SignedOut) => {
            return Err(rejection(
                view,
                RejectionWhy::NotSignedIn,
                format!("{name} isn't signed in."),
            ));
        }
        Some(Unavailable::SignInUnconfirmed) => {
            return Err(rejection(
                view,
                RejectionWhy::NotSignedIn,
                format!("{name}'s sign-in couldn't be confirmed."),
            ));
        }
        Some(Unavailable::Broken(message)) => {
            let note: String = message.chars().take(300).collect();
            return Err(rejection(
                view,
                RejectionWhy::CompatibilityBroken,
                format!("{name}'s installed version is known to be broken: {note}"),
            ));
        }
        Some(Unavailable::StartFailed(message) | Unavailable::Problem(message)) => {
            let note: String = message.chars().take(300).collect();
            return Err(rejection(
                view,
                RejectionWhy::CompatibilityBroken,
                format!("{name} could not start: {note}"),
            ));
        }
    }
    if want.writes {
        match facts.write_block() {
            None => {}
            Some(WriteBlock::NotManaged) => {
                return Err(rejection(
                    view,
                    RejectionWhy::NotManaged,
                    format!("{name} can't be gated by Orbyn, so it can't write."),
                ));
            }
            Some(WriteBlock::NoApprovals) => {
                return Err(rejection(
                    view,
                    RejectionWhy::NoApprovals,
                    format!("{name} can't ask for approval, so it can't write."),
                ));
            }
        }
    }
    // An engine whose writing work is not confined yet may review and never write.
    if want.writes && !want.reviewer && view.crew_role == EngineCrewRole::ReviewerOnly {
        let why = view
            .crew_role_reason
            .as_deref()
            .unwrap_or("it can't write yet");
        return Err(rejection(
            view,
            RejectionWhy::MissingCapability,
            format!("{name} is reviewer only: {}.", why.trim_end_matches('.')),
        ));
    }
    for need in want.needs.iter().filter(|need| *need != "image") {
        match engine_need(need, &view.capabilities) {
            Some(true) => {}
            Some(false) => {
                return Err(rejection(
                    view,
                    RejectionWhy::MissingCapability,
                    format!("{name} lacks {need}, which the brief needs."),
                ));
            }
            None => {
                return Err(rejection(
                    view,
                    RejectionWhy::MissingCapability,
                    format!("The brief needs {need}, which is not a capability the router knows."),
                ));
            }
        }
    }
    // Once the engine is otherwise usable, the refusal the run start would give is the one thing left to keep it out.
    if want.crew_worker
        && let Some(why) = crew_refusal(view)
    {
        return Err(why);
    }
    let models: &[ModelInfo] = view.models.as_deref().unwrap_or(&[]);
    let selected = if view.tier == EngineTier::Acp {
        acp_model_for(
            config, &view.id, view.tier, models, want.tier, named, want.image,
        )
    } else {
        match named {
            Some(asked) => model_named(models, asked, want.image),
            None => model_for_tier(config, &view.family, models, want.tier, want.image),
        }
        .map(|m| (m, tier_of_model(config, &view.family, m)))
    };
    let (model, tier) = selected.map_err(|unfit| {
        let (why, text) = unfit_text(view, want.tier, &unfit, named);
        rejection(view, why, text)
    })?;
    if want.tier == RouteTier::Lead && tier != Some(RouteTier::Lead) {
        return Err(rejection(
            view,
            RejectionWhy::TierBelowLead,
            format!(
                "{} is below the lead tier, which this role needs.",
                model.id
            ),
        ));
    }
    if want.reviewer && tier.is_none() {
        return Err(rejection(
            view,
            RejectionWhy::MissingCapability,
            format!(
                "{name} has no tier mapped for {}, so it is offered only as a builder.",
                model.id
            ),
        ));
    }
    if view.used_percent.is_some_and(|used| used >= 100) {
        return Err(rejection(
            view,
            RejectionWhy::QuotaExhausted,
            format!("{name} has no usage left in its current window."),
        ));
    }
    Ok(Admitted {
        view,
        model: model.id.clone(),
        tier: tier.unwrap_or(want.tier),
    })
}
