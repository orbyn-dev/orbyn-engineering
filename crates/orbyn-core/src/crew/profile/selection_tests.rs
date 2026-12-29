use super::*;
use serde_json::json;

pub(in crate::crew::profile) fn catalog(
    engine: &str,
    model: &str,
    values: &[(&str, &str)],
) -> EngineModels {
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
    let record = migrate_legacy_selection("Codex", "gpt-5.3-codex", BotEffort::ExtraHigh, &codex);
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
    let unknown = migrate_legacy_selection("Codex", "unknown-model", BotEffort::High, &deepseek);
    assert_eq!(unknown.effort, None);
    assert_eq!(unknown.legacy_original.as_deref(), Some("High"));
    let other_provider =
        migrate_legacy_selection("Claude SDK", "deepseek-reasoner", BotEffort::Low, &deepseek);
    assert_eq!(other_provider.effort, None);
    assert_eq!(other_provider.legacy_original.as_deref(), Some("Low"));

    // Provider mismatch with default sentinel is not matched either.
    let default_model = migrate_legacy_selection("Codex", "default", BotEffort::High, &deepseek);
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
fn a_default_model_migrates_its_efforts_through_the_catalog_default_model() {
    let codex = catalog(
        "codex",
        "gpt-5.3-codex",
        &[("low", "Low"), ("high", "High")],
    );
    let record = migrate_legacy_selection("Codex", "default", BotEffort::High, &codex);
    assert_eq!(record.provider, "codex");
    assert_eq!(record.model, "default");
    assert_eq!(record.effort.unwrap().id, "high");
    assert_eq!(record.legacy_original, None);

    // A provider mismatch still cannot borrow the catalog's default model.
    let other = migrate_legacy_selection("Claude SDK", "default", BotEffort::High, &codex);
    assert_eq!(other.effort, None);
    assert_eq!(other.legacy_original.as_deref(), Some("High"));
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

pub(in crate::crew::profile) fn bot(
    id: &str,
    provider: &str,
    model: &str,
    effort: BotEffort,
) -> CrewBotConfig {
    CrewBotConfig {
        skill_profile: None,
        face_style: Default::default(),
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

pub(in crate::crew::profile) fn stored_record(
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
    let chief_resolved =
        resolve_bot_selection_scoped(&chief, Some(&chief_stored), None, Some(&engine));
    assert_eq!(chief_resolved.effort.as_deref(), Some("high"));
    let build_resolved = resolve_bot_selection(&build, Some(&build_stored), Some(&engine));
    assert_eq!(build_resolved.effort.as_deref(), Some("low"));
    assert_eq!(
        resolve_bot_selection_scoped(&chief, Some(&chief_stored), None, Some(&engine)),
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
    let store = crate::store::Store::open(&dir.path().join("orbyn.sqlite3"), "selection").unwrap();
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

#[test]
fn a_model_or_provider_change_or_a_lost_effort_invalidates_the_saved_effort() {
    // The bot moved to another model; its old saved effort is not offered there.
    let m2 = catalog("codex", "m2", &[("low", "Low"), ("high", "High")]);
    let stored = stored_record("codex", "m", ("xhigh", "Extra High"), "0.166.0");
    let moved = bot("build", "Codex", "m2", BotEffort::ExtraHigh);
    let resolved = resolve_bot_selection(&moved, Some(&stored), Some(&m2));
    assert_eq!(resolved.model.as_deref(), Some("m2"));
    assert_eq!(
        resolved.effort, None,
        "the old model's xhigh is never sent to the new model"
    );
    assert!(resolved.ambiguous);
    assert_eq!(
        resolved.record.legacy_original.as_deref(),
        Some("Extra high")
    );
    assert!(resolved.record.identity.unwrap().runtime_version.is_none());

    // The same model's refreshed list no longer offers the saved effort: no silent fallback.
    let refreshed = catalog("codex", "m", &[("low", "Low"), ("high", "High")]);
    let same = bot("build", "Codex", "m", BotEffort::ExtraHigh);
    let resolved = resolve_bot_selection(&same, Some(&stored), Some(&refreshed));
    assert_eq!(resolved.effort, None);
    assert!(resolved.ambiguous);
    assert_eq!(
        resolved.record.legacy_original.as_deref(),
        Some("Extra high")
    );

    // A provider change invalidates the old record too; the legacy choice migrates again.
    let claude = catalog("claude", "m", &[("high", "High")]);
    let other = bot("build", "Claude SDK", "m", BotEffort::High);
    let resolved = resolve_bot_selection(&other, Some(&stored), Some(&claude));
    assert_eq!(resolved.record.provider, "claude");
    assert_eq!(resolved.effort.as_deref(), Some("high"));
    assert!(resolved.record.identity.unwrap().runtime_version.is_none());
}

#[test]
fn chief_new_chat_inherits_its_saved_record_independently_and_survives_restart() {
    let dir = crate::testing::TempDir::new();
    let path = dir.path().join("orbyn.sqlite3");
    let engine = catalog("codex", "m", &[("low", "Low"), ("high", "High")]);
    let chief = bot("chief", "Codex", "m", BotEffort::High);
    let build = bot("build", "Codex", "m", BotEffort::Low);
    let chief_record = stored_record("codex", "m", ("high", "High"), "0.166.0");
    let build_record = stored_record("codex", "m", ("low", "Low"), "0.166.0");
    let project_chief = stored_record("codex", "m", ("low", "Low"), "0.170.0");
    {
        let store = crate::store::Store::open(&path, "selection-a").unwrap();
        store
            .set_crew_bot_selection("global", "chief", Some(&chief_record))
            .unwrap();
        store
            .set_crew_bot_selection("global", "build", Some(&build_record))
            .unwrap();
        store
            .set_crew_bot_selection("project:p1", "chief", Some(&project_chief))
            .unwrap();
    }
    // A restart reopens the same database: the saved records are still there.
    let store = crate::store::Store::open(&path, "selection-b").unwrap();
    let saved_chief = store.crew_bot_selection("global", "chief").unwrap();
    let saved_build = store.crew_bot_selection("global", "build").unwrap();
    let saved_project_chief = store.crew_bot_selection("project:p1", "chief").unwrap();
    assert_eq!(saved_chief.as_ref(), Some(&chief_record));
    assert_eq!(saved_build.as_ref(), Some(&build_record));
    assert_eq!(saved_project_chief.as_ref(), Some(&project_chief));

    // A new global Chief conversation inherits the Chief record, not a bot override.
    let chief_new = resolve_bot_selection_scoped(&chief, None, saved_chief.as_ref(), Some(&engine));
    assert_eq!(chief_new.effort.as_deref(), Some("high"));
    assert_eq!(chief_new.record, chief_record);
    let build_run = resolve_bot_selection(&build, saved_build.as_ref(), Some(&engine));
    assert_eq!(build_run.effort.as_deref(), Some("low"));
    assert_eq!(
        resolve_bot_selection_scoped(&chief, None, saved_chief.as_ref(), Some(&engine)),
        chief_new,
        "the bot override leaves the Chief default unchanged"
    );

    // A project Chief override belongs to that project: the project's own Chief bot carries the
    // matching legacy fields, and a global Chief stays unchanged.
    let project_chief_bot = bot("chief", "Codex", "m", BotEffort::Low);
    let project_new = resolve_bot_selection_scoped(
        &project_chief_bot,
        saved_project_chief.as_ref(),
        saved_chief.as_ref(),
        Some(&engine),
    );
    assert_eq!(project_new.effort.as_deref(), Some("low"));
    assert_eq!(
        store.crew_bot_selection("global", "chief").unwrap(),
        Some(chief_record)
    );
    assert_eq!(
        resolve_bot_selection_scoped(&chief, None, saved_chief.as_ref(), Some(&engine))
            .effort
            .as_deref(),
        Some("high")
    );
}

#[test]
fn scoped_precedence_prefers_project_then_global_then_legacy() {
    let engine = catalog("codex", "m", &[("low", "Low"), ("high", "High")]);
    let project_bot = bot("builder", "Codex", "m", BotEffort::Low);
    let mut global = stored_record("codex", "m", ("high", "High"), "0.166.0");
    global
        .options
        .insert("service_tier".into(), "priority".into());

    // Legacy fallback: neither record exists, so the project bot's fields migrate.
    let legacy = resolve_bot_selection_scoped(&project_bot, None, None, Some(&engine));
    assert_eq!(legacy.effort.as_deref(), Some("low"));
    assert!(!legacy.from_stored);

    // Global only: the global record applies even though the project copy's legacy fields differ;
    // the global save never mirrored them into this project.
    let global_resolved =
        resolve_bot_selection_scoped(&project_bot, None, Some(&global), Some(&engine));
    assert_eq!(global_resolved.model.as_deref(), Some("m"));
    assert_eq!(global_resolved.effort.as_deref(), Some("high"));
    assert_eq!(
        global_resolved
            .record
            .options
            .get("service_tier")
            .map(String::as_str),
        Some("priority")
    );
    assert!(global_resolved.from_stored);
    assert!(!global_resolved.ambiguous);

    // Project overrides global: its record wins, including its own options.
    let mut project = stored_record("codex", "m", ("low", "Low"), "1.0.0");
    project
        .options
        .insert("service_tier".into(), "standard".into());
    let project_resolved =
        resolve_bot_selection_scoped(&project_bot, Some(&project), Some(&global), Some(&engine));
    assert_eq!(project_resolved.record, project);
    assert_eq!(project_resolved.effort.as_deref(), Some("low"));
    assert!(project_resolved.from_stored);
}

#[test]
fn a_global_record_whose_effort_is_no_longer_offered_is_ambiguous() {
    let engine = catalog("codex", "m", &[("low", "Low")]);
    let project_bot = bot("builder", "Codex", "m", BotEffort::Default);
    let global = stored_record("codex", "m", ("high", "High"), "0.166.0");
    let resolved = resolve_bot_selection_scoped(&project_bot, None, Some(&global), Some(&engine));
    assert!(resolved.ambiguous);
    assert!(
        resolved.effort.is_none(),
        "an unoffered global effort is never sent"
    );
    assert!(resolved.from_stored);
    assert_eq!(resolved.record.legacy_original.as_deref(), Some("High"));
}

#[path = "selection_tests/store.rs"]
mod store;
