//! Validation, legacy-field mirroring and Core accessors for the per-bot version 2 selection
//! routes. Resolution and migration live in [super::selection].

use orbyn_contracts::{
    BotEffort, BotSelectionView, CrewBotConfig, EngineModels, ModelSelectionIdentity,
    SELECTION_RECORD_VERSION, SelectionRecord,
};

use crate::agents::selection as picked;
use crate::app::Core;
use crate::crew::profile::models::is_authoritative_catalog;
use crate::crew::profile::selection::{
    ResolvedBotSelection, no_catalog, option_for, provider_wire_id,
};
use crate::error::{CoreError, Result};

fn offered_list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let items: Vec<&str> = items.into_iter().collect();
    if items.is_empty() {
        "none".to_owned()
    } else {
        items.join(", ")
    }
}

/// The legacy six-label effort that mirrors a version 2 record beside it. Off, Minimal and named
/// variants have no label and mirror as `Default`; an unmatched legacy original keeps its label.
pub(super) fn legacy_effort_for(record: &SelectionRecord) -> BotEffort {
    if let Some(label) = record.legacy_original.as_deref() {
        match label.trim().to_ascii_lowercase().as_str() {
            "low" => return BotEffort::Low,
            "medium" => return BotEffort::Medium,
            "high" => return BotEffort::High,
            "extra high" | "extra_high" | "xhigh" => return BotEffort::ExtraHigh,
            "max" => return BotEffort::Max,
            _ => {}
        }
    }
    match record
        .effort
        .as_ref()
        .map(|value| value.id.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("low") => BotEffort::Low,
        Some("medium") => BotEffort::Medium,
        Some("high") => BotEffort::High,
        Some("xhigh" | "extra_high" | "extra high" | "extra-high") => BotEffort::ExtraHigh,
        Some("max") => BotEffort::Max,
        _ => BotEffort::Default,
    }
}

/// Validates and normalizes a version 2 selection record before it is saved. The version and a
/// non-empty provider are required always; when the engine's own model list is authoritative, the
/// model, effort and options must be offered by it. Every refusal names the offered values, so a
/// caller can offer a replacement and nothing is silently downgraded.
pub(super) fn validate_selection_record(
    selection: &SelectionRecord,
    catalog: &EngineModels,
) -> Result<SelectionRecord> {
    if selection.version != SELECTION_RECORD_VERSION {
        return Err(CoreError::Invalid(format!(
            "selection.version must be {SELECTION_RECORD_VERSION}."
        )));
    }
    if selection.legacy_original.is_some() {
        return Err(CoreError::Invalid(
            "selection.legacy_original is owned by the service; omit it.".into(),
        ));
    }
    let mut record = selection.clone();
    record.provider = record.provider.trim().to_owned();
    record.model = record.model.trim().to_owned();
    if record.provider.is_empty() {
        return Err(CoreError::Invalid(
            "selection.provider must not be empty.".into(),
        ));
    }
    if let Some(effort) = record.effort.as_mut() {
        effort.id = effort.id.trim().to_owned();
        if effort.id.is_empty() {
            return Err(CoreError::Invalid(
                "selection.effort.id must not be empty.".into(),
            ));
        }
        if let Some(label) = effort.label.as_mut() {
            *label = label.trim().to_owned();
            if label.is_empty() {
                effort.label = None;
            }
        }
    }
    let trimmed_options: std::collections::BTreeMap<String, String> = record
        .options
        .iter()
        .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
        .collect();
    if trimmed_options
        .iter()
        .any(|(key, value)| key.is_empty() || value.is_empty())
    {
        return Err(CoreError::Invalid(
            "selection.options must not contain an empty key or value.".into(),
        ));
    }
    if trimmed_options.contains_key(picked::EFFORT) {
        return Err(CoreError::Invalid(
            "selection.options must not carry effort; use selection.effort.".into(),
        ));
    }
    record.options = trimmed_options;
    // Identity is server-owned: the client's runtime/host/profile/connection/backend hints are
    // never trusted to describe when the controls were read. The service records the model and
    // (in the route validation step) the live runtime version it actually checked.
    record.identity = Some(ModelSelectionIdentity {
        model: record.model.clone(),
        runtime_version: None,
        host: None,
        profile: None,
        connection: None,
        backend: None,
        config_generation: 0,
    });
    let explicit = picked::explicit_model(Some(record.model.as_str())).map(str::to_owned);
    // A default model may carry controls only when the engine's authoritative list lets the
    // service verify them against the advertised default model. Without that list, refuse rather
    // than store controls that a later migration could not match or verify.
    if explicit.is_none()
        && (record.effort.is_some() || !record.options.is_empty())
        && !is_authoritative_catalog(catalog)
    {
        return Err(CoreError::UnsupportedOption(
            "Choose an explicit model before saving an effort or option; this provider's model list is unavailable, so a default model's controls cannot be verified.".into(),
        ));
    }
    if !is_authoritative_catalog(catalog) {
        return Ok(record);
    }
    let model_name;
    let chosen = match &explicit {
        Some(id) => match catalog.models.iter().find(|candidate| candidate.id == *id) {
            Some(chosen) => {
                model_name = if chosen.label.trim().is_empty() {
                    chosen.id.clone()
                } else {
                    chosen.label.clone()
                };
                chosen
            }
            None => {
                return Err(CoreError::UnsupportedOption(format!(
                    "{id} is not in this engine's model list. Choose an offered model. It offers: {}.",
                    offered_list(catalog.models.iter().map(|model| model.id.as_str()))
                )));
            }
        },
        None => match catalog
            .models
            .iter()
            .find(|candidate| candidate.is_default)
            .or_else(|| catalog.models.first())
        {
            Some(chosen) => {
                model_name = if chosen.label.trim().is_empty() {
                    chosen.id.clone()
                } else {
                    chosen.label.clone()
                };
                chosen
            }
            None => {
                return Err(CoreError::UnsupportedOption(
                    "This engine offers no models. Choose an installed provider or refresh its model list.".into(),
                ));
            }
        },
    };
    let offered_options = || {
        offered_list(
            chosen
                .options
                .iter()
                .map(|option| option.id.as_str())
                .chain(catalog.options.iter().map(|option| option.id.as_str())),
        )
    };
    if let Some(effort) = record.effort.as_ref() {
        let Some(option) = option_for(chosen, catalog, picked::EFFORT) else {
            return Err(CoreError::UnsupportedOption(format!(
                "{model_name} has no effort setting. Offered options: {}.",
                offered_options()
            )));
        };
        if !option.values.iter().any(|value| value.id == effort.id) {
            return Err(CoreError::UnsupportedOption(format!(
                "{model_name} does not offer effort '{}'. Offered effort values: {}.",
                effort.id,
                offered_list(option.values.iter().map(|value| value.id.as_str()))
            )));
        }
    }
    for (key, value) in &record.options {
        let Some(option) = option_for(chosen, catalog, key) else {
            return Err(CoreError::UnsupportedOption(format!(
                "{model_name} has no {key} setting. Offered options: {}.",
                offered_options()
            )));
        };
        if !option.values.iter().any(|candidate| candidate.id == *value) {
            return Err(CoreError::UnsupportedOption(format!(
                "{model_name} does not offer {value} for {key}. Offered values: {}.",
                offered_list(option.values.iter().map(|candidate| candidate.id.as_str()))
            )));
        }
    }
    Ok(record)
}

/// The public selection resolution returned by the per-bot selection routes.
impl ResolvedBotSelection {
    fn wire(self) -> orbyn_contracts::ResolvedBotSelection {
        orbyn_contracts::ResolvedBotSelection {
            provider: self.record.provider.clone(),
            model: self.model,
            effort: self.effort,
            options: self.record.options.clone(),
            ambiguous: self.ambiguous,
            legacy_original: self.record.legacy_original.clone(),
            from_record: self.from_stored,
        }
    }
}

impl Core {
    /// One bot's effective selection view: the stored version 2 record (when present) and the
    /// resolution from it or the legacy fields against the live catalog.
    async fn bot_selection_view(
        &self,
        project_id: Option<&str>,
        bot: &CrewBotConfig,
    ) -> Result<BotSelectionView> {
        let record = self.crew_bot_selection(project_id, &bot.id)?;
        let resolved = self.resolve_crew_bot_selection(project_id, bot).await?;
        Ok(BotSelectionView {
            record,
            resolved: resolved.wire(),
        })
    }

    /// The global default-roster bot, or the same not-found answer for an unknown bot.
    fn crew_selection_global_bot(&self, bot_id: &str) -> Result<CrewBotConfig> {
        self.crew_global_settings()?
            .default_roster
            .into_iter()
            .find(|bot| bot.id == bot_id)
            .ok_or_else(|| CoreError::NotFound(format!("Crew bot '{bot_id}'")))
    }

    /// The checked selection record: version 2, the bot's own registered provider, and
    /// model/effort/options offered by that provider's authoritative live list when it has one.
    ///
    /// The provider is fixed by the bot's Crew profile: a selection write chooses the model,
    /// effort and options for that provider; switching providers is a profile edit that goes
    /// through profile validation and staleness checks. This keeps a Ready profile's provider
    /// from changing silently behind the profile routes.
    async fn validated_bot_selection(
        &self,
        bot: &CrewBotConfig,
        selection: SelectionRecord,
    ) -> Result<SelectionRecord> {
        let wanted = provider_wire_id(&selection.provider);
        if wanted.is_empty() {
            return Err(CoreError::Invalid(
                "selection.provider must not be empty.".into(),
            ));
        }
        if wanted != provider_wire_id(&bot.provider) {
            return Err(CoreError::UnsupportedOption(format!(
                "This bot uses '{}'; a selection cannot switch providers. Change the bot's provider in the Crew profile, then choose the model. Offered provider: {}.",
                bot.provider.trim(),
                bot.provider.trim()
            )));
        }
        let statuses = self.engines.statuses(false).await?;
        let status = statuses
            .iter()
            .find(|status| status.id == wanted || provider_wire_id(&status.id) == wanted)
            .ok_or_else(|| {
                CoreError::UnsupportedOption(format!(
                    "'{}' is not a registered provider. Offered providers: {}.",
                    selection.provider.trim(),
                    offered_list(statuses.iter().map(|status| status.id.as_str()))
                ))
            })?;
        let engine = status.id.clone();
        let runtime_version = status.version.clone();
        let catalog = self
            .engines
            .models(&engine, false)
            .await
            .unwrap_or_else(|_| no_catalog(&engine));
        let mut record = validate_selection_record(&selection, &catalog)?;
        record.provider = engine;
        if let Some(identity) = record.identity.as_mut() {
            identity.runtime_version = runtime_version;
        }
        Ok(record)
    }

    /// The legacy provider/model/effort mirrored beside a record. The provider is fixed by the
    /// bot (validated above), so only model/effort move with the selection; the bot keeps its
    /// existing provider label.
    fn mirrored_legacy_fields(
        bot: &CrewBotConfig,
        record: &SelectionRecord,
    ) -> (String, String, BotEffort) {
        debug_assert_eq!(
            provider_wire_id(&bot.provider),
            provider_wire_id(&record.provider)
        );
        (
            bot.provider.clone(),
            record.model.clone(),
            legacy_effort_for(record),
        )
    }

    /// The project's stored bot, or the same not-found answer for an unknown project or bot.
    fn crew_selection_bot(&self, project_id: &str, bot_id: &str) -> Result<CrewBotConfig> {
        self.crew_preview_only()?;
        if project_id.trim().is_empty() {
            return Err(CoreError::NotFound("project".into()));
        }
        self.store.project(project_id)?;
        let profile = self
            .store
            .project_crew_profile(project_id)?
            .ok_or_else(|| CoreError::NotFound(format!("Crew bot '{bot_id}'")))?;
        profile
            .roster
            .into_iter()
            .find(|bot| bot.id == bot_id)
            .ok_or_else(|| CoreError::NotFound(format!("Crew bot '{bot_id}'")))
    }

    /// Read one Crew bot's saved version 2 selection record and its effective resolution.
    pub async fn crew_bot_selection_view(
        &self,
        project_id: &str,
        bot_id: &str,
    ) -> Result<BotSelectionView> {
        let bot = self.crew_selection_bot(project_id, bot_id)?;
        self.bot_selection_view(Some(project_id), &bot).await
    }

    /// Read the global default-roster bot's saved version 2 selection record and its resolution.
    pub async fn crew_global_bot_selection_view(&self, bot_id: &str) -> Result<BotSelectionView> {
        let bot = self.crew_selection_global_bot(bot_id)?;
        self.bot_selection_view(None, &bot).await
    }

    /// Save one Crew bot's version 2 selection record. The record is validated against the
    /// provider's authoritative model list when it has one; the bot's legacy provider, model and
    /// effort fields are mirrored beside it so older readers and rollback still see the choice.
    pub async fn crew_save_bot_selection(
        &self,
        project_id: &str,
        bot_id: &str,
        selection: SelectionRecord,
    ) -> Result<BotSelectionView> {
        let bot = self.crew_selection_bot(project_id, bot_id)?;
        let record = self.validated_bot_selection(&bot, selection).await?;
        let (legacy_provider, legacy_model, legacy_effort) =
            Self::mirrored_legacy_fields(&bot, &record);
        // One transaction writes the selection and its legacy mirror, with audit rows for both.
        self.store.save_project_crew_selection(
            project_id,
            bot_id,
            Some(&record),
            Some((&legacy_provider, &legacy_model, legacy_effort)),
            "person",
        )?;
        let bot = self.crew_selection_bot(project_id, bot_id)?;
        self.bot_selection_view(Some(project_id), &bot).await
    }

    /// Save the global default-roster bot's version 2 selection record, mirroring the legacy
    /// provider/model/effort inside the global defaults.
    pub async fn crew_save_global_bot_selection(
        &self,
        bot_id: &str,
        selection: SelectionRecord,
    ) -> Result<BotSelectionView> {
        let bot = self.crew_selection_global_bot(bot_id)?;
        let record = self.validated_bot_selection(&bot, selection).await?;
        let (legacy_provider, legacy_model, legacy_effort) =
            Self::mirrored_legacy_fields(&bot, &record);
        // One transaction writes the record and the mirrored legacy fields inside the global
        // settings blob, serialized with other whole-settings saves.
        self.store.save_global_crew_selection(
            bot_id,
            Some(&record),
            Some((&legacy_provider, &legacy_model, legacy_effort)),
            "person",
        )?;
        let bot = self.crew_selection_global_bot(bot_id)?;
        self.bot_selection_view(None, &bot).await
    }

    /// Clear one Crew bot's version 2 selection record; its legacy fields still resolve.
    pub async fn crew_clear_bot_selection(
        &self,
        project_id: &str,
        bot_id: &str,
    ) -> Result<BotSelectionView> {
        let bot = self.crew_selection_bot(project_id, bot_id)?;
        self.store
            .save_project_crew_selection(project_id, bot_id, None, None, "person")?;
        self.bot_selection_view(Some(project_id), &bot).await
    }

    /// Clear the global default-roster bot's version 2 selection record.
    pub async fn crew_clear_global_bot_selection(&self, bot_id: &str) -> Result<BotSelectionView> {
        let bot = self.crew_selection_global_bot(bot_id)?;
        self.store
            .save_global_crew_selection(bot_id, None, None, "person")?;
        self.bot_selection_view(None, &bot).await
    }
}

#[cfg(test)]
#[path = "selection_service_tests.rs"]
mod tests;
