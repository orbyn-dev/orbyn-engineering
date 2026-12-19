use std::collections::HashMap;

use orbyn_contracts::{
    AuthState, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewGlobalSettings,
};

use super::super::{SetupProber, bot_effort_from_wire, resolve_proposed_bot_effort};
use super::{fake_catalog, fake_engine, fake_model, fake_model_with_options, fake_option};

#[test]
fn bot_effort_serde_round_trip_supports_default_and_extra_high_aliases() {
    assert_eq!(BotEffort::default(), BotEffort::Default);
    let cases = [
        (BotEffort::Default, "\"default\""),
        (BotEffort::Low, "\"low\""),
        (BotEffort::Medium, "\"medium\""),
        (BotEffort::High, "\"high\""),
        (BotEffort::ExtraHigh, "\"xhigh\""),
        (BotEffort::Max, "\"max\""),
    ];
    for (variant, wire) in cases {
        let encoded = serde_json::to_string(&variant).unwrap();
        assert_eq!(encoded, wire);
        let decoded: BotEffort = serde_json::from_str(wire).unwrap();
        assert_eq!(decoded, variant);
    }
    let alias_decoded: BotEffort = serde_json::from_str("\"extra_high\"").unwrap();
    assert_eq!(alias_decoded, BotEffort::ExtraHigh);
    assert_eq!(serde_json::to_string(&alias_decoded).unwrap(), "\"xhigh\"");
}

#[test]
fn bot_effort_from_wire_is_case_resilient() {
    assert_eq!(bot_effort_from_wire(" DEFAULT "), Some(BotEffort::Default));
    assert_eq!(bot_effort_from_wire("Low"), Some(BotEffort::Low));
    assert_eq!(bot_effort_from_wire("MEDIUM"), Some(BotEffort::Medium));
    assert_eq!(bot_effort_from_wire("High"), Some(BotEffort::High));
    assert_eq!(bot_effort_from_wire("XHIGH"), Some(BotEffort::ExtraHigh));
    assert_eq!(
        bot_effort_from_wire("Extra_High"),
        Some(BotEffort::ExtraHigh)
    );
    assert_eq!(bot_effort_from_wire("MAX"), Some(BotEffort::Max));
}

#[test]
fn resolve_proposed_bot_effort_handles_catalogs_custom_models_and_non_authoritative() {
    // 1. OpenCode catalog (authoritative, no effort option on model or catalog) -> Default.
    let opencode = fake_catalog(
        "opencode",
        vec![fake_model("opencode/big-pickle", "Big Pickle", true)],
    );
    assert_eq!(
        resolve_proposed_bot_effort(BotEffort::High, Some(&opencode), "opencode/big-pickle"),
        BotEffort::Default
    );
    assert_eq!(
        resolve_proposed_bot_effort(BotEffort::Medium, Some(&opencode), "default"),
        BotEffort::Default
    );
    assert_eq!(
        resolve_proposed_bot_effort(BotEffort::Default, Some(&opencode), "opencode/big-pickle"),
        BotEffort::Default
    );

    // 2. Claude catalog (low, medium [default], high, max).
    let claude = fake_catalog(
        "claude",
        vec![fake_model_with_options(
            "claude-sonnet",
            "Claude Sonnet",
            true,
            vec![fake_option(
                "effort",
                &[
                    ("low", false),
                    ("medium", true),
                    ("high", false),
                    ("max", false),
                ],
            )],
        )],
    );
    assert_eq!(
        resolve_proposed_bot_effort(BotEffort::High, Some(&claude), "claude-sonnet"),
        BotEffort::High
    );
    assert_eq!(
        resolve_proposed_bot_effort(BotEffort::Max, Some(&claude), "claude-sonnet"),
        BotEffort::Max
    );
    assert_eq!(
        resolve_proposed_bot_effort(BotEffort::ExtraHigh, Some(&claude), "claude-sonnet"),
        BotEffort::Medium
    );
    assert_eq!(
        resolve_proposed_bot_effort(BotEffort::Default, Some(&claude), "claude-sonnet"),
        BotEffort::Default
    );

    // 3. Codex catalog (low, medium [default], high, xhigh).
    let codex = fake_catalog(
        "codex",
        vec![fake_model_with_options(
            "gpt-5-codex",
            "GPT-5 Codex",
            true,
            vec![fake_option(
                "effort",
                &[
                    ("low", false),
                    ("medium", true),
                    ("high", false),
                    ("xhigh", false),
                ],
            )],
        )],
    );
    assert_eq!(
        resolve_proposed_bot_effort(BotEffort::ExtraHigh, Some(&codex), "gpt-5-codex"),
        BotEffort::ExtraHigh
    );
    assert_eq!(
        resolve_proposed_bot_effort(BotEffort::Max, Some(&codex), "gpt-5-codex"),
        BotEffort::Medium
    );
    assert_eq!(
        resolve_proposed_bot_effort(BotEffort::Default, Some(&codex), "gpt-5-codex"),
        BotEffort::Default
    );

    // 4. Custom/unlisted model:
    //    a) catalog.options has no effort option -> keeps preferred.
    assert_eq!(
        resolve_proposed_bot_effort(BotEffort::ExtraHigh, Some(&codex), "my-custom"),
        BotEffort::ExtraHigh
    );
    //    b) catalog.options has an effort option -> keeps Default/supported, else Default.
    let mut codex_with_global_effort = codex.clone();
    codex_with_global_effort.options =
        vec![fake_option("effort", &[("low", false), ("high", true)])];
    assert_eq!(
        resolve_proposed_bot_effort(
            BotEffort::High,
            Some(&codex_with_global_effort),
            "my-custom"
        ),
        BotEffort::High
    );
    assert_eq!(
        resolve_proposed_bot_effort(
            BotEffort::Default,
            Some(&codex_with_global_effort),
            "my-custom"
        ),
        BotEffort::Default
    );
    assert_eq!(
        resolve_proposed_bot_effort(BotEffort::Max, Some(&codex_with_global_effort), "my-custom"),
        BotEffort::Default
    );

    // 5. Non-authoritative catalog or None -> keeps preferred.
    assert_eq!(
        resolve_proposed_bot_effort(BotEffort::ExtraHigh, None, "gpt-5-codex"),
        BotEffort::ExtraHigh
    );
    let mut fallback_catalog = opencode.clone();
    fallback_catalog.fallback = true;
    assert_eq!(
        resolve_proposed_bot_effort(
            BotEffort::High,
            Some(&fallback_catalog),
            "opencode/big-pickle"
        ),
        BotEffort::High
    );
    let mut errored_catalog = opencode;
    errored_catalog.error = Some("probe failed".to_owned());
    assert_eq!(
        resolve_proposed_bot_effort(
            BotEffort::High,
            Some(&errored_catalog),
            "opencode/big-pickle"
        ),
        BotEffort::High
    );
}

#[test]
fn probe_with_models_proposes_default_effort_for_opencode_without_effort_levels() {
    let statuses = vec![fake_engine("opencode", true, AuthState::LoggedIn, true)];
    let mut models_by_engine = HashMap::new();
    models_by_engine.insert(
        "opencode".to_owned(),
        fake_catalog(
            "opencode",
            vec![fake_model("opencode/big-pickle", "Big Pickle", true)],
        ),
    );

    let fallback_proposal = SetupProber::probe_with_models(
        "proj-oc-1",
        None,
        &statuses,
        &models_by_engine,
        &HashMap::new(),
        &CrewGlobalSettings::default(),
    );
    assert_eq!(fallback_proposal.profile.roster.len(), 4);
    assert!(
        fallback_proposal
            .profile
            .roster
            .iter()
            .any(|b| b.id == "chief" && b.enabled)
    );
    for bot in &fallback_proposal.profile.roster {
        assert_eq!(bot.provider, "opencode");
        assert_eq!(bot.model, "opencode/big-pickle");
        assert_eq!(bot.effort, BotEffort::Default, "bot {} effort", bot.id);
    }

    let defaults = CrewGlobalSettings {
        default_roster: vec![CrewBotConfig {
            id: "custom-builder".to_owned(),
            name: "CustomBuilder".to_owned(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Squircle,
            face_style: Default::default(),
            face_color: "#4F8EF7".to_owned(),
            provider: "opencode".to_owned(),
            model: "default".to_owned(),
            effort: BotEffort::High,
            worktree_isolated: false,
            enabled: true,
            skill_profile: None,
        }],
        ..CrewGlobalSettings::default()
    };
    let custom_proposal = SetupProber::probe_with_models(
        "proj-oc-2",
        None,
        &statuses,
        &models_by_engine,
        &HashMap::new(),
        &defaults,
    );
    assert_eq!(custom_proposal.profile.roster[0].effort, BotEffort::Default);
}
