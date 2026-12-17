//! Global default-roster selection, provider/ownership policy, and audit tests.

use orbyn_contracts::BotEffort;
use serde_json::json;

use super::crew_selection_tests::{add_project, body, bot, call, serve};

#[tokio::test]
async fn the_global_default_roster_roundtrips_and_mirrors_its_legacy_fields() {
    let inner = serve(false);
    let mut settings = inner.core.crew_global_settings().unwrap();
    settings.default_roster = vec![bot("alpha", "alpha-big", BotEffort::High)];
    inner.core.crew_save_global_settings(&settings).unwrap();
    let path = "/api/crew/settings/default-roster/bots/chief/selection";

    let (status, view) = call(&inner, "GET", path, None, false).await;
    assert_eq!(status, 200, "{view}");
    assert!(view["record"].is_null(), "{view}");
    assert_eq!(view["resolved"]["provider"], "alpha");
    assert_eq!(view["resolved"]["model"], "alpha-big");
    assert_eq!(view["resolved"]["effort"], "high");
    assert_eq!(view["resolved"]["from_record"], false);

    let (status, view) = call(
        &inner,
        "PUT",
        path,
        Some(body(
            "alpha-big",
            Some("low"),
            &[("service_tier", "priority")],
            2,
        )),
        true,
    )
    .await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["record"]["version"], 2);
    assert_eq!(view["resolved"]["effort"], "low");
    assert_eq!(view["resolved"]["options"]["service_tier"], "priority");
    assert_eq!(view["resolved"]["from_record"], true);
    let settings = inner.core.crew_global_settings().unwrap();
    let mirrored = &settings.default_roster[0];
    assert_eq!(mirrored.provider, "alpha");
    assert_eq!(mirrored.model, "alpha-big");
    assert_eq!(mirrored.effort, BotEffort::Low);

    let (status, refined) = call(
        &inner,
        "PUT",
        path,
        Some(body("alpha-big", Some("max"), &[], 2)),
        true,
    )
    .await;
    assert_eq!(status, 422, "{refined}");
    assert_eq!(refined["code"], "unsupported_option");
    assert!(refined["message"].as_str().unwrap().contains("low, high"));

    let (status, cleared) = call(&inner, "DELETE", path, None, true).await;
    assert_eq!(status, 200, "{cleared}");
    assert!(cleared["record"].is_null());
    assert_eq!(cleared["resolved"]["effort"], "low");
    assert_eq!(cleared["resolved"]["from_record"], false);

    let (status, refused) = call(
        &inner,
        "PUT",
        path,
        Some(body("alpha-big", Some("high"), &[], 2)),
        false,
    )
    .await;
    assert_eq!(status, 403, "{refused}");
    let (status, refused) = call(
        &inner,
        "GET",
        "/api/crew/settings/default-roster/bots/no-such-bot/selection",
        None,
        false,
    )
    .await;
    assert_eq!(status, 404, "{refused}");

    let remote = serve(true);
    let mut remote_settings = remote.core.crew_global_settings().unwrap();
    remote_settings.default_roster = vec![bot("alpha", "alpha-big", BotEffort::High)];
    remote
        .core
        .crew_save_global_settings(&remote_settings)
        .unwrap();
    let (status, refused) = call(
        &remote,
        "PUT",
        path,
        Some(body("alpha-big", Some("low"), &[], 2)),
        true,
    )
    .await;
    assert_eq!(status, 403, "{refused}");
    assert_eq!(refused["code"], "local_only");
}
#[tokio::test]
async fn a_provider_switch_is_refused_and_the_bot_profile_stays_as_it_was() {
    let inner = serve(false);
    let project = add_project(&inner, bot("beta", "default", BotEffort::Default));
    let path = format!("/api/crew/projects/{project}/bots/chief/selection");
    let (status, refused) = call(
        &inner,
        "PUT",
        &path,
        Some(body("alpha-big", Some("high"), &[], 2)),
        true,
    )
    .await;
    assert_eq!(status, 422, "{refused}");
    assert_eq!(refused["code"], "unsupported_option");
    let message = refused["message"].as_str().unwrap();
    assert!(message.contains("cannot switch providers"), "{message}");
    assert!(message.contains("beta"), "{message}");
    let profile = inner
        .core
        .store
        .project_crew_profile(&project)
        .unwrap()
        .unwrap();
    assert_eq!(profile.roster[0].provider, "beta");
    assert_eq!(profile.roster[0].model, "default");
    let (status, view) = call(&inner, "GET", &path, None, false).await;
    assert_eq!(status, 200, "{view}");
    assert!(view["record"].is_null(), "{view}");
}

#[tokio::test]
async fn client_owned_legacy_original_is_refused_and_identity_is_rebuilt() {
    let inner = serve(false);
    let project = add_project(&inner, bot("alpha", "default", BotEffort::Default));
    let path = format!("/api/crew/projects/{project}/bots/chief/selection");
    let mut with_original = body("alpha-big", Some("low"), &[], 2);
    with_original["selection"]["legacy_original"] = json!("High");
    let (status, refused) = call(&inner, "PUT", &path, Some(with_original), true).await;
    assert_eq!(status, 400, "{refused}");
    assert_eq!(refused["code"], "invalid_input");
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("legacy_original")
    );
    let (_, view) = call(&inner, "GET", &path, None, false).await;
    assert!(view["record"].is_null(), "refusal saved nothing: {view}");

    let mut spoofed = body("alpha-big", Some("high"), &[], 2);
    spoofed["selection"]["identity"] = json!({
        "model": "spoofed",
        "runtime_version": "9.9.9",
        "host": "elsewhere",
        "profile": "other",
        "connection": "other",
        "backend": "other",
        "config_generation": 99,
    });
    let (status, view) = call(&inner, "PUT", &path, Some(spoofed), true).await;
    assert_eq!(status, 200, "{view}");
    let identity = &view["record"]["identity"];
    assert_eq!(identity["model"], "alpha-big");
    assert_ne!(identity["runtime_version"], "9.9.9");
    assert!(
        identity.get("host").is_none_or(serde_json::Value::is_null),
        "client host spoof must be gone: {identity}"
    );
    assert!(
        identity
            .get("backend")
            .is_none_or(serde_json::Value::is_null),
        "client backend spoof must be gone: {identity}"
    );
    assert_eq!(identity["config_generation"], 0);
}

#[tokio::test]
async fn a_default_model_with_its_offered_effort_roundtrips_and_falls_back_on_delete() {
    let inner = serve(false);
    let project = add_project(&inner, bot("alpha", "default", BotEffort::Default));
    let path = format!("/api/crew/projects/{project}/bots/chief/selection");
    let (status, view) = call(
        &inner,
        "PUT",
        &path,
        Some(body(
            "default",
            Some("high"),
            &[("service_tier", "priority")],
            2,
        )),
        true,
    )
    .await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["record"]["model"], "default");
    assert_eq!(view["record"]["effort"]["id"], "high");
    assert!(view["resolved"]["model"].is_null(), "{view}");
    assert_eq!(view["resolved"]["effort"], "high");
    assert_eq!(view["resolved"]["options"]["service_tier"], "priority");
    assert_eq!(view["resolved"]["from_record"], true);
    let profile = inner
        .core
        .store
        .project_crew_profile(&project)
        .unwrap()
        .unwrap();
    assert_eq!(profile.roster[0].model, "default");
    assert_eq!(profile.roster[0].effort, BotEffort::High);

    // The default model does not offer max, so it is refused with the offered values.
    let (status, refused) = call(
        &inner,
        "PUT",
        &path,
        Some(body("default", Some("max"), &[], 2)),
        true,
    )
    .await;
    assert_eq!(status, 422, "{refused}");
    assert_eq!(refused["code"], "unsupported_option");
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("does not offer effort 'max'")
    );

    let (status, cleared) = call(&inner, "DELETE", &path, None, true).await;
    assert_eq!(status, 200, "{cleared}");
    assert!(cleared["record"].is_null());
    assert_eq!(cleared["resolved"]["effort"], "high");
    assert_eq!(cleared["resolved"]["from_record"], false);
}

#[tokio::test]
async fn selection_saves_and_clears_are_audited_even_when_the_mirror_is_unchanged() {
    let inner = serve(false);
    let project = add_project(&inner, bot("alpha", "alpha-big", BotEffort::High));
    let path = format!("/api/crew/projects/{project}/bots/chief/selection");
    let (status, view) = call(
        &inner,
        "PUT",
        &path,
        Some(body(
            "alpha-big",
            Some("high"),
            &[("service_tier", "priority")],
            2,
        )),
        true,
    )
    .await;
    assert_eq!(status, 200, "{view}");
    let audits = inner.core.store.list_audit(None, 20).unwrap();
    let saved = &audits[0];
    assert_eq!(saved.action, "crew.bot_selection.save");
    assert_eq!(
        saved.target,
        format!("crew_selection:project:{project}:chief")
    );
    assert_eq!(saved.actor, "person");
    assert_eq!(saved.detail["bot_id"], "chief");
    assert_eq!(saved.detail["subject"], format!("project:{project}"));
    assert_eq!(saved.detail["option_keys"], json!(["service_tier"]));

    let (status, cleared) = call(&inner, "DELETE", &path, None, true).await;
    assert_eq!(status, 200, "{cleared}");
    let audits = inner.core.store.list_audit(None, 20).unwrap();
    assert_eq!(audits[0].action, "crew.bot_selection.clear");
    assert_eq!(
        audits[0].target,
        format!("crew_selection:project:{project}:chief")
    );
    assert_eq!(audits[0].detail["bot_id"], "chief");
}
