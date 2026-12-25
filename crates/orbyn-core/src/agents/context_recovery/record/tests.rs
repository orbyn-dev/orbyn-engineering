use super::*;

fn route() -> CompactionRoute {
    CompactionRoute::native_auto("claude-cli")
}

fn observation(code: RecoveryCode, episode: Option<&'static str>) -> Value {
    let route = route();
    payload(&Observation {
        thread: "t1",
        run: Some("r1"),
        generation: "session:claude:s1",
        episode,
        route: &route,
        owner: owner_label_for(code, &route),
        code,
        compaction: u8::from(matches!(
            code,
            RecoveryCode::NativeCompacted
                | RecoveryCode::NativeCompactionFailed
                | RecoveryCode::HostCompactionFailed
                | RecoveryCode::ManualCompactionFailed
        )),
    })
}

#[test]
fn records_carry_closed_values_and_round_trip() {
    let value = observation(RecoveryCode::NativeCompacted, Some("compaction:9"));
    let record = parse_record(&value).unwrap();
    assert_eq!(record.code, RecoveryCode::NativeCompacted);
    assert_eq!(record.route_owner, CompactionOwner::NativeAuto);
    assert_eq!(record.owner, OwnerLabel::Native);
    assert_eq!(record.route_version, "claude-cli");
    assert_eq!(record.generation, "session:claude:s1");
    assert_eq!(record.episode.as_deref(), Some("compaction:9"));
    assert!(record.after_compaction && record.compaction == 1 && record.retry == 0);
    let manual = observation(RecoveryCode::ManualCompactionRecorded, None);
    let manual = parse_record(&manual).unwrap();
    assert_eq!(manual.owner, OwnerLabel::Manual);
    assert!(!manual.after_compaction);
    let unsupported = payload(&Observation {
        thread: "t1",
        run: None,
        generation: "thread:t1",
        episode: None,
        route: &CompactionRoute::unsupported(),
        owner: OwnerLabel::Unsupported,
        code: RecoveryCode::UnsupportedRoute,
        compaction: 0,
    });
    let record = parse_record(&unsupported).unwrap();
    assert_eq!(record.owner, OwnerLabel::Unsupported);
    assert_eq!(record.route_owner, CompactionOwner::Unsupported);
    assert_eq!(record.generation, "thread:t1");
}

#[test]
fn unknown_codes_and_malformed_closed_values_fail_parsing() {
    let valid = observation(RecoveryCode::NativeCompacted, Some("compaction:9"));
    let mut unknown = valid.clone();
    unknown["code"] = json!("future_code");
    assert!(parse_record(&unknown).is_none());
    let mut bad_route = valid.clone();
    bad_route["routeOwner"] = json!("someone_else");
    assert!(parse_record(&bad_route).is_none());
    let mut bad_owner = valid.clone();
    bad_owner["owner"] = json!("robot");
    assert!(parse_record(&bad_owner).is_none());
    let mut bad_attempt = valid.clone();
    bad_attempt["attempt"] = json!({"compaction": 2, "retry": 0});
    assert!(parse_record(&bad_attempt).is_none());
    let mut bad_retry = valid.clone();
    bad_retry["attempt"] = json!({"compaction": 1, "retry": 1});
    assert!(parse_record(&bad_retry).is_none());
    let mut bad_schema = valid.clone();
    bad_schema["schema"] = json!(2);
    assert!(parse_record(&bad_schema).is_none());
    let mut bad_episode = valid.clone();
    bad_episode["episode"] = json!("not-an-episode");
    assert!(parse_record(&bad_episode).is_none());
}

#[test]
fn tracker_collapses_duplicate_terminal_events_for_one_episode() {
    let mut tracker = RecoveryTracker::default();
    let first = json!({"trigger": "auto", "afterTokens": 10});
    assert!(!tracker.terminal(None, &first));
    assert!(tracker.terminal(None, &first));
    assert!(!tracker.terminal(None, &json!({"trigger": "auto", "afterTokens": 11})));
    // A new compacting marker opens the next episode even when the payload repeats.
    tracker.on_compacting();
    assert!(!tracker.terminal(None, &first));
    // A provider compaction id is the episode identity when present.
    let mut tracker = RecoveryTracker::default();
    assert!(!tracker.terminal(Some("comp-1"), &json!({"trigger": "auto"})));
    assert!(tracker.terminal(Some("comp-1"), &json!({"trigger": "manual"})));
    assert!(!tracker.terminal(Some("comp-2"), &json!({"trigger": "auto"})));
    // An id-bearing row followed by an id-less row is not provably the same episode: not collapsed.
    let mut tracker = RecoveryTracker::default();
    assert!(!tracker.terminal(Some("comp-3"), &json!({"trigger": "auto"})));
    assert!(!tracker.terminal(None, &json!({"trigger": "auto"})));
}

#[test]
fn failure_codes_distinguish_owner_manual_and_unsupported() {
    let native = CompactionRoute::native_auto("claude-cli");
    let host = CompactionRoute::host_triggered("kiro-extension");
    let generic = CompactionRoute::opencode(None);
    assert_eq!(
        failure_code(
            &native,
            &json!({"trigger": "auto", "message": "boom"}),
            false
        ),
        RecoveryCode::NativeCompactionFailed
    );
    assert_eq!(
        failure_code(
            &native,
            &json!({"trigger": "manual", "message": "boom"}),
            true
        ),
        RecoveryCode::ManualCompactionFailed
    );
    assert_eq!(
        failure_code(&host, &json!({"trigger": "auto", "message": "boom"}), false),
        RecoveryCode::HostCompactionFailed
    );
    assert_eq!(
        failure_code(
            &host,
            &json!({"trigger": "manual", "message": "boom"}),
            true
        ),
        RecoveryCode::ManualCompactionFailed
    );
    assert_eq!(
        failure_code(
            &generic,
            &json!({"trigger": "manual", "message": UNSUPPORTED_COMPACT_MESSAGE}),
            true
        ),
        RecoveryCode::UnsupportedRoute
    );
    assert_eq!(
        failure_code(
            &host,
            &json!({"trigger": "manual", "message": UNSUPPORTED_KIRO_COMPACT_MESSAGE}),
            true
        ),
        RecoveryCode::UnsupportedRoute
    );
    // A missing trigger falls back to whether the run was an explicit manual request.
    assert_eq!(
        failure_code(&native, &json!({"message": "boom"}), true),
        RecoveryCode::ManualCompactionFailed
    );
    assert_eq!(
        failure_code(&host, &json!({"message": "boom"}), false),
        RecoveryCode::HostCompactionFailed
    );
}

#[test]
fn failure_codes_round_trip_with_their_owner_labels() {
    for (route, code, owner) in [
        (
            CompactionRoute::host_triggered("kiro-extension"),
            RecoveryCode::HostCompactionFailed,
            OwnerLabel::Host,
        ),
        (
            CompactionRoute::native_auto("claude-cli"),
            RecoveryCode::ManualCompactionFailed,
            OwnerLabel::Manual,
        ),
    ] {
        let value = payload(&Observation {
            thread: "t1",
            run: Some("r1"),
            generation: "session:claude:s1",
            episode: Some("compaction:7"),
            route: &route,
            owner: owner_label_for(code, &route),
            code,
            compaction: 1,
        });
        let record = parse_record(&value).unwrap();
        assert_eq!(record.code, code);
        assert_eq!(record.owner, owner);
        assert_eq!(record.route_owner, route.owner);
        assert!(!record.after_compaction);
        assert_eq!((record.compaction, record.retry), (1, 0));
        assert_eq!(record.code.as_str(), code.as_str());
    }
}

#[test]
fn generation_key_includes_engine_and_escapes_components() {
    assert_eq!(
        generation_for("claude", "t1", Some("s1"), Some("r1")),
        "session:claude:s1"
    );
    assert_ne!(
        generation_for("claude", "t1", Some("s1"), Some("r1")),
        generation_for("codex", "t1", Some("s1"), Some("r1")),
        "the same session id under another engine is another generation"
    );
    assert_eq!(
        generation_for("claude", "t1", None, Some("r1")),
        "fresh:claude:r1"
    );
    assert_eq!(
        generation_for("claude", "t1", None, None),
        "thread:claude:t1"
    );
    assert_eq!(
        generation_for("eng:1", "t:1", Some("a:b%c"), None),
        "session:eng%3A1:a%3Ab%25c"
    );
}

#[test]
fn observe_start_propagates_store_error_and_recovery_checks_fail_closed() {
    use crate::agents::context_recovery::{host_attempt_spent, retry_used, run_recovery_facts};
    use crate::store::{NewProject, NewThread, Store};
    use crate::testing::TempDir;

    let dir = TempDir::new();
    let db_path = dir.path().join("s.sqlite3");
    let store = Store::open(&db_path, "test").unwrap();
    let project = store
        .add_project(NewProject {
            path: dir.path().to_str().unwrap(),
            name: "p",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id,
            title: "t".into(),
            engine: "claude".into(),
            model: None,
            cwd: dir.path().to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    // Dropping the `thread_events` table causes store event-window reads to fail: recovery facts
    // must fail closed (`acted = true`) and spent-attempt/retry checks must fail closed (`true`).
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch("DROP TABLE thread_events").unwrap();

    assert!(
        run_recovery_facts(&store, &thread.id, "run-1").acted,
        "run_recovery_facts must fail closed as acted on DB read failure"
    );
    assert!(
        host_attempt_spent(&store, &thread.id, "session:claude:s1"),
        "host_attempt_spent must fail closed on DB read failure"
    );
    assert!(
        retry_used(&store, &thread.id, "session:claude:s1"),
        "retry_used must fail closed on DB read failure"
    );

    // Dropping `threads` makes store.thread / store.engine_session fail: observe_start and
    // current_generation must propagate Err.
    conn.execute_batch("DROP TABLE threads").unwrap();
    let err = observe_start(&store, &thread, "run-1", &route())
        .expect_err("observe_start must propagate engine_session store failure");
    assert!(
        matches!(err, crate::error::CoreError::Store(_)),
        "expected store error, got {err:?}"
    );

    let err = current_generation(&store, &thread.id, Some("run-1"))
        .expect_err("current_generation must propagate store failure instead of returning unknown");
    assert!(
        matches!(err, crate::error::CoreError::Store(_)),
        "expected store error, got {err:?}"
    );
}

#[test]
fn observe_terminal_propagates_store_error_instead_of_recording_stale() {
    use crate::store::{NewProject, NewThread, Store};
    use crate::testing::TempDir;

    let dir = TempDir::new();
    let db_path = dir.path().join("s.sqlite3");
    let store = Store::open(&db_path, "test").unwrap();
    let project = store
        .add_project(NewProject {
            path: dir.path().to_str().unwrap(),
            name: "p",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id,
            title: "t".into(),
            engine: "claude".into(),
            model: None,
            cwd: dir.path().to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    // Dropping `pull_watches` breaks `store.thread()` (hydrated_select) while leaving `threads`
    // and `thread_events` intact. Pre-fix, `current_generation` swallowed the store error into
    // `fresh:unknown:run-1` and `observe_terminal` wrote a false `StaleGeneration` row and
    // returned `Ok(TerminalOutcome::Stale)`.
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch("DROP TABLE pull_watches").unwrap();

    let err = current_generation(&store, &thread.id, Some("run-1"))
        .expect_err("current_generation must propagate store.thread failure");
    assert!(
        matches!(err, crate::error::CoreError::Store(_)),
        "expected store error, got {err:?}"
    );

    let mut tracker = RecoveryTracker::default();
    let err = observe_terminal(
        &store,
        &thread,
        "run-1",
        "fresh:claude:run-1",
        &route(),
        &mut tracker,
        RecoveryCode::NativeCompacted,
        1,
        &json!({"trigger": "auto"}),
    )
    .expect_err("observe_terminal must propagate store failure instead of recording Stale");
    assert!(
        matches!(err, crate::error::CoreError::Store(_)),
        "expected store error, got {err:?}"
    );
    assert!(
        latest_record(&store, &thread.id).is_none(),
        "observe_terminal must not append a false stale_generation event on DB error"
    );
}
