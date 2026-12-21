use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    AgUiEvent, CreateThread, CustomEngine, EngineTier, PermissionMode, RunState,
};
use orbyn_harness::{ModelChunk, ScriptStep, ScriptedModel, TurnLimits};

use super::{SCRIPTED_HARNESS_ID, ScriptedHarnessDriver, translate_run_spec};
use crate::Core;
use crate::agents::driver::{RunKind, RunSpec};
use crate::agents::engines::EngineConfig;
use crate::app::CoreConfig;
use crate::testing::{TempDir, poll_until};

const NO_REPLY_ERROR: &str =
    "No reply: the engine finished without answering. Send your message again.";

struct HarnessFixture {
    core: Core,
    thread: String,
    _dir: TempDir,
}

async fn setup_fixture(driver: Option<ScriptedHarnessDriver>) -> HarnessFixture {
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    if driver.is_none() {
        config.engines.harness_scripted_test = true;
    }
    let core = Core::open(config).expect("core opens");
    if let Some(driver) = driver {
        core.engines.register(Arc::new(driver));
    }
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .expect("workspace setup");
    let project = core
        .new_project("harness-project", false, None)
        .await
        .expect("project created");
    core.store
        .trust_project(&project.id, "t")
        .expect("project trusted");
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id),
            engine: SCRIPTED_HARNESS_ID.into(),
            model: None,
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            branch_name_seed: None,
            effort: None,
            options: BTreeMap::new(),
        })
        .await
        .expect("thread created");
    HarnessFixture {
        core,
        thread: thread.id,
        _dir: dir,
    }
}

async fn wait_terminal(core: &Core, run_id: &str) -> RunState {
    poll_until(Duration::from_secs(10), || {
        let state = core.store.run(run_id).expect("run exists").state;
        state.is_terminal().then_some(state)
    })
    .await
    .expect("run reached terminal state")
}

async fn wait_event(
    core: &Core,
    thread_id: &str,
    predicate: impl Fn(&AgUiEvent) -> bool,
) -> Vec<AgUiEvent> {
    poll_until(Duration::from_secs(10), || {
        let events: Vec<AgUiEvent> = core
            .store
            .events_after(thread_id, 0, 500)
            .expect("events read")
            .into_iter()
            .map(|row| row.event)
            .collect();
        events.iter().any(&predicate).then_some(events)
    })
    .await
    .expect("expected event appeared")
}

fn thread_events(core: &Core, thread_id: &str) -> Vec<AgUiEvent> {
    core.store
        .events_after(thread_id, 0, 500)
        .expect("events read")
        .into_iter()
        .map(|row| row.event)
        .collect()
}

fn assistant_text(events: &[AgUiEvent]) -> String {
    let mut out = String::new();
    for event in events {
        if let AgUiEvent::TextMessageContent { message_id, delta } = event
            && !message_id.ends_with(":prompt")
        {
            out.push_str(delta);
        }
    }
    out
}

#[tokio::test]
async fn start_streams_text_deltas_and_emits_terminal_outcome_once() {
    let f = setup_fixture(None).await;
    let run = f.core.runs.admit(&f.thread, "hello harness", "t").unwrap();
    assert_eq!(wait_terminal(&f.core, &run.id).await, RunState::Completed);

    let events = thread_events(&f.core, &f.thread);
    assert_eq!(assistant_text(&events), "Hello from orbyn-harness.");
    let terminal_count = events
        .iter()
        .filter(|event| {
            matches!(
                event,
                AgUiEvent::RunFinished { .. } | AgUiEvent::RunError { .. }
            )
        })
        .count();
    assert_eq!(terminal_count, 1, "terminal event must appear once");
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn stop_during_slow_stream_cancels_run_and_drops_late_output() {
    let f = setup_fixture(None).await;
    let run = f.core.runs.admit(&f.thread, "[harness:slow]", "t").unwrap();

    wait_event(&f.core, &f.thread, |event| {
        matches!(event, AgUiEvent::TextMessageContent { delta, .. } if delta.contains("working..."))
    })
    .await;

    f.core.runs.cancel(&run.id).unwrap();
    assert_eq!(wait_terminal(&f.core, &run.id).await, RunState::Cancelled);

    tokio::task::yield_now().await;
    let events = thread_events(&f.core, &f.thread);
    let text = assistant_text(&events);
    assert!(
        text.contains("working..."),
        "expected initial chunk: {text}"
    );
    assert!(
        !text.contains("LATE_AFTER_CANCEL"),
        "late output after cancel leaked: {text}"
    );
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn empty_and_whitespace_replies_fail_with_no_reply() {
    let f = setup_fixture(None).await;

    let empty_run = f
        .core
        .runs
        .admit(&f.thread, "[harness:empty]", "t")
        .unwrap();
    assert_eq!(
        wait_terminal(&f.core, &empty_run.id).await,
        RunState::Failed
    );
    assert_eq!(
        f.core.store.run(&empty_run.id).unwrap().error.as_deref(),
        Some(NO_REPLY_ERROR)
    );

    let ws_run = f
        .core
        .runs
        .admit(&f.thread, "[harness:whitespace]", "t")
        .unwrap();
    assert_eq!(wait_terminal(&f.core, &ws_run.id).await, RunState::Failed);
    assert_eq!(
        f.core.store.run(&ws_run.id).unwrap().error.as_deref(),
        Some(NO_REPLY_ERROR)
    );
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn leftover_only_appears_on_timeline_and_still_fails_with_no_reply() {
    let f = setup_fixture(None).await;
    let run = f
        .core
        .runs
        .admit(&f.thread, "[harness:leftover-only]", "t")
        .unwrap();
    assert_eq!(wait_terminal(&f.core, &run.id).await, RunState::Failed);
    assert_eq!(
        f.core.store.run(&run.id).unwrap().error.as_deref(),
        Some(NO_REPLY_ERROR)
    );

    let events = thread_events(&f.core, &f.thread);
    assert!(
        assistant_text(&events).contains("Earlier background note."),
        "leftover text must still reach the thread timeline: {events:?}"
    );
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn leftover_plus_own_turn_reply_succeeds() {
    let f = setup_fixture(None).await;
    let run = f
        .core
        .runs
        .admit(&f.thread, "[harness:leftover-and-reply]", "t")
        .unwrap();
    assert_eq!(wait_terminal(&f.core, &run.id).await, RunState::Completed);

    let text = assistant_text(&thread_events(&f.core, &f.thread));
    assert!(text.contains("Earlier background note."), "{text}");
    assert!(text.contains("Current turn answer."), "{text}");
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn crew_note_on_crew_thread_with_empty_reply_succeeds() {
    let f = setup_fixture(None).await;
    let task_id = format!("sha256:{:064x}", 1u32);
    let conn =
        rusqlite::Connection::open(f._dir.path().join("data/orbyn.sqlite3")).expect("open test db");
    conn.execute(
        "INSERT INTO crew_tasks (id, crew_id, run_id, created_at, updated_at) VALUES (?1, 'crew-1', 'task-run-1', 't', 't')",
        rusqlite::params![task_id],
    )
    .expect("crew task inserted");
    drop(conn);
    f.core
        .store
        .add_crew_run(&task_id, &f.thread, "worker")
        .expect("crew thread registered");

    f.core
        .runs
        .enqueue_crew_note(&f.thread, "[harness:empty]", &[])
        .expect("crew note enqueued");

    let final_state = poll_until(Duration::from_secs(10), || {
        let thread = f.core.store.thread(&f.thread).ok()?;
        thread
            .active_run
            .is_none()
            .then_some(thread.last_run_state)
            .flatten()
    })
    .await
    .expect("crew note run reached terminal state");

    assert_eq!(final_state, RunState::Completed);
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn slash_command_with_empty_reply_succeeds() {
    let driver = ScriptedHarnessDriver::new(Arc::new(ScriptedModel::new(vec![ScriptStep::Chunk(
        ModelChunk::Complete,
    )])));
    let f = setup_fixture(Some(driver)).await;
    let run = f.core.runs.admit(&f.thread, "/status", "t").unwrap();
    assert_eq!(wait_terminal(&f.core, &run.id).await, RunState::Completed);
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn duplicate_completion_emits_one_terminal_outcome() {
    let f = setup_fixture(None).await;
    let run = f
        .core
        .runs
        .admit(&f.thread, "[harness:duplicate-complete]", "t")
        .unwrap();
    assert_eq!(wait_terminal(&f.core, &run.id).await, RunState::Completed);

    let events = thread_events(&f.core, &f.thread);
    let terminal_count = events
        .iter()
        .filter(|event| {
            matches!(
                event,
                AgUiEvent::RunFinished { .. } | AgUiEvent::RunError { .. }
            )
        })
        .count();
    assert_eq!(terminal_count, 1);
    let text = assistant_text(&events);
    assert_eq!(text, "Single answer.");
    assert!(!text.contains("LATE_AFTER_COMPLETE"));
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn bounded_backpressure_streams_through_run_manager() {
    let driver = ScriptedHarnessDriver::from_prompt_directives().with_limits(TurnLimits {
        stream_channel_capacity: 2,
        ..TurnLimits::default()
    });
    let f = setup_fixture(Some(driver)).await;
    let run = f
        .core
        .runs
        .admit(&f.thread, "[harness:backpressure]", "t")
        .unwrap();
    assert_eq!(wait_terminal(&f.core, &run.id).await, RunState::Completed);

    let text = assistant_text(&thread_events(&f.core, &f.thread));
    assert!(text.starts_with("chunk-00 "));
    assert!(text.ends_with("chunk-63 "));
    f.core.runs.shutdown().await;
}

#[test]
fn run_spec_translation_keeps_prompt_and_context_separate_without_internal_urls() {
    let mut options = BTreeMap::new();
    options.insert("secret_opt".into(), "secret_val".into());
    let spec = RunSpec {
        run_id: "run-42".into(),
        thread_id: "thread-7".into(),
        cwd: PathBuf::from("/tmp/cwd"),
        checkout: PathBuf::from("/tmp/checkout"),
        library: PathBuf::from("/tmp/library"),
        local_skills: Some(PathBuf::from("/tmp/local-skills")),
        prompt: "COMBINED_CONTEXT\n\nUSER_MSG".into(),
        user_prompt: "USER_MSG".into(),
        context: "SEPARATE_CONTEXT".into(),
        kind: RunKind::Turn,
        mode: PermissionMode::Supervised,
        model: Some("test-model".into()),
        effort: Some("high".into()),
        options,
        resume: Some("session-1".into()),
        mcp_url: Some("http://127.0.0.1:9999/mcp?token=secret-token".into()),
        server_url: Some("http://127.0.0.1:8888/internal".into()),
        run_dir: PathBuf::from("/tmp/run-scratch"),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: vec![PathBuf::from("/tmp/secret.txt")],
        forge_identity: None,
    };

    let input = translate_run_spec(&spec, TurnLimits::default());
    assert_eq!(input.run_id, "run-42");
    assert_eq!(input.thread_id, "thread-7");
    assert_eq!(input.user_prompt, "USER_MSG");
    assert_eq!(input.context, "SEPARATE_CONTEXT");
    assert_eq!(input.model.as_deref(), Some("test-model"));

    let serialized = serde_json::to_string(&input).expect("serialize TurnInput");
    for forbidden in [
        "COMBINED_CONTEXT",
        "secret-token",
        "127.0.0.1:9999",
        "127.0.0.1:8888",
        "secret_opt",
        "secret_val",
        "/tmp/run-scratch",
        "/tmp/secret.txt",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "TurnInput must not contain {forbidden}: {serialized}"
        );
    }
}

#[test]
fn engine_config_default_does_not_register_scripted_harness_driver() {
    let dir = TempDir::new();
    let config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    assert!(!EngineConfig::default().harness_scripted_test);
    let core = Core::open(config).expect("core opens");
    assert!(
        core.engines.driver(SCRIPTED_HARNESS_ID).is_err(),
        "default config must not register scripted harness driver"
    );
}

#[test]
fn custom_engine_with_same_id_is_not_overwritten_by_scripted_harness_driver() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    {
        let initial = Core::open(CoreConfig::new(data.clone(), "http://127.0.0.1:1".into()))
            .expect("initial core opens");
        initial
            .store
            .save_custom_engine(
                &CustomEngine {
                    id: SCRIPTED_HARNESS_ID.into(),
                    name: "User Custom Engine".into(),
                    tier: EngineTier::Acp,
                    target: "/bin/echo".into(),
                    args: Vec::new(),
                },
                "t",
            )
            .expect("custom engine saved");
    }

    let mut config = CoreConfig::new(data, "http://127.0.0.1:1".into());
    config.engines.harness_scripted_test = true;
    let core = Core::open(config).expect("core reopens with scripted harness enabled");
    let driver = core
        .engines
        .driver(SCRIPTED_HARNESS_ID)
        .expect("custom engine resolves");
    let desc = driver.descriptor();
    assert_eq!(desc.name, "User Custom Engine");
    assert_eq!(desc.tier, EngineTier::Acp);
}
