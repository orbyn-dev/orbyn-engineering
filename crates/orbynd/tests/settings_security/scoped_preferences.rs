//! Scoped settings against the real service and its disposable SQLite database.
use crate::support;
use serde_json::{Value, json};
use std::path::Path;
use support::{Options, Service, TempDir, run_git};

async fn put(service: &Service, path: &str, body: Value) -> (u16, Value) {
    let response = service
        .client
        .put(format!("{}{path}", service.url))
        .bearer_auth(&service.token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}
async fn query(service: &Service, scope: Value, keys: &[&str]) -> Value {
    let (status, body) = service
        .send(
            "/api/settings/preferences/query",
            json!({"scope":scope,"keys":keys}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    body
}
fn row<'a>(response: &'a Value, key: &str) -> &'a Value {
    response["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["key"] == key)
        .unwrap()
}
fn edit_body(response: &Value, scope: Value, edits: Value) -> Value {
    let revisions: serde_json::Map<_, _> = edits
        .as_object()
        .unwrap()
        .keys()
        .map(|key| (key.clone(), row(response, key)["revision"].clone()))
        .collect();
    json!({"scope":scope,"membership_version":response["catalog"]["version"],"if_match":revisions,"edits":edits})
}
async fn fixture(dir: &TempDir) -> (Service, Vec<Value>, Value) {
    let service = Service::start(&dir.path().join("data"), Options::default());
    service.ensure_workspace(dir.path()).await;
    let mut projects = Vec::new();
    for name in ["one", "two"] {
        let (status, project) = service
            .send("/api/projects/create", json!({"name":name,"readme":true}))
            .await;
        assert_eq!(status, 201, "{project}");
        run_git(
            Path::new(project["path"].as_str().unwrap()),
            &["config", "remote.origin.url", "https://host/Owner/Repo.git"],
        );
        projects.push(project);
    }
    let catalog = service
        .send("/api/settings/project-scopes", json!({}))
        .await
        .1;
    let group = catalog["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| {
            group["members"]
                .as_array()
                .unwrap()
                .iter()
                .any(|member| member["project_id"] == projects[0]["id"])
        })
        .unwrap();
    let scope = json!({"selection":{"kind":"project_group","group_key":group["key"]}});
    (service, projects, scope)
}

#[tokio::test]
async fn real_scope_edits_fan_out_with_mixed_sources_null_inherit_and_explicit_reset() {
    let dir = TempDir::new();
    let (service, projects, scope) = fixture(&dir).await;
    let id = projects[0]["id"].as_str().unwrap();
    assert_eq!(
        put(
            &service,
            &format!("/api/projects/{id}/preferences"),
            json!({"values":{"auto_pull":false}})
        )
        .await
        .0,
        200
    );
    let uniform = query(&service, scope.clone(), &["auto_pull"]).await;
    assert_eq!(row(&uniform, "auto_pull")["mixed"], false);
    assert_eq!(
        row(&uniform, "auto_pull")["overrides"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let all = query(&service, json!({}), &["auto_pull"]).await;
    let (code, _) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &all,
            json!({}),
            json!({"auto_pull":{"op":"set","value":true}}),
        ),
    )
    .await;
    assert_eq!(code, 200);
    let mixed = query(&service, scope.clone(), &["auto_pull"]).await;
    assert_eq!(row(&mixed, "auto_pull")["mixed"], true);
    assert!(row(&mixed, "auto_pull")["value"].is_null());
    let (code, changed) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &mixed,
            scope.clone(),
            json!({"auto_pull":{"op":"set","value":false}}),
        ),
    )
    .await;
    assert_eq!(code, 200, "{changed}");
    assert_eq!(
        row(&changed, "auto_pull")["members"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(row(&changed, "auto_pull")["environment"]["value"], true);
    assert_eq!(
        row(&changed, "auto_pull")["overrides"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let nullable = query(&service, scope.clone(), &["auto_settle_after_days"]).await;
    let (code, never) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &nullable,
            scope.clone(),
            json!({"auto_settle_after_days":{"op":"set","value":null}}),
        ),
    )
    .await;
    assert_eq!(code, 200, "{never}");
    assert_eq!(row(&never, "auto_settle_after_days")["mixed"], false);
    assert!(row(&never, "auto_settle_after_days")["value"].is_null());
    assert_eq!(
        row(&never, "auto_settle_after_days")["members"][0]["view"]["source"],
        "project"
    );
    let (code, inherited) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &never,
            scope.clone(),
            json!({"auto_settle_after_days":{"op":"inherit"}}),
        ),
    )
    .await;
    assert_eq!(code, 200, "{inherited}");
    assert_eq!(row(&inherited, "auto_settle_after_days")["value"], 3);
    assert!(
        row(&inherited, "auto_settle_after_days")["overrides"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let all_days = query(&service, json!({}), &["auto_settle_after_days"]).await;
    let (code, never_global) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &all_days,
            json!({}),
            json!({"auto_settle_after_days":{"op":"set","value":null}}),
        ),
    )
    .await;
    assert_eq!(code, 200, "{never_global}");
    assert!(service.json("/api/settings").await["auto_settle"]["after_days"].is_null());
    assert_eq!(
        put(
            &service,
            "/api/preferences",
            json!({"values":{"auto_settle_after_days":null}})
        )
        .await
        .0,
        200
    );
    assert_eq!(
        service.json("/api/settings").await["auto_settle"]["after_days"],
        3
    );
    let all = query(&service, json!({}), &["auto_pull"]).await;
    let (code, reset) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &all,
            json!({}),
            json!({"auto_pull":{"op":"reset_overrides","project_ids":[id]}}),
        ),
    )
    .await;
    assert_eq!(code, 200, "{reset}");
    assert_eq!(row(&reset, "auto_pull")["value"], true);
    assert_eq!(
        row(&reset, "auto_pull")["overrides"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        row(&reset, "auto_pull")["overrides"][0]["project_id"],
        projects[1]["id"]
    );
    let invalid = query(&service, json!({}), &["auto_pull"]).await;
    let (code, _) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &invalid,
            json!({}),
            json!({"auto_pull":{"op":"set","value":null}}),
        ),
    )
    .await;
    assert_eq!(code, 400);
    let invalid = query(&service, scope.clone(), &["auto_pull", "preview_zoom"]).await;
    let (code, _) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &invalid,
            scope.clone(),
            json!({"auto_pull":{"op":"set","value":true},"preview_zoom":{"op":"set","value":2}}),
        ),
    )
    .await;
    assert_eq!(code, 400);
    assert_eq!(
        query(&service, json!({}), &["auto_pull"]).await["rows"],
        reset["rows"]
    );
    // A compound setting patches each member's own current map, even when mixed.
    for (index, project) in projects.iter().enumerate() {
        let (code,_) = put(&service,&format!("/api/projects/{}/preferences",project["id"].as_str().unwrap()),json!({"values":{"storage_cleanup":{"edited":1,"other":index,"future":{"member":index}}}})).await;
        assert_eq!(code, 200);
    }
    let objects = query(&service, scope.clone(), &["storage_cleanup"]).await;
    assert_eq!(row(&objects, "storage_cleanup")["mixed"], true);
    let (code, objects) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &objects,
            scope.clone(),
            json!({"storage_cleanup":{"op":"set","value":{"edited":7}}}),
        ),
    )
    .await;
    assert_eq!(code, 200, "{objects}");
    for member in row(&objects, "storage_cleanup")["members"]
        .as_array()
        .unwrap()
    {
        let index = projects
            .iter()
            .position(|project| project["id"] == member["project_id"])
            .unwrap();
        assert_eq!(
            member["view"]["value"],
            json!({"edited":7,"other":index,"future":{"member":index}})
        );
    }
    let (code, _) = put(
        &service,
        "/api/preferences",
        json!({"values":{"storage_cleanup":{"keep":"global","edited":1}}}),
    )
    .await;
    assert_eq!(code, 200);
    let objects = query(&service, json!({}), &["storage_cleanup"]).await;
    let (code, objects) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &objects,
            json!({}),
            json!({"storage_cleanup":{"op":"set","value":{"edited":9}}}),
        ),
    )
    .await;
    assert_eq!(code, 200, "{objects}");
    assert_eq!(
        row(&objects, "storage_cleanup")["value"],
        json!({"keep":"global","edited":9})
    );
    // File inheritance uses the same resolver as the legacy endpoint.
    std::fs::write(
        Path::new(projects[0]["path"].as_str().unwrap()).join("orbyn.json"),
        r#"{"worktreeSubmodules":"none"}"#,
    )
    .unwrap();
    let file = query(&service, scope.clone(), &["worktree_submodules"]).await;
    assert_eq!(row(&file, "worktree_submodules")["mixed"], true);
    service.stop().await;
}

#[tokio::test]
async fn real_scope_conflicts_and_sqlite_fault_leave_every_setting_unchanged() {
    let dir = TempDir::new();
    let (service, projects, scope) = fixture(&dir).await;
    let original = query(&service, scope.clone(), &["auto_pull"]).await;
    let id = projects[0]["id"].as_str().unwrap();
    assert_eq!(
        put(
            &service,
            &format!("/api/projects/{id}/preferences"),
            json!({"values":{"auto_pull":true}})
        )
        .await
        .0,
        200
    );
    let (code, error) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &original,
            scope.clone(),
            json!({"auto_pull":{"op":"set","value":false}}),
        ),
    )
    .await;
    assert_eq!(code, 409, "{error}");
    assert_eq!(error["code"], "settings_conflict");
    let current = query(&service, scope.clone(), &["auto_pull"]).await;
    assert_eq!(
        row(&current, "auto_pull")["overrides"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let (code, _) = service
        .send(
            "/api/projects/create",
            json!({"name":"three","readme":true}),
        )
        .await;
    assert_eq!(code, 201);
    let (code, error) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &current,
            scope.clone(),
            json!({"auto_pull":{"op":"set","value":false}}),
        ),
    )
    .await;
    assert_eq!(code, 409, "{error}");
    // A later delete fails after the server/global/first project DML ran.
    let current = query(&service, scope.clone(), &["auto_pull"]).await;
    let (code, _) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &current,
            scope.clone(),
            json!({"auto_pull":{"op":"set","value":false}}),
        ),
    )
    .await;
    assert_eq!(code, 200);
    let db = rusqlite::Connection::open(dir.path().join("data/orbyn.sqlite3")).unwrap();
    let mut settings = service.json("/api/settings").await;
    settings["future_field"] = json!({"keep":true});
    settings["title_instructions"] = json!("Server original");
    db.execute("INSERT INTO settings(key,value) VALUES('server_settings',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[settings.to_string()]).unwrap();
    db.execute(
        "INSERT INTO settings(key,value) VALUES('pref:project_title_instructions',?1)",
        [json!("Legacy stored").to_string()],
    )
    .unwrap();
    let reject = projects[1]["id"].as_str().unwrap();
    db.execute_batch(&format!("CREATE TRIGGER fail_scoped_delete BEFORE DELETE ON project_preferences WHEN OLD.project_id='{reject}' BEGIN SELECT RAISE(ABORT,'fixture later delete'); END;")).unwrap();
    let keys = ["auto_pull", "app_update_mode", "project_title_instructions"];
    let before = query(&service, json!({}), &keys).await;
    assert_eq!(
        row(&before, "project_title_instructions")["value"],
        "Legacy stored"
    );
    let body = edit_body(
        &before,
        json!({}),
        json!({"auto_pull":{"op":"reset_overrides","project_ids":[projects[0]["id"],projects[1]["id"]]},"app_update_mode":{"op":"set","value":"off"},"project_title_instructions":{"op":"set","value":"New title"}}),
    );
    let audit_before: i64 = db
        .query_row(
            "SELECT count(*) FROM audit_events WHERE action='settings.save'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let (code, error) = put(&service, "/api/settings/preferences", body.clone()).await;
    assert_eq!(code, 500, "{error}");
    let after = query(&service, json!({}), &keys).await;
    assert_eq!(before["rows"], after["rows"]);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM audit_events WHERE action='settings.save'",
            [],
            |row| row.get::<_, i64>(0)
        )
        .unwrap(),
        audit_before
    );
    assert_eq!(
        db.query_row(
            "SELECT value FROM settings WHERE key='server_settings'",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        settings.to_string()
    );
    db.execute_batch("DROP TRIGGER fail_scoped_delete").unwrap();
    let (code, result) = put(&service, "/api/settings/preferences", body).await;
    assert_eq!(code, 200, "{result}");
    let saved: Value = serde_json::from_str(
        &db.query_row(
            "SELECT value FROM settings WHERE key='server_settings'",
            [],
            |row| row.get::<_, String>(0),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(saved["future_field"]["keep"], true);
    assert_eq!(saved["title_instructions"], "New title");
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM settings WHERE key='pref:project_title_instructions'",
            [],
            |row| row.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    for malformed in [
        json!({"scope":null}),
        json!({"scope":{"selection":null}}),
        json!({"scope":{"selection":{"kind":"all_projects","extra":1}}}),
    ] {
        assert_eq!(
            service
                .send("/api/settings/preferences/query", malformed)
                .await
                .0,
            400
        );
    }
    let (code,error)=service.send("/api/settings/preferences/query",json!({"scope":{"selection":{"kind":"project_group","group_key":"removed"}},"keys":["auto_pull"]})).await;
    assert_eq!(code, 409, "{error}");
    assert_eq!(error["code"], "settings_scope_unavailable");
    drop(db);
    service.stop().await;
}

#[tokio::test]
async fn action_edits_preserve_each_checkout_list_and_fence_the_whole_group() {
    const KEY: &str = "default_project_scripts";
    let dir = TempDir::new();
    let (service, projects, scope) = fixture(&dir).await;
    let mut files = Vec::new();
    for (index, project) in projects.iter().enumerate() {
        let file = Path::new(project["path"].as_str().unwrap()).join("orbyn.json");
        let content = json!({"scripts":[{"name":format!("Local {index}"),"command":format!("echo checkout-{index}") }]}).to_string();
        std::fs::write(&file, &content).unwrap();
        files.push((file, content));
    }
    let initial = query(&service, scope.clone(), &[KEY]).await;
    assert_eq!(row(&initial, KEY)["mixed"], true);
    let add = json!({KEY:{"op":"add_project_script","script":{"name":"Shared","command":"echo shared","async":false,"run_on_worktree_create":true}}});
    let request = edit_body(&initial, scope.clone(), add);
    let (status, added) = put(&service, "/api/settings/preferences", request.clone()).await;
    assert_eq!(status, 200, "{added}");
    let shared_id = row(&added, KEY)["members"][0]["view"]["value"][1]["id"]
        .as_str()
        .expect("a saved action needs a stable identity")
        .to_owned();
    for member in row(&added, KEY)["members"].as_array().unwrap() {
        let scripts = member["view"]["value"].as_array().unwrap();
        assert_eq!(scripts.len(), 2);
        assert!(scripts[0]["name"].as_str().unwrap().starts_with("Local "));
        assert_eq!(scripts[1]["name"], "Shared");
        assert_eq!(scripts[1]["async"], false);
        assert_eq!(scripts[1]["id"], shared_id);
    }
    assert_eq!(
        put(&service, "/api/settings/preferences", request).await.0,
        409
    );
    // A duplicate in only one checkout aborts the entire operation.
    let duplicate = edit_body(
        &added,
        scope.clone(),
        json!({KEY:{"op":"add_project_script","script":{"name":"Local 0","command":"echo duplicate"}}}),
    );
    assert_eq!(
        put(&service, "/api/settings/preferences", duplicate)
            .await
            .0,
        400
    );
    let unchanged = query(&service, scope.clone(), &[KEY]).await;
    assert_eq!(row(&unchanged, KEY)["members"], row(&added, KEY)["members"]);
    let update = edit_body(
        &unchanged,
        scope.clone(),
        json!({KEY:{"op":"update_project_script","name":"Shared","script":{"name":"Renamed","command":"echo updated","async":false,"run_on_settle":true,"preview_url":"http://localhost:5173","auto_open_preview":true}}}),
    );
    let (status, updated) = put(&service, "/api/settings/preferences", update).await;
    assert_eq!(status, 200, "{updated}");
    for member in row(&updated, KEY)["members"].as_array().unwrap() {
        assert_eq!(member["view"]["value"][1]["name"], "Renamed");
        assert_eq!(member["view"]["value"][1]["command"], "echo updated");
        assert_eq!(member["view"]["value"][1]["async"], false);
        assert_eq!(member["view"]["value"][1]["auto_open_preview"], true);
        assert_eq!(member["view"]["value"][1]["id"], shared_id);
    }
    let change_identity = edit_body(
        &updated,
        scope.clone(),
        json!({KEY:{"op":"update_project_script","name":"Renamed","script":{"id":"different-identity","name":"Renamed","command":"echo rejected"}}}),
    );
    assert_eq!(
        put(&service, "/api/settings/preferences", change_identity)
            .await
            .0,
        400
    );
    let after_rejected_identity = query(&service, scope.clone(), &[KEY]).await;
    assert_eq!(
        row(&after_rejected_identity, KEY)["members"],
        row(&updated, KEY)["members"]
    );
    let remove = edit_body(
        &updated,
        scope.clone(),
        json!({KEY:{"op":"remove_project_script","name":"Renamed"}}),
    );
    let (status, removed) = put(&service, "/api/settings/preferences", remove).await;
    assert_eq!(status, 200, "{removed}");
    for member in row(&removed, KEY)["members"].as_array().unwrap() {
        assert_eq!(member["view"]["value"].as_array().unwrap().len(), 1);
        assert!(
            member["view"]["value"][0]["name"]
                .as_str()
                .unwrap()
                .starts_with("Local ")
        );
    }
    let partial = edit_body(
        &removed,
        scope.clone(),
        json!({KEY:{"op":"update_project_script","name":"Local 0","script":{"name":"Changed","command":"echo changed"}}}),
    );
    assert_eq!(
        put(&service, "/api/settings/preferences", partial).await.0,
        404
    );
    let after_partial = query(&service, scope.clone(), &[KEY]).await;
    assert_eq!(
        row(&after_partial, KEY)["members"],
        row(&removed, KEY)["members"]
    );
    let missing = edit_body(
        &removed,
        scope.clone(),
        json!({KEY:{"op":"remove_project_script","name":"Absent"}}),
    );
    assert_eq!(
        put(&service, "/api/settings/preferences", missing).await.0,
        404
    );
    let environment = query(&service, json!({}), &[KEY]).await;
    let global = edit_body(
        &environment,
        json!({}),
        json!({KEY:{"op":"add_project_script","script":{"name":"Environment","command":"echo environment"}}}),
    );
    let (status, global) = put(&service, "/api/settings/preferences", global).await;
    assert_eq!(status, 200, "{global}");
    assert_eq!(row(&global, KEY)["value"][0]["name"], "Environment");
    let still_local = query(&service, scope, &[KEY]).await;
    assert_eq!(
        row(&still_local, KEY)["members"],
        row(&removed, KEY)["members"]
    );
    let wrong = query(&service, json!({}), &["auto_pull"]).await;
    let wrong = edit_body(
        &wrong,
        json!({}),
        json!({"auto_pull":{"op":"add_project_script","script":{"name":"Wrong setting","command":"echo no"}}}),
    );
    assert_eq!(
        put(&service, "/api/settings/preferences", wrong).await.0,
        400
    );
    let first = projects[0]["id"].as_str().unwrap();
    assert_eq!(put(&service, &format!("/api/projects/{first}/preferences"), json!({"values":{KEY:[{"name":"Local 0","command":"echo before","forward_metadata":{"kept":true}}]}})).await.0, 200);
    let checkout = json!({"selection":{"kind":"checkout","group_key":still_local["catalog"]["selection"]["group_key"],"project_id":first}});
    let before = query(&service, checkout.clone(), &[KEY]).await;
    assert!(
        row(&before, KEY)["value"][0]["id"].is_string(),
        "the editor can bind a legacy action before saving it"
    );
    let legacy_read = service
        .json(&format!("/api/preferences?project_id={first}"))
        .await;
    let stored = legacy_read
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["key"] == KEY)
        .unwrap();
    assert!(
        stored["value"][0].get("id").is_none(),
        "reading identity does not backfill stored lists"
    );
    let update = edit_body(
        &before,
        checkout,
        json!({KEY:{"op":"update_project_script","name":"Local 0","script":{"name":"Local edited","command":"echo after"}}}),
    );
    let (status, updated) = put(&service, "/api/settings/preferences", update).await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(
        row(&updated, KEY)["value"][0]["forward_metadata"]["kept"],
        true
    );
    assert_eq!(row(&updated, KEY)["value"][0]["command"], "echo after");
    for (path, content) in files {
        assert_eq!(std::fs::read_to_string(path).unwrap(), content);
    }
}

#[tokio::test]
async fn distinct_action_ids_keep_similar_names_in_separate_real_terminals() {
    let dir = TempDir::new();
    let (service, projects, _) = fixture(&dir).await;
    let id = projects[0]["id"].as_str().unwrap();
    assert_eq!(
        service
            .send(&format!("/api/projects/{id}/trust"), json!({}))
            .await
            .0,
        200
    );
    assert_eq!(
        put(
            &service,
            &format!("/api/projects/{id}/preferences"),
            json!({"values":{"default_project_scripts":[
                {"id":"first-action","name":"Build one","command":"echo first-action-output"},
                {"id":"second-action","name":"Build-one","command":"echo second-action-output"}
            ]}})
        )
        .await
        .0,
        200
    );
    let (status, thread) = service
        .send(
            "/api/threads",
            json!({"project_id":id,"engine":"codex","title":"Action identity fixture"}),
        )
        .await;
    assert_eq!(status, 201, "{thread}");
    let base = format!("/api/threads/{}", thread["id"].as_str().unwrap());
    for invalid in [json!({}), json!({"id":"first-action", "name":"Build one"})] {
        assert_eq!(
            service.send(&format!("{base}/scripts"), invalid).await.0,
            400
        );
    }
    assert_eq!(
        service
            .send(&format!("{base}/scripts"), json!({"id":"unknown-action"}))
            .await
            .0,
        404
    );
    let available = service.json(&format!("{base}/scripts")).await;
    assert_eq!(available["scripts"][0]["id"], "first-action");
    assert_eq!(available["scripts"][1]["id"], "second-action");
    let (status, first) = service
        .send(&format!("{base}/scripts"), json!({"id":"first-action"}))
        .await;
    assert_eq!(status, 201, "{first}");
    let (status, second) = service
        .send(&format!("{base}/scripts"), json!({"id":"second-action"}))
        .await;
    assert_eq!(status, 201, "{second}");
    assert_ne!(
        first["id"], second["id"],
        "similar display names must not replace another action's process"
    );
    let terminals = service.json(&format!("{base}/terminals")).await;
    assert!(
        terminals
            .as_array()
            .unwrap()
            .iter()
            .any(|terminal| terminal["id"] == first["id"] && terminal["script"] == "Build one")
    );
    assert!(
        terminals
            .as_array()
            .unwrap()
            .iter()
            .any(|terminal| terminal["id"] == second["id"] && terminal["script"] == "Build-one")
    );
    for (terminal, expected) in [
        (&first, "first-action-output"),
        (&second, "second-action-output"),
    ] {
        let path = format!(
            "{base}/terminals/{}/scrollback",
            terminal["id"].as_str().unwrap()
        );
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let output = service.json(&path).await;
                if output["text"].as_str().unwrap().contains(expected) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("each real action retains its own output");
    }
    service.stop().await;
}

#[tokio::test]
async fn an_action_edit_is_audited_by_name_without_its_command() {
    const KEY: &str = "default_project_scripts";
    let dir = TempDir::new();
    let (service, projects, scope) = fixture(&dir).await;
    // A fresh database is created, not upgraded, so there is nothing to announce.
    assert!(
        service
            .json("/api/info")
            .await
            .get("database_upgrade")
            .is_none()
    );
    let environment = query(&service, json!({}), &[KEY]).await;
    let add = edit_body(
        &environment,
        json!({}),
        json!({KEY:{"op":"add_project_script","script":{"name":"Deploy","command":"deploy --marker=command-text-two"}}}),
    );
    let (status, body) = put(&service, "/api/settings/preferences", add).await;
    assert_eq!(status, 200, "{body}");
    let grouped = query(&service, scope.clone(), &[KEY]).await;
    let remove = edit_body(
        &grouped,
        scope,
        json!({KEY:{"op":"remove_project_script","name":"Deploy"}}),
    );
    let (status, body) = put(&service, "/api/settings/preferences", remove).await;
    assert_eq!(status, 200, "{body}");
    let audit = service.json("/api/audit?limit=200").await;
    let saved: Vec<&Value> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["action"] == "project.actions.save")
        .collect();
    let global = saved
        .iter()
        .find(|row| row["target"] == "all_projects")
        .expect("the environment list is audited");
    assert_eq!(global["detail"]["actions"][0]["name"], "Deploy");
    assert!(global["detail"]["actions"][0]["id"].is_string());
    for project in &projects {
        let row = saved
            .iter()
            .find(|row| row["target"] == project["id"])
            .expect("each checkout written is audited");
        assert_eq!(row["detail"]["actions"], json!([]));
    }
    assert!(!audit.to_string().contains("command-text-two"));
    service.stop().await;
}

#[tokio::test]
async fn agent_device_access_cannot_be_turned_on_through_the_scope_routes() {
    let dir = TempDir::new();
    let (service, projects, scope) = fixture(&dir).await;
    let all = query(&service, json!({}), &["enable_agent_device_access"]).await;
    assert_eq!(row(&all, "enable_agent_device_access")["value"], false);
    let (status, refused) = put(
        &service,
        "/api/settings/preferences",
        edit_body(
            &all,
            json!({}),
            json!({"enable_agent_device_access":{"op":"set","value":true}}),
        ),
    )
    .await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (400, Some("invalid_input")),
        "{refused}"
    );
    assert!(
        refused["message"]
            .as_str()
            .unwrap_or_default()
            .contains("keeps it off"),
        "{refused}"
    );
    let after = query(&service, json!({}), &["enable_agent_device_access"]).await;
    assert_eq!(row(&after, "enable_agent_device_access")["value"], false);
    // The single-project route is the same refusal, and it writes no override.
    let id = projects[0]["id"].as_str().unwrap();
    let (status, refused) = put(
        &service,
        &format!("/api/projects/{id}/preferences"),
        json!({"values":{"enable_agent_device_access":true}}),
    )
    .await;
    assert_eq!(status, 400, "{refused}");
    let project = query(&service, scope, &["enable_agent_device_access"]).await;
    assert_eq!(row(&project, "enable_agent_device_access")["value"], false);
    assert_eq!(
        row(&project, "enable_agent_device_access")["overrides"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    service.stop().await;
}
