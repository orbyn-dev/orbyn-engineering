//! K8-a: start-of-run instruction scope hints and next-attempt re-resolution.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tokio::sync::Notify;

use crate::store::Snapshot;

use super::*;

fn thread_custom_events(core: &Core, thread_id: &str, name: &str) -> Vec<Value> {
    core.store
        .events_after(thread_id, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|record| match record.event {
            AgUiEvent::Custom {
                name: event_name,
                value,
            } if event_name == name => Some(value),
            _ => None,
        })
        .collect()
}

fn capture_script(seen: Arc<Mutex<Vec<RunSpec>>>) -> Script {
    Arc::new(move |spec: RunSpec, events, _| {
        seen.lock().unwrap().push(spec.clone());
        tokio::spawn(async move {
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    })
}

fn instruction_source<'a>(event: &'a Value, path: &str) -> &'a Value {
    event["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["kind"] == "instruction" && source["path"] == path)
        .unwrap_or_else(|| panic!("no instruction source {path}: {event}"))
}

#[tokio::test]
async fn an_ordinary_run_resolves_nested_instructions_from_a_previous_changed_path() {
    let seen = Arc::new(Mutex::new(Vec::<RunSpec>::new()));
    let f = fixture(capture_script(seen.clone())).await;
    let checkout = PathBuf::from(&f.core.store.thread(&f.thread).unwrap().cwd);
    std::fs::create_dir_all(checkout.join("src")).unwrap();
    std::fs::write(checkout.join("src/AGENTS.md"), "nested src rule\n").unwrap();
    std::fs::write(checkout.join("src/lib.rs"), "fn main() {}\n").unwrap();

    // First ordinary attempt: no earlier changed path, so only root instructions resolve.
    let first = f.core.runs.admit(&f.thread, "first", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    let limits = (32, 4096);
    f.core
        .store
        .record_change(&first.id, "src/lib.rs", Snapshot::Absent, false, limits)
        .unwrap();
    f.core
        .store
        .record_change(
            &first.id,
            "src/lib.rs",
            Snapshot::Stored(b"changed".to_vec()),
            true,
            limits,
        )
        .unwrap();

    // Second attempt: `src/lib.rs` was observed changed on the previous run.
    let second = f.core.runs.admit(&f.thread, "second", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &second.id).await,
        RunState::Completed
    );

    let specs = seen.lock().unwrap();
    assert_eq!(specs.len(), 2);
    assert!(
        !specs[0].context.contains("src/AGENTS.md"),
        "first attempt had no src scope: {}",
        specs[0].context
    );
    assert!(
        specs[1].context.contains("path=\"src/AGENTS.md\""),
        "second attempt should include the nested file: {}",
        specs[1].context
    );
    assert!(
        specs[1].context.contains("scope=\"src\""),
        "second attempt should name the src scope: {}",
        specs[1].context
    );

    let injections = thread_custom_events(&f.core, &f.thread, "context.injection");
    let second_record = injections
        .iter()
        .find(|value| value["attempt"] == second.id.as_str())
        .unwrap_or_else(|| panic!("no context.injection for the second attempt: {injections:?}"));
    assert_eq!(
        second_record["instructions"]["scope_hints"],
        json!(["src"]),
        "the resolved hint list is recorded: {second_record}"
    );
    let nested = instruction_source(second_record, "src/AGENTS.md");
    assert_eq!(nested["scope"], "src");
    assert_eq!(nested["evidence"], "included_by_orbyn");
    assert_eq!(nested["included"], true);
    assert!(
        second_record["instructions"]["added"]
            .as_array()
            .unwrap()
            .iter()
            .any(|path| path == "src/AGENTS.md"),
        "the nested instruction is reported as added: {second_record}"
    );
    assert!(!second_record.to_string().contains("nested src rule"));
}

#[tokio::test]
async fn a_mid_run_scope_change_is_not_injected_into_the_running_attempt_and_is_resolved_next() {
    let seen = Arc::new(Mutex::new(Vec::<RunSpec>::new()));
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let script: Script = {
        let seen = seen.clone();
        let entered = entered.clone();
        let release = release.clone();
        Arc::new(move |spec: RunSpec, events, _| {
            seen.lock().unwrap().push(spec.clone());
            let entered = entered.clone();
            let release = release.clone();
            let first = spec.user_prompt == "first";
            tokio::spawn(async move {
                if first {
                    entered.notify_one();
                    release.notified().await;
                }
                let _ = events
                    .send(text(if first { "first done" } else { "second done" }))
                    .await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    let checkout = PathBuf::from(&f.core.store.thread(&f.thread).unwrap().cwd);
    std::fs::create_dir_all(checkout.join("early")).unwrap();
    std::fs::write(checkout.join("early/AGENTS.md"), "early rule\n").unwrap();

    // The first attempt starts with its context already fixed.
    let first = f.core.runs.admit(&f.thread, "first", "t").unwrap();
    await_signal("the first run to enter its script", &entered).await;

    // Mid-run: a new scope directory and a changed path appear while the attempt runs.
    std::fs::create_dir_all(checkout.join("late")).unwrap();
    std::fs::write(checkout.join("late/AGENTS.md"), "late rule\n").unwrap();
    let limits = (32, 4096);
    f.core
        .store
        .record_change(
            &first.id,
            "late/feature.rs",
            Snapshot::Absent,
            false,
            limits,
        )
        .unwrap();
    f.core
        .store
        .record_change(
            &first.id,
            "late/feature.rs",
            Snapshot::Stored(b"late".to_vec()),
            true,
            limits,
        )
        .unwrap();
    release.notify_one();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );

    // The next attempt resolves the new scope; the running attempt did not gain it.
    let second = f.core.runs.admit(&f.thread, "second", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &second.id).await,
        RunState::Completed
    );
    let specs = seen.lock().unwrap();
    assert_eq!(specs.len(), 2);
    assert_eq!(
        specs[0].user_prompt, "first",
        "the running prompt is not rewritten"
    );
    assert!(
        !specs[0].context.contains("late/AGENTS.md"),
        "the running attempt keeps its start context: {}",
        specs[0].context
    );
    assert!(
        specs[1].context.contains("path=\"late/AGENTS.md\""),
        "the next attempt resolves the expanded scope: {}",
        specs[1].context
    );
    let injections = thread_custom_events(&f.core, &f.thread, "context.injection");
    let second_record = injections
        .iter()
        .find(|value| value["attempt"] == second.id.as_str())
        .unwrap();
    assert_eq!(
        second_record["instructions"]["scope_hints"],
        json!(["late"])
    );
    assert!(
        second_record["instructions"]["added"]
            .as_array()
            .unwrap()
            .iter()
            .any(|path| path == "late/AGENTS.md"),
        "the next attempt reports the new file: {second_record}"
    );
    let first_record = injections
        .iter()
        .find(|value| value["attempt"] == first.id.as_str())
        .unwrap();
    assert_eq!(first_record["instructions"]["scope_hints"], json!([]));
}

#[cfg(unix)]
#[tokio::test]
async fn a_warmed_next_turn_still_resolves_and_records_scope_hints_at_actual_start() {
    let seen = Arc::new(Mutex::new(Vec::<RunSpec>::new()));
    let f = fixture_full(
        capture_script(seen.clone()),
        "echo updated",
        Duration::from_secs(30),
        None,
        capabilities(),
        true,
    )
    .await;
    f.core
        .set_preferences(
            None,
            &std::collections::BTreeMap::from([("warm_next_turn".into(), json!(true))]),
        )
        .unwrap();
    let checkout = PathBuf::from(&f.core.store.thread(&f.thread).unwrap().cwd);
    std::fs::create_dir_all(checkout.join("src")).unwrap();
    std::fs::write(checkout.join("src/AGENTS.md"), "nested src rule\n").unwrap();
    std::fs::write(checkout.join("src/lib.rs"), "fn main() {}\n").unwrap();

    let first = f.core.runs.admit(&f.thread, "first", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    let limits = (32, 4096);
    f.core
        .store
        .record_change(&first.id, "src/lib.rs", Snapshot::Absent, false, limits)
        .unwrap();
    f.core
        .store
        .record_change(
            &first.id,
            "src/lib.rs",
            Snapshot::Stored(b"changed".to_vec()),
            true,
            limits,
        )
        .unwrap();
    // The next turn's process is warmed ahead; the adopting run still records its own start.
    crate::testing::poll_until(Duration::from_secs(30), || {
        f.core.engines.has_warm(&f.thread).then_some(())
    })
    .await
    .expect("the next turn's process should be warmed");

    let second = f.core.runs.admit(&f.thread, "second", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &second.id).await,
        RunState::Completed
    );
    // Copy what the assertions need and drop the guard before the async shutdown.
    let warmed_context = {
        let specs = seen.lock().unwrap();
        assert_eq!(specs.len(), 2);
        specs[1].context.clone()
    };
    assert!(
        warmed_context.contains("path=\"src/AGENTS.md\""),
        "the warmed turn's actual start should include the nested file: {}",
        warmed_context
    );
    let injections = thread_custom_events(&f.core, &f.thread, "context.injection");
    let second_record = injections
        .iter()
        .find(|value| value["attempt"] == second.id.as_str())
        .expect("the warmed run records context.injection at its start");
    assert_eq!(second_record["instructions"]["scope_hints"], json!(["src"]));
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_provider_cannot_forge_the_instructions_read_event() {
    let f = fixture(Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(
                    AgUiEvent::Custom {
                        name: "instructions.read".into(),
                        value: serde_json::json!({ "forged": true }),
                    }
                    .into(),
                )
                .await;
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    }))
    .await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let events = f.core.store.events_after(&f.thread, 0, 500).unwrap();
    assert!(
        events.iter().all(|row| !matches!(&row.event,
            AgUiEvent::Custom { name, .. } if name == "instructions.read")),
        "only the MCP tool's service event may record an instruction read"
    );
}
