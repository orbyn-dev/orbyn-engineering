use serde_json::json;

use super::has_effect;
use super::tests::McpTestWorld;
use super::tests::forge_support::issue_world;

struct SemEnvGuard {
    key: &'static str,
    prev: Option<std::ffi::OsString>,
}

impl SemEnvGuard {
    fn set(key: &'static str, value: &std::ffi::OsStr) -> Self {
        let prev = std::env::var_os(key);
        // SAFETY: callers hold `crate::vcs::sem::tests::ENV_LOCK` for the duration of the guard.
        unsafe { std::env::set_var(key, value) };
        Self { key, prev }
    }
}

impl Drop for SemEnvGuard {
    fn drop(&mut self) {
        // SAFETY: callers hold `crate::vcs::sem::tests::ENV_LOCK` for the duration of the guard.
        unsafe {
            match &self.prev {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }
}

#[tokio::test]
async fn sem_tools_are_listed_read_only_and_reject_path_escape() {
    let w = issue_world(false).await;
    let listed = w.tool_names().await;
    for name in ["sem_find", "sem_diff", "sem_impact", "sem_certify"] {
        assert!(
            listed.iter().any(|n| n == name),
            "{name} missing from tools/list"
        );
        assert!(!has_effect(name), "{name} must remain read-only");
    }

    for (name, args) in [
        ("sem_find", json!({ "query": "alpha", "file": "../secret" })),
        (
            "sem_impact",
            json!({ "target": "alpha", "file": "../secret" }),
        ),
    ] {
        let (msg, error) = w.call_text(name, args).await;
        assert!(error, "{name} should reject path escape: {msg}");
    }

    let (bad_mode, error) = w
        .call_text("sem_find", json!({ "query": "alpha", "mode": "bogus" }))
        .await;
    assert!(error, "invalid sem_find mode should fail: {bad_mode}");
}

#[tokio::test]
async fn sem_tools_fall_back_when_missing_and_run_in_bound_checkout() {
    let _env_lock = crate::vcs::sem::tests::ENV_LOCK.lock().await;
    let w = issue_world(false).await;

    let missing_bin = w._dir.path().join("missing-sem");
    {
        let _guard = SemEnvGuard::set("ORBYN_SEM_BIN", missing_bin.as_os_str());
        for (name, args) in [
            ("sem_find", json!({ "query": "alpha" })),
            ("sem_diff", json!({})),
            ("sem_impact", json!({ "target": "alpha" })),
            ("sem_certify", json!({})),
        ] {
            let (answer, error) = w.call_json(name, args).await;
            assert!(!error, "{name} fallback failed: {answer}");
            assert_eq!(answer["available"], false, "{name}: {answer}");
            assert_eq!(answer["local_only"], true, "{name}: {answer}");
            assert!(
                answer["fallback_reason"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty()),
                "{name}: {answer}"
            );
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        use std::path::Path;

        use orbyn_contracts::PermissionMode;
        use serde_json::Value;

        use crate::governance::approvals::RunScope;
        use crate::tools::mcp::McpBinding;

        let wt = w._dir.path().join("wt");
        std::fs::create_dir_all(wt.join("src")).unwrap();
        std::fs::write(wt.join("src/lib.rs"), "pub fn alpha() {}\n").unwrap();
        let marker = w._dir.path().join("pwd.log");
        let script = w._dir.path().join("fake-sem");
        std::fs::write(
            &script,
            format!(
                concat!(
                    "#!/bin/sh\n",
                    "pwd > \"{}\"\n",
                    "case \"$1\" in\n",
                    "  find) echo '[{{\"entity\":{{\"id\":\"id1\",\"name\":\"alpha\",\"type\":\"function\",\"file\":\"src/lib.rs\",\"start_line\":1,\"end_line\":1}},\"related\":[{{\"id\":\"id2\",\"name\":\"caller\",\"type\":\"function\",\"file\":\"src/caller.rs\"}}]}}]' ;;\n",
                    "  diff) echo '{{\"summary\":{{\"fileCount\":1,\"added\":1,\"total\":1}},\"changes\":[{{\"entityId\":\"e1\",\"changeType\":\"added\",\"entityType\":\"function\",\"entityName\":\"alpha\",\"filePath\":\"src/lib.rs\",\"startLine\":1,\"endLine\":1}}]}}' ;;\n",
                    "  impact) echo '{{\"dependents\":[{{\"entityId\":\"d1\",\"name\":\"caller\",\"type\":\"function\",\"file\":\"src/caller.rs\",\"lines\":[1,2]}}],\"tests\":[\"tests/alpha_test.rs\"]}}' ;;\n",
                    "  certify) echo '{{\"summary\":{{\"filesChanged\":1,\"added\":1,\"entitiesChanged\":1}},\"entities\":[{{\"entityId\":\"e1\",\"changeType\":\"added\",\"type\":\"function\",\"name\":\"alpha\",\"file\":\"src/lib.rs\",\"lines\":[1,1]}}],\"untouchedCallers\":[{{\"entity\":\"old_caller\",\"type\":\"function\",\"file\":\"src/old.rs\",\"line\":9}}],\"affectedTests\":[\"tests/alpha_test.rs\"]}}' ;;\n",
                    "  *) exit 1 ;;\n",
                    "esac\n"
                ),
                marker.display()
            ),
        )
        .unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let _guard = SemEnvGuard::set("ORBYN_SEM_BIN", script.as_os_str());
        let wt_token = w
            .core
            .mcp
            .register(McpBinding {
                scope: RunScope {
                    run_id: "run-sem-wt".into(),
                    thread_id: w.thread.clone(),
                    project_id: w.core.store.thread(&w.thread).unwrap().project_id,
                    engine: "alpha".into(),
                    family: "alpha".into(),
                    write_scope: Some(crate::governance::approvals::WriteScope {
                        checkout: wt.clone(),
                        engine_cwd: w._dir.path().to_path_buf(),
                        excluded: Vec::new(),
                        data_dir: None,
                    }),
                    mode: PermissionMode::Supervised,
                },
                permission_prompt: false,
                skills: Vec::new(),
            })
            .unwrap();

        let call_wt = |name: &'static str, args: Value| {
            let core = w.core.clone();
            let token = wt_token.clone();
            async move {
                let msg = json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": { "name": name, "arguments": args }
                });
                let reply = core.mcp.handle(&token, &msg).await.unwrap().unwrap();
                let is_err =
                    reply["result"]["isError"] == json!(true) || reply.get("error").is_some();
                let text = reply["result"]["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                let parsed: Value = serde_json::from_str(&text).unwrap();
                (parsed, is_err)
            }
        };

        let (find_res, err) = call_wt(
            "sem_find",
            json!({ "query": "alpha", "mode": "callers", "file": "src/lib.rs" }),
        )
        .await;
        assert!(!err, "{find_res}");
        assert_eq!(find_res["available"], true);
        assert_eq!(find_res["matches"][0]["related"][0]["name"], "caller");
        let observed_pwd = std::fs::read_to_string(&marker).unwrap();
        assert_eq!(
            crate::util::canonicalize(Path::new(observed_pwd.trim())).unwrap(),
            crate::util::canonicalize(&wt).unwrap()
        );

        let (diff_res, err) = call_wt("sem_diff", json!({ "staged": true })).await;
        assert!(!err, "{diff_res}");
        assert_eq!(diff_res["available"], true);
        assert_eq!(diff_res["staged"], true);
        assert_eq!(diff_res["changes"][0]["entity_name"], "alpha");

        // The MCP sem_impact tool is a live producer: its affected files mark a matching
        // watched feature at risk through the same maintenance transition.
        let project_id = w.core.store.thread(&w.thread).unwrap().project_id;
        let bound_paths = vec!["src/caller.rs".to_owned()];
        let ts = crate::util::now();
        w.core
            .store
            .upsert_crew_feature_health(crate::store::crew_maintenance::RegisterFeatureParams {
                id: "feat-sem-wiring",
                project_id: &project_id,
                feature_key: "alpha-caller",
                title: "Alpha caller",
                health_state: orbyn_contracts::FeatureHealthState::Verified,
                bound_decision_ids: &[],
                bound_check_ids: &[],
                bound_paths: &bound_paths,
                bound_design_frames: &[],
                verified_revision: Some("rev-sem"),
                watcher_enabled: true,
                evidence_uri: Some("artifact://sem"),
                now_ts: &ts,
            })
            .unwrap();
        let (impact_res, err) = call_wt(
            "sem_impact",
            json!({ "target": "alpha", "file": "src/lib.rs", "tests": true }),
        )
        .await;
        assert!(!err, "{impact_res}");
        assert_eq!(impact_res["available"], true);
        assert_eq!(impact_res["tests_only"], true);
        assert_eq!(
            impact_res["affected_tests"][0]["name"],
            "tests/alpha_test.rs"
        );
        assert_eq!(
            impact_res["affected_files"],
            json!(["src/caller.rs", "tests/alpha_test.rs"])
        );
        assert_eq!(
            w.core
                .store
                .get_crew_feature_health(&project_id, "feat-sem-wiring")
                .unwrap()
                .health_state,
            orbyn_contracts::FeatureHealthState::AtRisk
        );

        let (certify_res, err) = call_wt("sem_certify", json!({})).await;
        assert!(!err, "{certify_res}");
        assert_eq!(certify_res["available"], true);
        assert_eq!(certify_res["range"], "HEAD~1..HEAD");
        assert_eq!(certify_res["untouched_callers"][0]["name"], "old_caller");
    }
}
