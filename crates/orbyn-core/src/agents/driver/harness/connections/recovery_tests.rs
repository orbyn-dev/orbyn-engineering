use super::*;
use orbyn_harness::HarnessModelDetails;

fn with_preferences(url: &str) -> UpsertProfileSpec {
    let mut spec = local_spec("team", "Team", url);
    spec.model_id = "A".into();
    spec.allowed_models = Some(vec!["A".into(), "B".into()]);
    spec.model_settings = Some(
        ["A", "B"]
            .into_iter()
            .map(|id| {
                (
                    id.into(),
                    HarnessModelSettings {
                        overrides: Some(HarnessModelDetails {
                            id: id.into(),
                            context_window: Some(4096),
                            input_modalities: Some(vec!["text".into(), "image".into()]),
                            supports_thinking: (id == "A").then_some(false),
                            effort_levels: Some(vec!["low".into()]),
                            ..Default::default()
                        }),
                        preferred_effort: (id == "B").then(|| "low".into()),
                        ..Default::default()
                    },
                )
            })
            .collect(),
    );
    spec
}

// 76326cdce0 deserializes the whole registry and emits only its known fields,
// even for an unrelated selection change. It leaves other settings alone.
fn legacy_write(mgr: &HarnessConnectionsManager, edit: impl FnOnce(&mut serde_json::Value)) {
    let raw = mgr.store.setting(STORAGE_KEY).unwrap().unwrap();
    let mut state: serde_json::Value = serde_json::from_str(&raw).unwrap();
    for profile in state["profiles"].as_object_mut().unwrap().values_mut() {
        for key in ["model_settings", "model_evidence", "probe_generation"] {
            profile.as_object_mut().unwrap().remove(key);
        }
    }
    edit(&mut state["profiles"]["team"]);
    mgr.store
        .set_setting(STORAGE_KEY, &state.to_string())
        .unwrap();
}

async fn probe(mgr: &HarnessConnectionsManager, id: &str) -> ManagedProviderProfile {
    mgr.test_model_connection(
        "team",
        Some(id),
        ProbePolicy::metered_tools(),
        CancellationToken::new(),
    )
    .await
    .unwrap()
    .profile
}

#[tokio::test]
async fn old_writer_keeps_limits_but_only_a_fresh_model_test_restores_preferences() {
    let server = MockProbeServer::start(|method, _| match method {
        "GET" => ("200 OK",json!({"data":[{"id":"A"},{"id":"B","input_modalities":["text","image"],"effort":{"supported_levels":["low"]}}]}).to_string()),
        _ => ("200 OK",json!({"choices":[{"message":{"role":"assistant","tool_calls":[{"id":"1","type":"function","function":{"name":"ping","arguments":"{}"}}]}}]}).to_string()),
    }).await;
    let dir = TempDir::new();
    let mgr = open_mgr(&dir);
    mgr.upsert_profile(with_preferences(&server.base_url()))
        .unwrap();
    let old = probe(&mgr, "A").await;
    assert!(old.tools_permitted);
    assert!(mgr.get_profile("team").unwrap().tools_permitted);
    legacy_write(&mgr, |_| {});
    drop(mgr);
    let mgr = open_mgr(&dir);
    let p = mgr.get_profile("team").unwrap();
    assert!(!p.tools_permitted);
    assert!(p.model_evidence.is_empty());
    assert_ne!(p.probe_generation, old.probe_generation);
    let settings = &p.model_settings["A"];
    assert!(settings.preferred_effort.is_none());
    let limits = settings.overrides.as_ref().unwrap();
    assert_eq!(limits.context_window, Some(4096));
    assert_eq!(limits.supports_thinking, Some(false));
    assert_eq!(limits.input_modalities.as_ref().unwrap(), &["text"]);
    mgr.set_scope_selection(EffectiveScope::Global, Some("team".into()), None)
        .unwrap();
    drop(mgr);
    let mgr = open_mgr(&dir);
    let restored = probe(&mgr, "B").await;
    assert_eq!(
        restored.model_settings["B"].preferred_effort.as_deref(),
        Some("low")
    );
    assert_eq!(restored.model_settings["A"], *settings);
    assert!(!restored.tools_permitted);
    assert_eq!(
        restored.model_proof("B").0,
        VerificationState::ToolsVerified
    );
    let bare = probe(&mgr, "A").await;
    assert_eq!(bare.model_settings["A"], *settings);
    mgr.delete_profile("team").unwrap();
    let new = mgr
        .upsert_profile(local_spec("team", "New", &server.base_url()))
        .unwrap();
    assert!(new.model_settings.is_empty());
    assert!(new.model_evidence.is_empty());
}

#[test]
fn old_writer_changed_identity_or_removed_model_cannot_recover_it() {
    for (key, value) in [
        ("revision", json!(9)),
        ("normalized_route", json!("http://localhost:5/v1")),
        ("credential_ref", json!("another/key")),
        ("extra_headers", json!({"x-route":"different"})),
        ("allowed_models", json!(["A"])),
    ] {
        let dir = TempDir::new();
        let mgr = open_mgr(&dir);
        mgr.upsert_profile(with_preferences("http://127.0.0.1:11434"))
            .unwrap();
        legacy_write(&mgr, |_| {});
        let before = mgr.get_profile("team").unwrap();
        legacy_write(&mgr, |profile| profile[key] = value);
        let p = mgr.get_profile("team").unwrap();
        if key != "allowed_models" {
            assert_ne!(before.probe_generation, p.probe_generation, "{key}");
        }
        assert!(!p.model_settings.contains_key("B"), "{key}");
        assert_eq!(p.model_settings.contains_key("A"), key == "allowed_models");
        assert!(!p.tools_permitted);
    }
}

#[test]
fn clearing_preferences_while_recovery_is_pending_discards_the_backup() {
    let dir = TempDir::new();
    let mgr = open_mgr(&dir);
    let mut spec = with_preferences("http://127.0.0.1:11434");
    mgr.upsert_profile(spec.clone()).unwrap();
    legacy_write(&mgr, |_| {});
    spec.model_settings = Some(BTreeMap::new());
    mgr.upsert_profile(spec).unwrap();
    legacy_write(&mgr, |_| {});
    assert!(mgr.get_profile("team").unwrap().model_settings.is_empty());
}
