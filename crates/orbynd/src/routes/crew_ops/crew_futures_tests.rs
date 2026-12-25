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
