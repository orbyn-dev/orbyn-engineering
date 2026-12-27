use super::*;

#[tokio::test]
async fn secondary_tool_probe_never_upgrades_primary_or_survives_removal() {
    let server=MockProbeServer::start(|method,_|match method {
        "GET"=>("200 OK",json!({"data":[{"id":"B"}]}).to_string()),
        "POST"=>("200 OK",json!({"choices":[{"message":{"role":"assistant","tool_calls":[{"id":"1","type":"function","function":{"name":"ping","arguments":"{}"}}]}}]}).to_string()),
        _=>("404 Not Found","{}".into()),
    }).await;
    let dir = TempDir::new();
    let mgr = open_mgr(&dir);
    let mut spec = local_spec("team", "Team", &server.base_url());
    spec.allowed_models = Some(vec!["B".into()]);
    mgr.upsert_profile(spec.clone()).unwrap();
    let probe = |id| {
        mgr.test_model_connection(
            "team",
            Some(id),
            ProbePolicy::metered_tools(),
            CancellationToken::new(),
        )
    };
    assert!(probe("b").await.is_err());
    let result = probe("B").await.unwrap();
    assert_eq!(result.model_id, "B");
    assert!(result.capabilities.tools_verified(result.verification));
    assert!(!result.profile.tools_permitted);
    assert_eq!(result.profile.verification, VerificationState::Configured);
    let persisted = mgr.get_profile("team").unwrap();
    assert!(persisted.model_evidence["B"].tested_at_ms > 0);
    let (state, caps) = persisted.model_proof("B");
    assert!(caps.tools_verified(state));
    mgr.set_scope_selection(
        EffectiveScope::Global,
        Some("team".into()),
        Some("B".into()),
    )
    .unwrap();
    assert!(
        mgr.resolve_effective_selection(&EffectiveScope::Global)
            .unwrap()
            .unwrap()
            .tools_permitted
    );
    let free = ProbePolicy::default();
    let cancel = CancellationToken::new();
    let free_result = mgr
        .test_model_connection("team", Some("B"), free, cancel)
        .await
        .unwrap();
    assert_eq!(free_result.status, "reachable");
    assert!(
        free_result
            .capabilities
            .tools_verified(free_result.verification)
    );
    assert_eq!(
        free_result.profile.model_evidence["B"],
        persisted.model_evidence["B"]
    );
    spec.name = "Renamed".into();
    let settings = HarnessModelSettings {
        overrides: Some(orbyn_harness::HarnessModelDetails {
            id: "B".into(),
            name: Some("Friendly".into()),
            effort_levels: Some(vec!["high".into()]),
            ..Default::default()
        }),
        preferred_effort: Some("high".into()),
        ..Default::default()
    };
    spec.model_settings = Some(BTreeMap::from([("B".into(), settings)]));
    let edited = mgr.upsert_profile(spec.clone()).unwrap();
    assert_eq!(edited.model_evidence["B"], persisted.model_evidence["B"]);
    let mut restricted = spec.clone();
    restricted
        .model_settings
        .as_mut()
        .unwrap()
        .get_mut("B")
        .unwrap()
        .overrides
        .as_mut()
        .unwrap()
        .supports_tools = Some(false);
    assert!(
        mgr.upsert_profile(restricted)
            .unwrap()
            .model_evidence
            .is_empty()
    );
    assert!(
        mgr.upsert_profile(spec.clone())
            .unwrap()
            .model_evidence
            .is_empty()
    );
    let again = probe("B").await.unwrap();
    assert_eq!(again.capabilities.observed_tools, Some(true));
    spec.model_settings = None;
    spec.allowed_models = Some(vec![]);
    let removed = mgr.upsert_profile(spec.clone()).unwrap();
    assert!(removed.model_evidence.is_empty());
    let (state, caps) = removed.model_proof("B");
    assert!(!caps.tools_verified(state));
    spec.allowed_models = Some(vec!["B".into()]);
    let restored = mgr.upsert_profile(spec.clone()).unwrap();
    assert!(restored.model_evidence.is_empty());
    assert!(!restored.model_settings.contains_key("B"));
    let verified = probe("B").await.unwrap();
    assert!(verified.capabilities.tools_verified(verified.verification));
    mgr.delete_profile("team").unwrap();
    drop(mgr);
    let recreated = open_mgr(&dir).upsert_profile(spec).unwrap();
    assert!(recreated.revision > verified.profile.revision);
    assert!(recreated.model_evidence.is_empty());
    let (state, caps) = recreated.model_proof("B");
    assert!(!caps.tools_verified(state));
}

#[test]
fn tool_retest_failure_or_explicit_negative_retires_primary_proof() {
    use orbyn_harness::{CapabilitySupport, CustomEndpointCapabilities};
    let dir = TempDir::new();
    let mgr = open_mgr(&dir);
    let mut p = mgr
        .upsert_profile(local_spec("profile", "Profile", "http://127.0.0.1:8090/v1"))
        .unwrap();
    let id = p.model_id.clone();
    for success in [true, false] {
        p.record_probe(
            &id,
            true,
            true,
            VerificationState::ToolsVerified,
            CustomEndpointCapabilities {
                tools: CapabilitySupport::Verified,
                ..Default::default()
            },
        );
        p.record_probe(
            &id,
            true,
            false,
            VerificationState::TextVerified,
            Default::default(),
        );
        assert!(p.tools_permitted);
        p.record_probe(
            &id,
            success,
            true,
            VerificationState::TextVerified,
            CustomEndpointCapabilities {
                tools: CapabilitySupport::Unsupported,
                ..Default::default()
            },
        );
        assert!(!p.tools_permitted);
        let (state, caps) = p.model_proof(&id);
        assert!(!caps.tools_verified(state));
    }
}

#[tokio::test]
async fn stale_probe_confirmation_is_refused_before_provider_contact() {
    let dir = TempDir::new();
    let mgr = open_mgr(&dir);
    let p = mgr
        .upsert_profile(local_spec("team", "Team", "http://127.0.0.1:8090/v1"))
        .unwrap();
    for i in 0..3 {
        let mut binding = ProbeBinding {
            revision: p.revision,
            probe_generation: p.probe_generation.clone(),
            capability_version: p.capabilities.version,
        };
        match i {
            0 => binding.revision += 1,
            1 => binding.probe_generation.push('x'),
            _ => binding.capability_version += 1,
        }
        let result = mgr
            .test_bound_model_connection(
                "team",
                None,
                Some(binding),
                ProbePolicy::metered_tools(),
                CancellationToken::new(),
            )
            .await;
        assert!(matches!(
            result,
            Err(HarnessConnectionError::InvalidScope(_))
        ));
    }
    assert_eq!(
        mgr.get_profile("team").unwrap().capabilities.version,
        p.capabilities.version
    );
}
