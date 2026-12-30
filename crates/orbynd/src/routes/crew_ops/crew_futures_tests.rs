//! Full transport round trip for the device-only experiment lifecycle.
use super::{fixtures, serve};
use serde_json::json;

#[tokio::test]
async fn futures_native_access_person_bound_replay_and_idempotent_decision() {
    let served = serve(false);
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "Futures",
        false,
    );
    let path = format!("/api/crew/projects/{}/futures", project.id);
    assert_eq!(served.call_person("GET", &path, None, true).await.0, 403);
    let enable = Some(json!({"enabled":true}));
    assert_eq!(
        served
            .call_person("PUT", &path, enable.clone(), true)
            .await
            .0,
        403
    );
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();
    let thread = fixtures::thread(
        &served.core,
        fixtures::ThreadSeed::new(&project.id, "Plan", "codex", &project.path),
    );
    let (status, list) = served.call_person("GET", &path, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(list, json!({"enabled":true,"experiments":[]}));
    let input =
        Some(json!({"operation":{"kind":"paradox","fixture":"theme"},"threadId":thread.id}));
    let preview = format!("{path}/preview");
    assert_eq!(
        served
            .call_person("POST", &preview, input.clone(), false)
            .await
            .0,
        403
    );
    assert_eq!(
        served
            .call_person("PUT", &path, enable.clone(), false)
            .await
            .0,
        403
    );
    let (status, frozen) = served
        .call_person("POST", &preview, input.clone(), true)
        .await;
    assert_eq!(status, 200, "{frozen}");
    assert_eq!(frozen["status"], "proposed");
    let (status, legacy) = served.call_person("PUT", &path, enable, true).await;
    assert_eq!(status, 200);
    assert_eq!(legacy, json!({"enabled":true,"experiments":[frozen]}));
    assert_eq!(frozen["threadId"], thread.id);
    let experiment = format!("{path}/{}", frozen["id"].as_str().unwrap());
    let run = format!("{experiment}/start");
    let start = Some(json!({"digest":frozen["digest"]}));
    assert_eq!(
        served
            .call_person("POST", &run, Some(json!({"digest":"old"})), true)
            .await
            .0,
        409
    );
    let (status, result) = served.call_person("POST", &run, start.clone(), true).await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["status"], "awaitingDecision");
    assert_eq!(result["report"]["outcome"], "decision");
    assert_eq!(
        served.call_person("POST", &run, start, true).await.1,
        result
    );
    let decide = format!("{experiment}/decide");
    let preserve = Some(json!({"digest":frozen["digest"],"choice":"preserve"}));
    assert_eq!(
        served
            .call_person("POST", &decide, preserve.clone(), false)
            .await
            .0,
        403
    );
    let (status, recorded) = served
        .call_person("POST", &decide, preserve.clone(), true)
        .await;
    assert_eq!(status, 200, "{recorded}");
    assert_eq!(recorded["status"], "recorded");
    assert_eq!(recorded["report"]["pair"], result["report"]["pair"]);
    assert_eq!(recorded["report"]["decisionReplay"]["outcome"], "settled");
    assert_eq!(
        served.call_person("POST", &decide, preserve, true).await.1,
        recorded
    );
    let conflict = Some(json!({"digest":frozen["digest"],"choice":"policy"}));
    assert_eq!(
        served.call_person("POST", &decide, conflict, true).await.0,
        409
    );
    let (_, second) = served.call_person("POST", &preview, input, true).await;
    let other = format!("{path}/{}", second["id"].as_str().unwrap());
    let (_, cancelled) = served
        .call_person("POST", &format!("{other}/cancel"), None, true)
        .await;
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(
        served
            .call_person("PUT", &path, Some(json!({"enabled":false})), true)
            .await
            .0,
        400
    );
    assert_eq!(
        served.call_person("GET", &experiment, None, true).await.1,
        recorded
    );
    assert_eq!(
        served
            .call_person("DELETE", &experiment, None, true)
            .await
            .0,
        200
    );
    assert_eq!(
        served.call_person("GET", &experiment, None, true).await.0,
        404
    );
}

#[tokio::test]
async fn futures_custom_models_control_the_replay_without_supplying_code() {
    let served = serve(false);
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "Settings",
        false,
    );
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();
    let path = format!("/api/crew/projects/{}/futures", project.id);
    let preview = format!("{path}/preview");
    let base = json!({
        "operation":{"kind":"paradox","fixture":"permissions"},
        "model":{"label":"  Project approvals  ", "storage":"resolvedOnly",
            "behavior":"keepSaved", "hasLegacyRows":false}
    });
    for invalid in [
        json!({"label":"    "}),
        json!({"label":"a".repeat(121)}),
        json!({"label":"two\nlines"}),
        json!({"label": format!("Bearer {}", "x".repeat(25))}),
        json!({"script":"untrusted"}),
        json!({"storage":"unknown"}),
        json!({"behavior":"unknown"}),
        json!({"settledPolicy":"unknown"}),
    ] {
        let mut input = base.clone();
        input["model"]
            .as_object_mut()
            .unwrap()
            .extend(invalid.as_object().unwrap().clone());
        let (status, _) = served
            .call_person("POST", &preview, Some(input), true)
            .await;
        assert_eq!(status, 400);
    }
    for operation in [
        json!({"kind":"rehearse","fixture":"theme"}),
        json!({"kind":"stress","fixture":"theme"}),
        json!({"kind":"combine","fixture":"theme","behaviors":["explicitOverride","offlineAccess"]}),
    ] {
        let mut other = base.clone();
        other["operation"] = operation;
        assert_eq!(
            served
                .call_person("POST", &preview, Some(other), true)
                .await
                .0,
            400
        );
    }
    let (_, empty) = served.call_person("GET", &path, None, false).await;
    assert_eq!(empty["experiments"], json!([]));
    let mut digests = std::collections::HashSet::new();
    for (storage, behavior, policy, outcome, expected) in [
        (
            "resolvedOnly",
            "keepSaved",
            None,
            "decision",
            "awaitingDecision",
        ),
        (
            "resolvedOnly",
            "keepSaved",
            Some("explicitWins"),
            "regression",
            "completed",
        ),
        (
            "resolvedAndOverride",
            "useOverride",
            None,
            "preserved",
            "completed",
        ),
        (
            "resolvedAndSource",
            "useOverride",
            Some("explicitWins"),
            "settled",
            "completed",
        ),
        (
            "resolvedOnly",
            "followDefault",
            Some("currentDefaultWins"),
            "settled",
            "completed",
        ),
        (
            "incomplete",
            "keepSaved",
            None,
            "inconclusive",
            "inconclusive",
        ),
        (
            "resolvedOnly",
            "useOverride",
            None,
            "inconclusive",
            "inconclusive",
        ),
    ] {
        let mut input = base.clone();
        input["model"]["storage"] = json!(storage);
        input["model"]["behavior"] = json!(behavior);
        input["model"]["settledPolicy"] = json!(policy);
        let (status, frozen) = served
            .call_person("POST", &preview, Some(input), true)
            .await;
        assert_eq!(status, 200, "{frozen}");
        assert_eq!(frozen["model"]["label"], "Project approvals");
        assert!(digests.insert(frozen["digest"].as_str().unwrap().to_owned()));
        let experiment = format!("{path}/{}", frozen["id"].as_str().unwrap());
        let (status, result) = served
            .call_person(
                "POST",
                &format!("{experiment}/start"),
                Some(json!({"digest":frozen["digest"]})),
                true,
            )
            .await;
        assert_eq!(status, 200, "{result}");
        assert_eq!(result["status"], expected);
        assert_eq!(result["report"]["outcome"], outcome);
        assert_eq!(result["report"]["fixture"]["storage"], storage);
        assert_eq!(result["report"]["fixture"]["behavior"], behavior);
        assert_eq!(result["report"]["fixture"]["settledPolicy"], json!(policy));
        assert_eq!(result["report"]["legacyAmbiguous"], false);
        let (status, decided) = served
            .call_person(
                "POST",
                &format!("{experiment}/decide"),
                Some(json!({"digest":frozen["digest"],"choice":"preserve"})),
                true,
            )
            .await;
        if outcome == "decision" {
            assert_eq!(status, 200);
            assert_eq!(decided["report"]["decisionReplay"]["outcome"], "settled");
            assert_eq!(
                decided["report"]["decisionReplay"]["legacyAmbiguous"],
                false
            );
            assert_eq!(decided["model"], frozen["model"]);
        } else {
            assert_eq!(status, 409);
        }
    }
    let mut renamed = base;
    renamed["model"]["label"] = json!("Other setting");
    let (_, another) = served
        .call_person("POST", &preview, Some(renamed), true)
        .await;
    assert!(digests.insert(another["digest"].as_str().unwrap().to_owned()));
}

#[tokio::test]
async fn futures_rehearsal_enforces_preview_person_and_local_gates_and_runs_disposable_sqlite() {
    let req = json!({
        "seed": 6020,
        "scenarioKind": "profileMigration",
        "maxSteps": 10,
        "budgetMs": 10000
    });

    // Crew Preview off -> 404
    let preview_off = super::fixture::serve_crew_with(
        "orbynd-crew-futures-off",
        false,
        false,
        super::fixture::person_access("person-key"),
    );
    let off_project = fixtures::project(
        &preview_off.core,
        &preview_off.dir.to_string_lossy(),
        "PreviewOff",
        false,
    );
    let off_path = format!("/api/crew/projects/{}/futures/rehearsal", off_project.id);
    assert_eq!(
        preview_off
            .call_person("POST", &off_path, Some(req.clone()), true)
            .await
            .0,
        404
    );

    // Crew Preview on, remote caller -> 403 (local_only)
    let remote = serve(true);
    let remote_proj =
        fixtures::project(&remote.core, &remote.dir.to_string_lossy(), "Remote", false);
    remote
        .core
        .store
        .trust_project(&remote_proj.id, "test")
        .unwrap();
    let remote_path = format!("/api/crew/projects/{}/futures/rehearsal", remote_proj.id);
    assert_eq!(
        remote
            .call_person("POST", &remote_path, Some(req.clone()), true)
            .await
            .0,
        403
    );

    // Local caller with missing auth -> 401; missing person key -> 403; untrusted -> 403
    let served = serve(false);
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "Rehearsal",
        false,
    );
    let path = format!("/api/crew/projects/{}/futures/rehearsal", project.id);
    assert_eq!(
        served
            .call_as("POST", &path, Some(req.clone()), None, None)
            .await
            .0,
        401
    );
    assert_eq!(
        served
            .call_person("POST", &path, Some(req.clone()), false)
            .await
            .0,
        403
    );
    assert_eq!(
        served
            .call_person("POST", &path, Some(req.clone()), true)
            .await
            .0,
        403
    );
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    // Authorized POST -> 200 with real disposable rehearsal evidence and zero live profile writes
    let (status, body) = served.call_person("POST", &path, Some(req), true).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["validForRevision"], true);
    assert_eq!(body["cleanControlPassed"], true);
    assert_eq!(body["downgradeRefusedBeforeWrite"], true);
    assert_eq!(body["cancelled"], false);
    assert_eq!(body["minimizedSteps"], json!([]));
    assert!(body["firstDivergentWrite"].is_null());
    assert!(served.core.store.execution_profiles().unwrap().is_empty());

    // Seeded fault mode reports deterministic divergence + minimized steps
    let fault_req = json!({
        "seed": 6020,
        "scenarioKind": "profileMigration",
        "faultMode": "lostUpdateOnInterrupt",
        "maxSteps": 10
    });
    let (status, fault) = served
        .call_person("POST", &path, Some(fault_req), true)
        .await;
    assert_eq!(status, 200, "{fault}");
    assert_eq!(fault["cleanControlPassed"], true);
    assert_eq!(fault["firstDivergentWrite"]["class"], "lostUpdate");
    assert_eq!(fault["minimizedSteps"].as_array().unwrap().len(), 2);
}

#[test]
fn wal_crash_helper_subprocess() {
    orbyn_core::crew::futures::run_crash_helper_from_env();
}

#[tokio::test]
async fn futures_rehearsal_route_runs_real_upgrade_crash_aged_state_and_offline_reconnect() {
    orbyn_core::crew::futures::register_crash_helper_test_name(
        "routes::crew_channel_tests::futures::wal_crash_helper_subprocess",
    );
    let served = serve(false);
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "RealRehearsalRoute",
        false,
    );
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();
    let path = format!("/api/crew/projects/{}/futures/rehearsal", project.id);

    let (status, upgrade) = served
        .call_person(
            "POST",
            &path,
            Some(json!({
                "seed": 6076,
                "scenarioKind": "realSchemaUpgradeCrash",
                "maxSteps": 12,
                "budgetMs": 30000
            })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{upgrade}");
    assert_eq!(upgrade["crashRecoveryVerified"], true);
    assert_eq!(upgrade["downgradeRefusedBeforeWrite"], true);
    assert_eq!(upgrade["cleanControlPassed"], true);
    assert_eq!(
        upgrade["binaryCompatibilityStatus"],
        "storeFixturesOnlyUnverified"
    );
    assert!(
        upgrade["schemaFromVersion"].as_u64().unwrap()
            < upgrade["schemaToVersion"].as_u64().unwrap()
    );

    let (status, aged) = served
        .call_person(
            "POST",
            &path,
            Some(json!({
                "seed": 6076,
                "scenarioKind": "longLivedAgedState",
                "maxSteps": 12,
                "budgetMs": 30000
            })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{aged}");
    assert!(aged["agedRecordCount"].as_u64().unwrap() >= 250);
    assert_eq!(aged["downgradeRefusedBeforeWrite"], true);
    assert_eq!(
        aged["binaryCompatibilityStatus"],
        "storeFixturesOnlyUnverified"
    );

    let offline_req = json!({
        "seed": 6076,
        "scenarioKind": "offlineReconnect",
        "maxSteps": 12,
        "budgetMs": 30000
    });
    let (status1, off1) = served
        .call_person("POST", &path, Some(offline_req.clone()), true)
        .await;
    let (status2, off2) = served
        .call_person("POST", &path, Some(offline_req), true)
        .await;
    assert_eq!(status1, 200, "{off1}");
    assert_eq!(status2, 200, "{off2}");
    assert_eq!(off1["offlineDivergenceDetected"], true);
    assert_eq!(off1["firstDivergentWrite"], off2["firstDivergentWrite"]);
    assert!(!off1["firstDivergentWrite"].is_null());
    assert_eq!(
        off1["binaryCompatibilityStatus"],
        "storeFixturesOnlyUnverified"
    );
    assert!(served.core.store.execution_profiles().unwrap().is_empty());
}
