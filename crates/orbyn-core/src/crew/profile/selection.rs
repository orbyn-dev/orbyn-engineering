//! Migrates the legacy six-label Crew effort selection into the versioned selection record.
//! A legacy label is migrated only when the exact provider and model advertise one unique
//! effort value for it. Otherwise the original label is retained, never remapped.

use orbyn_contracts::{
    BotEffort, CrewBotConfig, EngineModels, ModelInfo, ModelOption, ModelSelectionIdentity,
    SELECTION_RECORD_VERSION, SelectionRecord, SelectionValue,
};

use crate::agents::selection as picked;
use crate::app::Core;
use crate::crew::profile::models::is_authoritative_catalog;
use crate::error::Result;

/// The legacy six-label display value for a Crew effort.
pub fn legacy_label(effort: BotEffort) -> &'static str {
    match effort {
        BotEffort::Default => "Default",
        BotEffort::Low => "Low",
        BotEffort::Medium => "Medium",
        BotEffort::High => "High",
        BotEffort::ExtraHigh => "Extra high",
        BotEffort::Max => "Max",
    }
}

/// The wire engine id for a legacy provider label or alias (for example `Claude SDK` -> `claude`).
pub fn provider_wire_id(provider: &str) -> String {
    let lower = provider.trim().to_ascii_lowercase();
    match lower.as_str() {
        "claude sdk" => "claude",
        "deepseek harness" | "dsh" => "deepseek",
        "agy" => "antigravity",
        "gemini cli" => "gemini",
        other => other,
    }
    .to_owned()
}

/// Unambiguous legacy provider labels (and ids) for an engine.
fn provider_matches(provider: &str, engine: &str) -> bool {
    provider_wire_id(provider) == provider_wire_id(engine)
}

fn is_default_sentinel(model: &str) -> bool {
    matches!(
        model.trim().to_ascii_lowercase().as_str(),
        "" | "default" | "antigravity-default"
    )
}

/// Whether an option is a reasoning/effort control rather than a mode, tier or other option.
fn is_effort_option(option: &ModelOption) -> bool {
    let id = option.id.to_ascii_lowercase();
    let label = option.label.to_ascii_lowercase();
    id == "effort"
        || id.contains("effort")
        || id.contains("thinking")
        || id.contains("thought")
        || id.contains("reasoning")
        || label.contains("effort")
        || label.contains("thinking")
        || label.contains("thought")
        || label.contains("reasoning")
}

/// The legacy display label an advertised option id corresponds to, if any. Off and Minimal
/// have no legacy label and map to nothing; they are never invented from Default.
fn legacy_of_option_id(id: &str) -> Option<&'static str> {
    match id.trim().to_ascii_lowercase().as_str() {
        "low" => Some("Low"),
        "medium" => Some("Medium"),
        "high" => Some("High"),
        "xhigh" | "extra_high" | "extra high" | "extra-high" => Some("Extra high"),
        "max" => Some("Max"),
        _ => None,
    }
}

/// The unique exact-model effort match for a legacy label, or `None` when there is none or
/// more than one.
fn unique_effort_value(
    model: Option<&ModelInfo>,
    catalog: &EngineModels,
    legacy: &str,
) -> Option<SelectionValue> {
    let mut seen: Vec<&str> = Vec::new();
    let mut matches: Vec<SelectionValue> = Vec::new();
    let options = model
        .into_iter()
        .flat_map(|model| model.options.iter())
        .chain(catalog.options.iter())
        .filter(|option| is_effort_option(option));
    for option in options {
        for value in &option.values {
            if seen.contains(&value.id.as_str()) {
                continue;
            }
            seen.push(value.id.as_str());
            if legacy_of_option_id(&value.id) == Some(legacy) {
                matches.push(SelectionValue {
                    id: value.id.clone(),
                    label: Some(value.label.clone()),
                });
            }
        }
    }
    (matches.len() == 1).then(|| matches.remove(0))
}

/// Migrate one legacy Crew selection to the versioned record. `Default` removes an explicit
/// effort (the engine default applies). Any other label migrates only when the exact provider
/// and model advertise exactly one effort value for it; otherwise `legacy_original` keeps the
/// label and `effort` stays empty so the person replaces it before a run.
pub fn migrate_legacy_selection(
    provider: &str,
    model: &str,
    effort: BotEffort,
    catalog: &EngineModels,
) -> SelectionRecord {
    let exact_provider = provider_matches(provider, &catalog.engine);
    let model_id = model.trim();
    let exact_model = exact_provider
        .then(|| {
            if is_default_sentinel(model_id) {
                // A default model resolves to the catalog's default (or first) model, so a legacy
                // effort can migrate when that model advertises exactly one match.
                catalog
                    .models
                    .iter()
                    .find(|candidate| candidate.is_default)
                    .or_else(|| catalog.models.first())
            } else {
                catalog
                    .models
                    .iter()
                    .find(|candidate| candidate.id == model_id)
            }
        })
        .flatten();
    let mut legacy_original = None;
    let migrated = if effort == BotEffort::Default {
        None
    } else {
        let label = legacy_label(effort);
        // A default or unknown model has no model-scoped controls: only an exact model match may
        // migrate an effort (matching the version 2 rule that default + effort is not storable).
        let matched =
            exact_model.and_then(|model| unique_effort_value(Some(model), catalog, label));
        match matched {
            Some(value) => Some(value),
            None => {
                legacy_original = Some(label.to_owned());
                None
            }
        }
    };
    SelectionRecord {
        version: SELECTION_RECORD_VERSION,
        provider: if exact_provider {
            catalog.engine.clone()
        } else {
            provider.trim().to_owned()
        },
        model: model_id.to_owned(),
        effort: migrated,
        options: Default::default(),
        identity: Some(ModelSelectionIdentity {
            model: model_id.to_owned(),
            runtime_version: None,
            host: None,
            profile: None,
            connection: None,
            backend: None,
            config_generation: 0,
        }),
        legacy_original,
    }
}

/// A bot's effective selection: the versioned record resolved from its stored record and its
/// legacy fields against the engine's live catalog. `model` and `effort` are what a run should
/// send; `ambiguous` means the saved legacy effort had no unique match and no effort may be sent
/// until the person replaces it.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedBotSelection {
    pub record: SelectionRecord,
    /// Explicit model id to send; `None` means the engine default (omit or sentinel).
    pub model: Option<String>,
    /// Effort id to send; `None` means omit or the advertised default sentinel.
    pub effort: Option<String>,
    /// The legacy label could not be matched uniquely: ask for a replacement before sending.
    pub ambiguous: bool,
    /// True when the effective selection came from a stored version 2 record; false when the
    /// legacy provider/model/effort fields supplied it.
    pub from_stored: bool,
}

pub(super) fn no_catalog(engine: &str) -> EngineModels {
    EngineModels {
        engine: engine.to_owned(),
        source: "none".to_owned(),
        models: Vec::new(),
        error: None,
        checked_at: String::new(),
        fallback: false,
        options: Vec::new(),
        agents: Vec::new(),
        output_styles: Vec::new(),
        output_style: None,
        favorites: Vec::new(),
        remembered: None,
    }
}

/// True when the legacy fields still describe the same choice as the stored record. A rollback or
/// an older writer that edits only the legacy fields makes this false, so the legacy fields win.
///
/// The six legacy labels cannot name every engine value: Off, Minimal and a named variant have no
/// legacy label. A stored record whose effort is not one of those labels therefore treats a
/// legacy `Default` field (with no unmatched label) as the placeholder it wrote beside the record,
/// while a legacy edit to any of the six labels still wins. A record whose effort is one of the six
/// labels never matches a legacy `Default` edit, so resetting an effort to Default still wins.
fn legacy_agrees(
    bot: &CrewBotConfig,
    record: &SelectionRecord,
    migrated: &SelectionRecord,
) -> bool {
    if record.version < SELECTION_RECORD_VERSION
        || provider_wire_id(&record.provider) != provider_wire_id(&bot.provider)
        || record.model.trim() != bot.model.trim()
    {
        return false;
    }
    if record.effort == migrated.effort && record.legacy_original == migrated.legacy_original {
        return true;
    }
    bot.effort == BotEffort::Default
        && record.legacy_original.is_none()
        && migrated.legacy_original.is_none()
        && migrated.effort.is_none()
        && record
            .effort
            .as_ref()
            .is_none_or(|value| legacy_of_option_id(&value.id).is_none())
}

/// Resolve one Crew bot's selection. A stored version 2 record is used when the legacy
/// provider/model/effort fields still agree with it, so its opaque ids, options and identity
/// survive; if a rollback or older writer changed the legacy fields, they win and are migrated
/// again. A bot without a unique legacy effort match carries `ambiguous: true`.
pub fn resolve_bot_selection(
    bot: &CrewBotConfig,
    stored: Option<&SelectionRecord>,
    catalog: Option<&EngineModels>,
) -> ResolvedBotSelection {
    let fallback = no_catalog(&provider_wire_id(&bot.provider));
    let migrated = migrate_legacy_selection(
        &bot.provider,
        &bot.model,
        bot.effort,
        catalog.unwrap_or(&fallback),
    );
    let (record, from_stored) = match stored {
        Some(record) if legacy_agrees(bot, record, &migrated) => (record.clone(), true),
        _ => (migrated, false),
    };
    finish_selection(record, from_stored, catalog)
}

/// Resolve one Crew bot's selection with scope precedence: a project-scope record wins over a
/// global default-roster record, and both win over the bot's legacy fields. A project record keeps
/// the legacy-rollback rule (an older writer's legacy edit can win over it); a global record applies
/// to a project that has no project-scope record for the bot without comparing the project copy's
/// legacy fields, which the global save never mirrored. Only with neither record do the legacy
/// fields migrate. The selected effort is still checked against the authoritative live catalog, so
/// an unoffered global effort becomes `ambiguous` and holds instead of sending.
pub fn resolve_bot_selection_scoped(
    bot: &CrewBotConfig,
    project: Option<&SelectionRecord>,
    global: Option<&SelectionRecord>,
    catalog: Option<&EngineModels>,
) -> ResolvedBotSelection {
    if let Some(record) = project {
        return resolve_bot_selection(bot, Some(record), catalog);
    }
    if let Some(record) = global {
        return finish_selection(record.clone(), true, catalog);
    }
    resolve_bot_selection(bot, None, catalog)
}

/// Reduces one chosen record to what a run sends, keeping an unmatched or no-longer-offered effort
/// visible as `ambiguous` rather than dropping or remapping it.
fn finish_selection(
    mut record: SelectionRecord,
    from_stored: bool,
    catalog: Option<&EngineModels>,
) -> ResolvedBotSelection {
    let mut ambiguous = record.legacy_original.is_some();
    // A stored effort that the engine's own list no longer offers must not be sent or dropped
    // silently: keep the record visible and ask for a replacement.
    if from_stored
        && !ambiguous
        && let Some(effort) = record.effort.as_ref()
        && let Some(catalog) = catalog.filter(|catalog| is_authoritative_catalog(catalog))
        && !effort_offered(catalog, &record.model, &effort.id)
    {
        record.legacy_original = Some(effort.label.clone().unwrap_or_else(|| effort.id.clone()));
        ambiguous = true;
    }
    let model =
        crate::agents::selection::explicit_model(Some(record.model.as_str())).map(str::to_owned);
    let effort = if ambiguous {
        None
    } else {
        record.effort.as_ref().map(|value| value.id.clone())
    };
    ResolvedBotSelection {
        record,
        model,
        effort,
        ambiguous,
        from_stored,
    }
}

/// The selection a new Chief conversation inherits, with the same project > global > legacy
/// precedence as a bot run. Bot overrides never touch it, and `resolve_crew_bot_selection` calls
/// this for every project-scoped resolution (including the new-thread path).
pub fn new_chat_selection(
    chief: &CrewBotConfig,
    project: Option<&SelectionRecord>,
    global: Option<&SelectionRecord>,
    catalog: Option<&EngineModels>,
) -> ResolvedBotSelection {
    resolve_bot_selection_scoped(chief, project, global, catalog)
}

/// The settings subject a Crew selection belongs to: `global` for the default roster, or the
/// project's own profile.
pub fn crew_selection_subject(project_id: Option<&str>) -> String {
    project_id.map_or_else(|| "global".to_owned(), |id| format!("project:{id}"))
}

impl Core {
    /// The stored version 2 selection for one Crew bot, when it has one.
    pub fn crew_bot_selection(
        &self,
        project_id: Option<&str>,
        bot_id: &str,
    ) -> Result<Option<SelectionRecord>> {
        // A project inherits the global default-roster record for a bot until it saves its own:
        // project scope > global scope > legacy fields.
        if let Some(project_id) = project_id
            && let Some(record) = self
                .store
                .crew_bot_selection(&crew_selection_subject(Some(project_id)), bot_id)?
        {
            return Ok(Some(record));
        }
        self.store
            .crew_bot_selection(&crew_selection_subject(None), bot_id)
    }

    /// Save (or clear with `None`) one Crew bot's version 2 selection record.
    pub fn save_crew_bot_selection(
        &self,
        project_id: Option<&str>,
        bot_id: &str,
        selection: Option<&SelectionRecord>,
    ) -> Result<()> {
        self.store
            .set_crew_bot_selection(&crew_selection_subject(project_id), bot_id, selection)
    }

    /// Resolve the selection a bot runs with against the engine's live catalog. Use `model` and
    /// `effort` for the run, and hold the run when `ambiguous` is true: ask for a replacement
    /// before sending rather than dropping or remapping the saved effort.
    pub async fn resolve_crew_bot_selection(
        &self,
        project_id: Option<&str>,
        bot: &CrewBotConfig,
    ) -> Result<ResolvedBotSelection> {
        let project_record = match project_id {
            Some(project_id) => self
                .store
                .crew_bot_selection(&crew_selection_subject(Some(project_id)), &bot.id)?,
            None => None,
        };
        let global_record = self
            .store
            .crew_bot_selection(&crew_selection_subject(None), &bot.id)?;
        let engine = provider_wire_id(&bot.provider);
        let catalog = self.engines.models(&engine, false).await.ok();
        let resolved = if project_id.is_none() {
            // The global view keeps the legacy-rollback agreement rule for its own default-roster bot.
            resolve_bot_selection(bot, global_record.as_ref(), catalog.as_ref())
        } else {
            new_chat_selection(
                bot,
                project_record.as_ref(),
                global_record.as_ref(),
                catalog.as_ref(),
            )
        };
        Ok(resolved)
    }
}

/// The effort option for one model, falling back to an engine-wide option.
pub(super) fn option_for<'a>(
    model: &'a ModelInfo,
    catalog: &'a EngineModels,
    id: &str,
) -> Option<&'a ModelOption> {
    model
        .options
        .iter()
        .find(|option| option.id == id)
        .or_else(|| catalog.options.iter().find(|option| option.id == id))
}

/// Whether an authoritative catalog still offers this effort id for the record's model.
fn effort_offered(catalog: &EngineModels, model: &str, effort: &str) -> bool {
    let chosen = match picked::explicit_model(Some(model)) {
        Some(id) => match catalog.models.iter().find(|candidate| candidate.id == id) {
            Some(chosen) => chosen,
            // A stale model is reported by the run path as a model swap, not as an effort issue.
            None => return true,
        },
        None => match catalog.models.iter().find(|candidate| candidate.is_default) {
            Some(chosen) => chosen,
            None => return true,
        },
    };
    option_for(chosen, catalog, picked::EFFORT)
        .is_some_and(|option| option.values.iter().any(|value| value.id == effort))
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
