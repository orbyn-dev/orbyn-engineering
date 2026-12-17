//! Version 2 selection for Crew protocol starts (scheduled/background crews and person-started
//! protocol tasks).
//!
//! A protocol start has no channel bot of its own. It resolves the roster bot that would do the
//! work (the first enabled Builder writer, else any enabled writer, in the project roster, then
//! in the global default roster), then resolves that bot through the version 2 path:
//! project-scope record > global default-roster record > the bot's legacy fields. The selected
//! provider, model, effort and options are what the lead thread and the worker run with; a saved
//! value the engine no longer offers holds the start for a person instead of being silently
//! dropped or replaced. When no roster writer bot exists, the existing Crew protocol router
//! chooses the worker and the lead thread inherits the new-thread defaults (project default >
//! account default > remembered).

use std::collections::BTreeMap;

use orbyn_contracts as wire;
use orbyn_contracts::{
    BriefAssigner, CrewBotConfig, CrewBotRole, CrewShortText, CrewToken, EngineAssignment,
    ModelSelection, Thread,
};

use super::selection::provider_wire_id;
use super::{ProjectCrewStore, ResolvedBotModel, custom_models_for_engine, resolve_bot_model};
use crate::app::Core;
use crate::crew::channel_runner::{is_chief_bot, is_writer_bot_config};
use crate::crew::start::ProtocolLaunch;
use crate::error::Result;
use crate::store::NewThread;

/// `(model, effort, options)` a protocol start thread or worker inherits.
pub(crate) type ThreadSelection = (Option<String>, Option<String>, BTreeMap<String, String>);

/// The resolved v2 selection for one protocol start.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ProtocolChoice {
    /// The roster bot whose saved selection supplied the run.
    pub bot_id: String,
    pub bot_name: String,
    /// The configured engine id the worker runs on.
    pub provider: String,
    /// Explicit model id to send; `None` means the engine's own default.
    pub model: Option<String>,
    /// Effort id to send; `None` means the engine/model default.
    pub effort: Option<String>,
    /// Non-effort model options (for example a service tier).
    pub options: BTreeMap<String, String>,
}

/// What resolving the protocol roster produced.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ProtocolSelection {
    /// A roster bot's v2 selection resolved and must be used for the start.
    Selected(ProtocolChoice),
    /// A roster bot exists but its saved selection cannot be used as saved; the start waits
    /// for a person's model/effort choice and starts no worker.
    Unavailable {
        /// The configured provider the bot is for, when one exists.
        provider: Option<String>,
        reason: String,
    },
    /// No roster writer bot exists: the router chooses the worker and the lead thread inherits
    /// the new-thread defaults.
    None,
}

impl ProtocolSelection {
    pub(crate) fn choice(&self) -> Option<&ProtocolChoice> {
        match self {
            Self::Selected(choice) => Some(choice),
            _ => None,
        }
    }

    /// The engine the lead thread is created on: the selected provider when there is one, else
    /// the person's default engine.
    pub(crate) fn engine(&self) -> Option<&str> {
        match self {
            Self::Selected(choice) => Some(&choice.provider),
            Self::Unavailable {
                provider: Some(provider),
                ..
            } => Some(provider),
            _ => None,
        }
    }
}

fn eligible_writer(bot: &CrewBotConfig) -> bool {
    bot.enabled && !is_chief_bot(bot) && is_writer_bot_config(bot)
}

fn unavailable(provider: Option<String>, reason: String) -> ProtocolSelection {
    ProtocolSelection::Unavailable { provider, reason }
}

/// What a protocol start resolved before it creates its lead thread and brief.
pub(crate) struct ProtocolStart {
    /// The engine the lead thread (and the router's provider preference) runs on.
    pub engine: String,
    /// The v2 selection or its unavailability, carried into the launch.
    pub protocol: ProtocolLaunch,
    engine_assignment: Option<EngineAssignment>,
    model: Option<String>,
    effort: Option<String>,
    options: BTreeMap<String, String>,
}

impl ProtocolStart {
    /// Pins the selected provider (and token-safe model) in the brief draft.
    pub(crate) fn pin_brief(&self, draft: &mut serde_json::Value) {
        if let Some(assignment) = &self.engine_assignment {
            draft["engine"] = serde_json::json!(assignment);
        }
    }
}

impl Core {
    /// The roster bot a protocol start runs as: the first enabled Builder writer and then any
    /// enabled writer in the project roster, else the same in the global default roster.
    fn protocol_roster_bot(&self, project_id: &str) -> Result<Option<CrewBotConfig>> {
        if project_id.trim().is_empty() {
            return Ok(None);
        }
        let pick = |roster: &[CrewBotConfig]| {
            roster
                .iter()
                .filter(|bot| eligible_writer(bot))
                .find(|bot| bot.role == CrewBotRole::Builder)
                .or_else(|| roster.iter().find(|bot| eligible_writer(bot)))
                .cloned()
        };
        let project = ProjectCrewStore::new(self.store.clone()).profile(project_id)?;
        if let Some(bot) = pick(&project.roster) {
            return Ok(Some(bot));
        }
        let global = self.crew_global_settings()?;
        Ok(pick(&global.default_roster))
    }

    /// Resolve the protocol start's version 2 selection against the live machine. A saved
    /// selection that no longer resolves or is no longer offered answers `Unavailable` with a
    /// plain reason; nothing falls back to the router's model or effort.
    pub(crate) async fn resolve_protocol_selection(
        &self,
        project_id: &str,
    ) -> Result<ProtocolSelection> {
        let Some(bot) = self.protocol_roster_bot(project_id)? else {
            return Ok(ProtocolSelection::None);
        };
        let resolved = self
            .resolve_crew_bot_selection(Some(project_id), &bot)
            .await?;
        if resolved.ambiguous {
            let saved = resolved
                .record
                .legacy_original
                .as_deref()
                .unwrap_or("effort");
            return Ok(unavailable(
                None,
                format!(
                    "Choose a model for '{}' before starting this crew: saved Effort '{}' has no unique match offered by '{}'.",
                    bot.name, saved, resolved.record.provider
                ),
            ));
        }
        let wanted_provider = provider_wire_id(&resolved.record.provider);
        let statuses = self.engines.statuses(false).await?;
        let Some(status) = statuses.iter().find(|status| {
            status.id == wanted_provider || provider_wire_id(&status.id) == wanted_provider
        }) else {
            return Ok(unavailable(
                None,
                format!(
                    "'{}' is not a provider configured on this machine, so the saved selection for '{}' cannot run.",
                    resolved.record.provider.trim(),
                    bot.name
                ),
            ));
        };
        let Ok(engine_token) = CrewToken::new(status.id.clone()) else {
            return Ok(unavailable(
                None,
                format!(
                    "The engine '{}' named by the saved selection for '{}' is not a protocol engine id.",
                    status.id, bot.name
                ),
            ));
        };
        let engine = engine_token.as_str().to_owned();
        let provider = Some(engine.clone());
        let catalog = self.engines.models(&engine, false).await.ok();
        let custom = custom_models_for_engine(&self.store, &engine);
        let model = match &resolved.model {
            None => None,
            Some(raw) => match resolve_bot_model(raw, catalog.as_ref(), &custom) {
                ResolvedBotModel::Default => None,
                ResolvedBotModel::ExactId(id) | ResolvedBotModel::MatchedLabel(id) => Some(id),
                ResolvedBotModel::Unrecognized { configured } => {
                    return Ok(unavailable(
                        provider,
                        format!(
                            "NoSilentModelSwap: the saved selection for '{}' names model '{}', which provider '{}' does not offer.",
                            bot.name, configured, engine
                        ),
                    ));
                }
            },
        };
        if let Some(model) = &model
            && CrewShortText::new(model.clone()).is_err()
        {
            return Ok(unavailable(
                provider,
                format!(
                    "The saved model name for '{}' is not a selection this app can record. Choose a model again.",
                    bot.name
                ),
            ));
        }
        let effort = resolved.effort.clone();
        let options = resolved.record.options.clone();
        let wanted = ModelSelection {
            model: model.clone(),
            effort: effort.clone(),
            options: options.clone(),
        };
        if let Err(error) = self.engines.check_selection(&engine, &wanted) {
            return Ok(unavailable(
                provider,
                format!(
                    "The saved selection for '{}' cannot run on '{}': {}",
                    bot.name,
                    engine,
                    error.public_message()
                ),
            ));
        }
        Ok(ProtocolSelection::Selected(ProtocolChoice {
            bot_id: bot.id,
            bot_name: bot.name,
            provider: engine,
            model,
            effort,
            options,
        }))
    }

    /// The lead thread's selection for a protocol start: the v2 selection's fields where it
    /// supplies them, else the new-thread defaults (project default > account default >
    /// remembered) for the chosen engine. Effort and options carry only with their own model.
    pub(crate) fn protocol_thread_selection(
        &self,
        engine: &str,
        project_id: &str,
        selection: &ProtocolSelection,
    ) -> Result<ThreadSelection> {
        let defaults = self.inherited_thread_selection(engine, project_id)?;
        let Some(choice) = selection.choice() else {
            return Ok(defaults);
        };
        let same_model = choice.model == defaults.0;
        let model = choice.model.clone().or_else(|| defaults.0.clone());
        let effort = choice
            .effort
            .clone()
            .or_else(|| same_model.then(|| defaults.1.clone()).flatten());
        let options = if !choice.options.is_empty() {
            choice.options.clone()
        } else if same_model {
            defaults.2.clone()
        } else {
            BTreeMap::new()
        };
        Ok((model, effort, options))
    }

    /// The brief engine assignment for a protocol start: the selected provider pinned as the
    /// lead's choice so the router filters it, refuses an unavailable provider, and records it
    /// in the route decision. A model that is a protocol token is pinned too; any other model
    /// id is carried to the worker and reconciled on the route decision by the launch.
    pub(crate) fn protocol_brief_engine(
        &self,
        choice: &ProtocolChoice,
    ) -> Option<EngineAssignment> {
        let id = CrewToken::new(choice.provider.clone()).ok()?;
        let model = choice
            .model
            .as_deref()
            .and_then(|model| CrewToken::new(model.to_owned()).ok());
        Some(EngineAssignment {
            id,
            model,
            assigned_by: BriefAssigner::Lead,
            tag: CrewShortText::new("crew roster").ok(),
        })
    }

    /// Resolve a protocol start's v2 selection and the lead thread selection. A saved
    /// selection the machine no longer offers becomes an unavailable launch that holds the
    /// run for a person; the start never substitutes the router's model or effort.
    pub(crate) async fn prepare_protocol_start(&self, project_id: &str) -> Result<ProtocolStart> {
        let selection = self.resolve_protocol_selection(project_id).await?;
        let engine = match selection.engine() {
            Some(engine) => engine.to_owned(),
            None => self.background_lead_engine(project_id).await?,
        };
        let (model, effort, options) =
            self.protocol_thread_selection(&engine, project_id, &selection)?;
        let mut protocol = ProtocolLaunch::from(selection.clone());
        let engine_assignment = match selection.choice() {
            Some(choice) => match self.protocol_brief_engine(choice) {
                Some(assignment) => Some(assignment),
                None => {
                    protocol = ProtocolLaunch::Unavailable {
                        reason: format!(
                            "The selected provider '{}' is not a protocol engine id.",
                            choice.provider
                        ),
                    };
                    None
                }
            },
            None => None,
        };
        Ok(ProtocolStart {
            engine,
            protocol,
            engine_assignment,
            model,
            effort,
            options,
        })
    }

    /// Creates a protocol run's lead thread with the selected or inherited model, effort and
    /// options.
    pub(crate) fn create_protocol_lead_thread(
        &self,
        start: &ProtocolStart,
        project_id: &str,
        title: String,
        cwd: String,
    ) -> Result<Thread> {
        let thread = self.store.create_thread(NewThread {
            project_id: project_id.to_owned(),
            title,
            engine: start.engine.clone(),
            model: start.model.clone(),
            cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })?;
        if start.effort.is_some() || !start.options.is_empty() {
            let patch = wire::UpdateThread {
                effort: start.effort.clone(),
                options: Some(start.options.clone()).filter(|options| !options.is_empty()),
                ..wire::UpdateThread::default()
            };
            if let Err(error) = self.store.update_thread(&thread.id, &patch, "system") {
                let _ = self.store.delete_thread(&thread.id, "crew");
                return Err(error);
            }
        }
        Ok(thread)
    }
}
