//! Migrates the legacy six-label Crew effort selection into the versioned selection record.
//! A legacy label is migrated only when the exact provider and model advertise one unique
//! effort value for it. Otherwise the original label is retained, never remapped.

use orbyn_contracts::{
    BotEffort, CrewBotConfig, EngineModels, ModelInfo, ModelOption, ModelSelectionIdentity,
    SELECTION_RECORD_VERSION, SelectionRecord, SelectionValue,
};

use crate::app::Core;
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
            (!is_default_sentinel(model_id))
                .then(|| {
                    catalog
                        .models
                        .iter()
                        .find(|candidate| candidate.id == model_id)
                })
                .flatten()
        })
        .flatten();
    let mut legacy_original = None;
    let migrated = if effort == BotEffort::Default {
        None
    } else {
        let label = legacy_label(effort);
        match unique_effort_value(exact_model, catalog, label) {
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
}

fn no_catalog(engine: &str) -> EngineModels {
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
        remembered: None,
    }
}

/// True when the legacy fields still describe the same choice as the stored record. A rollback or
/// an older writer that edits only the legacy fields makes this false, so the legacy fields win.
fn legacy_agrees(
    bot: &CrewBotConfig,
    record: &SelectionRecord,
    migrated: &SelectionRecord,
) -> bool {
    record.version >= SELECTION_RECORD_VERSION
        && provider_wire_id(&record.provider) == provider_wire_id(&bot.provider)
        && record.model.trim() == bot.model.trim()
        && record.effort.as_ref().map(|value| value.id.as_str())
            == migrated.effort.as_ref().map(|value| value.id.as_str())
        && record.legacy_original == migrated.legacy_original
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
    let record = match stored {
        Some(record) if legacy_agrees(bot, record, &migrated) => record.clone(),
        _ => migrated,
    };
    let model =
        crate::agents::selection::explicit_model(Some(record.model.as_str())).map(str::to_owned);
    let effort = record.effort.as_ref().map(|value| value.id.clone());
    let ambiguous = record.legacy_original.is_some();
    ResolvedBotSelection {
        record,
        model,
        effort,
        ambiguous,
    }
}

/// The selection a new Chief conversation inherits: the Chief's saved record (or migrated legacy
/// selection). Bot overrides never touch it.
pub fn new_chat_selection(
    chief: &CrewBotConfig,
    stored: Option<&SelectionRecord>,
    catalog: Option<&EngineModels>,
) -> ResolvedBotSelection {
    resolve_bot_selection(chief, stored, catalog)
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
        self.store
            .crew_bot_selection(&crew_selection_subject(project_id), bot_id)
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
        let stored = self.crew_bot_selection(project_id, &bot.id)?;
        let engine = provider_wire_id(&bot.provider);
        let catalog = self.engines.models(&engine, false).await.ok();
        Ok(resolve_bot_selection(
            bot,
            stored.as_ref(),
            catalog.as_ref(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog(engine: &str, model: &str, values: &[(&str, &str)]) -> EngineModels {
        serde_json::from_value(json!({
            "engine": engine,
            "source": "engine",
            "models": [{
                "id": model, "label": model, "description": null, "is_default": true, "custom": false,
                "options": [{
                    "id": "effort", "label": "Effort",
                    "values": values.iter().map(|(id, label)| json!({ "id": id, "label": label, "default": false })).collect::<Vec<_>>(),
                }],
            }],
            "error": null,
            "checked_at": "2026-12-16T00:00:00Z",
        }))
        .unwrap()
    }

    #[test]
    fn a_unique_exact_model_match_migrates_to_the_engine_id() {
        let codex = catalog(
            "codex",
            "gpt-5.3-codex",
            &[
                ("low", "Low"),
                ("medium", "Medium"),
                ("high", "High"),
                ("xhigh", "Extra High"),
                ("max", "Max"),
            ],
        );
        let record =
            migrate_legacy_selection("Codex", "gpt-5.3-codex", BotEffort::ExtraHigh, &codex);
        assert_eq!(record.version, SELECTION_RECORD_VERSION);
        assert_eq!(record.provider, "codex");
        assert_eq!(record.model, "gpt-5.3-codex");
        assert_eq!(
            record.effort,
            Some(SelectionValue {
                id: "xhigh".into(),
                label: Some("Extra High".into())
            })
        );
        assert_eq!(record.legacy_original, None);
        assert_eq!(record.identity.unwrap().model, "gpt-5.3-codex");
    }

    #[test]
    fn the_migrated_value_keeps_the_opaque_id_the_model_advertised() {
        let engine = catalog(
            "codex",
            "m",
            &[("extra_high", "Extra high"), ("max", "Max")],
        );
        let record = migrate_legacy_selection("codex", "m", BotEffort::ExtraHigh, &engine);
        assert_eq!(record.effort.unwrap().id, "extra_high");
        assert_eq!(record.legacy_original, None);
    }

    #[test]
    fn an_unmatched_label_is_retained_and_never_remapped() {
        // DeepSeek offers max but the legacy label was Extra high: no xhigh -> max substitution.
        let deepseek = catalog(
            "deepseek",
            "deepseek-reasoner",
            &[
                ("off", "Off"),
                ("low", "Low"),
                ("medium", "Medium"),
                ("high", "High"),
                ("max", "Max"),
            ],
        );
        let record = migrate_legacy_selection(
            "DeepSeek",
            "deepseek-reasoner",
            BotEffort::ExtraHigh,
            &deepseek,
        );
        assert_eq!(record.effort, None);
        assert_eq!(record.legacy_original.as_deref(), Some("Extra high"));

        // A model the catalog does not list, or a provider mismatch, is not matched either.
        let unknown =
            migrate_legacy_selection("Codex", "unknown-model", BotEffort::High, &deepseek);
        assert_eq!(unknown.effort, None);
        assert_eq!(unknown.legacy_original.as_deref(), Some("High"));
        let other_provider =
            migrate_legacy_selection("Claude SDK", "deepseek-reasoner", BotEffort::Low, &deepseek);
        assert_eq!(other_provider.effort, None);
        assert_eq!(other_provider.legacy_original.as_deref(), Some("Low"));

        // Default model sentinel is not an exact model match.
        let default_model =
            migrate_legacy_selection("Codex", "default", BotEffort::High, &deepseek);
        assert_eq!(default_model.effort, None);
        assert_eq!(default_model.legacy_original.as_deref(), Some("High"));
    }

    #[test]
    fn two_matching_values_are_ambiguous_and_keep_the_original() {
        let engine = catalog(
            "codex",
            "m",
            &[("xhigh", "Extra High"), ("extra_high", "Extra high")],
        );
        let record = migrate_legacy_selection("codex", "m", BotEffort::ExtraHigh, &engine);
        assert_eq!(record.effort, None);
        assert_eq!(record.legacy_original.as_deref(), Some("Extra high"));
    }

    #[test]
    fn default_migrates_to_no_explicit_effort_even_without_a_model_match() {
        let empty = serde_json::from_value::<EngineModels>(json!({
            "engine": "codex", "source": "none", "models": [], "error": null, "checked_at": ""
        }))
        .unwrap();
        let record = migrate_legacy_selection("Codex", "default", BotEffort::Default, &empty);
        assert_eq!(record.version, SELECTION_RECORD_VERSION);
        assert_eq!(record.effort, None);
        assert_eq!(record.legacy_original, None);
    }

    #[test]
    fn off_and_minimal_are_never_invented_from_a_legacy_label() {
        let pi = catalog(
            "pi",
            "p/m",
            &[("off", "Off"), ("minimal", "Minimal"), ("low", "Low")],
        );
        // Legacy Low matches the advertised low; Default does not become Off.
        let low = migrate_legacy_selection("Pi", "p/m", BotEffort::Low, &pi);
        assert_eq!(low.effort.unwrap().id, "low");
        let default = migrate_legacy_selection("Pi", "p/m", BotEffort::Default, &pi);
        assert_eq!(default.effort, None);
        assert_eq!(default.legacy_original, None);
        // Medium has no advertised value here, so it stays an ambiguous original.
        let medium = migrate_legacy_selection("Pi", "p/m", BotEffort::Medium, &pi);
        assert_eq!(medium.effort, None);
        assert_eq!(medium.legacy_original.as_deref(), Some("Medium"));
    }

    fn bot(id: &str, provider: &str, model: &str, effort: BotEffort) -> CrewBotConfig {
        CrewBotConfig {
            id: id.into(),
            name: id.into(),
            role: Default::default(),
            face_shape: Default::default(),
            face_color: String::new(),
            provider: provider.into(),
            model: model.into(),
            effort,
            worktree_isolated: false,
            enabled: true,
        }
    }

    fn stored_record(
        provider: &str,
        model: &str,
        effort: (&str, &str),
        runtime: &str,
    ) -> SelectionRecord {
        let mut record =
            migrate_legacy_selection(provider, model, BotEffort::Default, &no_catalog(provider));
        record.effort = Some(SelectionValue {
            id: effort.0.into(),
            label: Some(effort.1.into()),
        });
        record.identity = Some(ModelSelectionIdentity {
            model: model.into(),
            runtime_version: Some(runtime.into()),
            host: Some("local".into()),
            profile: None,
            connection: None,
            backend: None,
            config_generation: 3,
        });
        record
    }

    #[test]
    fn a_stored_record_wins_when_the_legacy_fields_agree() {
        let engine = catalog("codex", "m", &[("low", "Low"), ("high", "High")]);
        let chief = bot("chief", "Codex", "m", BotEffort::High);
        let stored = stored_record("codex", "m", ("high", "High"), "0.166.0");
        let resolved = resolve_bot_selection(&chief, Some(&stored), Some(&engine));
        assert_eq!(
            resolved.record, stored,
            "opaque ids, options and identity survive when legacy agrees"
        );
        assert_eq!(resolved.model.as_deref(), Some("m"));
        assert_eq!(resolved.effort.as_deref(), Some("high"));
        assert!(!resolved.ambiguous);
    }

    #[test]
    fn a_rollback_edit_to_the_legacy_fields_wins_over_a_stale_record() {
        let engine = catalog("codex", "m", &[("low", "Low"), ("high", "High")]);
        let stored = stored_record("codex", "m", ("high", "High"), "0.166.0");
        // An older writer changed the effort only: the legacy field wins and is migrated again.
        let edited_effort = bot("build", "Codex", "m", BotEffort::Low);
        let resolved = resolve_bot_selection(&edited_effort, Some(&stored), Some(&engine));
        assert_eq!(resolved.effort.as_deref(), Some("low"));
        assert!(resolved.record.identity.unwrap().runtime_version.is_none());
        // A changed model is the same: the stored record no longer describes the bot.
        let edited_model = bot("build", "Codex", "m2", BotEffort::High);
        let m2 = catalog("codex", "m2", &[("high", "High")]);
        let resolved = resolve_bot_selection(&edited_model, Some(&stored), Some(&m2));
        assert_eq!(resolved.model.as_deref(), Some("m2"));
    }

    #[test]
    fn an_ambiguous_saved_choice_keeps_the_original_and_blocks_a_silent_send() {
        let deepseek = catalog(
            "deepseek",
            "deepseek-reasoner",
            &[("low", "Low"), ("max", "Max")],
        );
        let build = bot(
            "build",
            "DeepSeek",
            "deepseek-reasoner",
            BotEffort::ExtraHigh,
        );
        let resolved = resolve_bot_selection(&build, None, Some(&deepseek));
        assert_eq!(resolved.effort, None);
        assert!(resolved.ambiguous);
        assert_eq!(
            resolved.record.legacy_original.as_deref(),
            Some("Extra high")
        );
    }

    #[test]
    fn chief_defaults_and_bot_overrides_resolve_independently() {
        let engine = catalog("codex", "m", &[("low", "Low"), ("high", "High")]);
        let chief = bot("chief", "Codex", "m", BotEffort::High);
        let build = bot("build", "Codex", "m", BotEffort::Low);
        let chief_stored = stored_record("codex", "m", ("high", "High"), "0.166.0");
        let build_stored = stored_record("codex", "m", ("low", "Low"), "0.166.0");
        let chief_resolved = new_chat_selection(&chief, Some(&chief_stored), Some(&engine));
        assert_eq!(chief_resolved.effort.as_deref(), Some("high"));
        let build_resolved = resolve_bot_selection(&build, Some(&build_stored), Some(&engine));
        assert_eq!(build_resolved.effort.as_deref(), Some("low"));
        assert_eq!(
            new_chat_selection(&chief, Some(&chief_stored), Some(&engine)),
            chief_resolved,
            "a bot override never changes the Chief default a new chat inherits"
        );
    }

    #[test]
    fn a_default_model_bot_sends_no_explicit_model_or_effort() {
        let engine = catalog("codex", "m", &[("high", "High")]);
        let chief = bot("chief", "Codex", "default", BotEffort::Default);
        let resolved = resolve_bot_selection(&chief, None, Some(&engine));
        assert_eq!(resolved.model, None);
        assert_eq!(resolved.effort, None);
        assert!(!resolved.ambiguous);
    }

    #[test]
    fn a_selection_record_round_trips_through_the_store_and_clears_for_rollback() {
        let dir = crate::testing::TempDir::new();
        let store =
            crate::store::Store::open(&dir.path().join("orbyn.sqlite3"), "selection").unwrap();
        let record = stored_record("codex", "m", ("high", "High"), "0.166.0");
        assert_eq!(crew_selection_subject(None), "global");
        assert_eq!(crew_selection_subject(Some("p1")), "project:p1");
        assert_eq!(store.crew_bot_selection("global", "chief").unwrap(), None);
        store
            .set_crew_bot_selection("global", "chief", Some(&record))
            .unwrap();
        assert_eq!(
            store.crew_bot_selection("global", "chief").unwrap(),
            Some(record.clone())
        );
        assert_eq!(
            store.crew_bot_selection("project:p1", "chief").unwrap(),
            None,
            "a project scope is separate from the global roster"
        );
        store
            .set_crew_bot_selection("global", "chief", None)
            .unwrap();
        assert_eq!(store.crew_bot_selection("global", "chief").unwrap(), None);
    }
}
