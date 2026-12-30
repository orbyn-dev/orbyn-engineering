//! Git history shared by replay and voice ownership scenarios.
use super::super::hooks::{REDIAL_TEST, VOICE_SOURCE};
use super::{PilotEnv, commit_file};
use crate::testing::run_git;
use orbyn_contracts::RecordDecisionRequest;
use serde_json::json;
use std::fs;
use std::path::Path;

pub(in super::super) fn setup_cache_history_and_decision(
    env: &PilotEnv,
) -> (String, String, String) {
    let dir = &env.project_dir;
    commit_file(dir, "pipeline.rs", "fn r() {\n init();\n}\n", "base-pipe");
    let cache_c = commit_file(dir, "cache.rs", "fn get() -> i32 { 1 }\n", "add-cache");
    commit_file(dir, "search.rs", "fn q() -> bool { true }\n", "add-search");
    if dir.join(VOICE_SOURCE).is_file() {
        stage_redial_fixture(dir, true);
    }
    let head = commit_file(
        dir,
        "cache.rs",
        "fn get() -> i32 { 2 }\nfn export() -> i32 { get() }\n",
        "add-export",
    );
    let req: RecordDecisionRequest = serde_json::from_value(json!({
        "domain": "caching",
        "settingKey": "read_cache_ttl",
        "title": "Cache reads while upstream limit is 100 req/min",
        "ruleSummary": "Cache reads locally",
        "choiceKind": "cache",
        "rationale": "Upstream ceiling 100 req/min",
        "sourceKind": "person_direct",
        "sourceRefId": "ADR-042",
        "originRevision": head,
        "scopes": [{ "scopeKind": "repo_path", "scopeValue": "cache.rs" }]
    }))
    .unwrap();
    let dec = env.core.crew_record_decision(&env.project, req).unwrap();
    (cache_c, head, dec.id)
}

// Replay the guard and regression against today's files, including later edits.
pub(super) fn stage_redial_fixture(dir: &Path, fixed: bool) {
    let mut source = include_str!("../../../plugins/voice/live/session.rs").replace("\r\n", "\n");
    let mut regression =
        include_str!("../../../plugins/voice/live_hybrid_router/playback_tests.rs")
            .replace("\r\n", "\n");
    if !fixed {
        let start = source
            .find("    pub(in crate::plugins::voice) fn finish_session(")
            .unwrap();
        let end = source
            .find("    /// Returns a snapshot of live talker status")
            .unwrap();
        source.replace_range(start..end, "");
        regression = regression
            .replace(
                "    let first_id = start().await.unwrap().session_id.unwrap();",
                "    start().await.unwrap();",
            )
            .replace("    let late_driver = Arc::clone(&old);\n", "");
        let start = regression.find("    // Model the old event task").unwrap();
        let end = regression.find("    drop(held);").unwrap();
        regression.replace_range(start..end, "");
    }
    for (path, content) in [(VOICE_SOURCE, source), (REDIAL_TEST, regression)] {
        fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        fs::write(dir.join(path), content).unwrap();
        run_git(dir, &["add", path]);
    }
}
