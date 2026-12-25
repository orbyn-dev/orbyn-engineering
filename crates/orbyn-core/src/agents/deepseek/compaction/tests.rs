//! Synthetic pinned-format DSH session logs for the compaction reader and watcher.
//! The fixture rows are invented (no provider content); only counts and metadata are
//! asserted, and the emitted payloads are checked to carry no summary text.

use std::fs;
use std::path::{Path, PathBuf};

use orbyn_contracts::AgUiEvent;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::*;
use crate::agents::driver::host::HostAcpAgent;
use crate::agents::driver::{EngineEvent, EngineOutcome};
use crate::testing::TempDir;

const SESSION: &str = "b2c31325-f830-4e5f-a421-85847d366f2f";
const CWD: &str = "/Users/me/project";
const SUMMARY_TEXT: &str = "fixture-only summary must never leave the reader";

pub(super) fn header(id: &str) -> String {
    serde_json::to_string(&json!({
        "type": "session", "version": 4, "id": id, "createdAt": 1u64,
        "cwd": CWD, "isSeeded": false, "delegationDepth": 0
    }))
    .unwrap()
}

pub(super) fn event(kind: &str, seq: u64, data: Value) -> String {
    serde_json::to_string(&json!({"type": kind, "seq": seq, "time": 1000 + seq, "data": data}))
        .unwrap()
}

fn summary_row(
    seq: u64,
    compaction_id: &str,
    manual: bool,
    shadowed: &[u64],
    tokens: u64,
) -> String {
    let mut data = json!({
        "compactionId": compaction_id,
        "summary": [{"type": "text", "text": SUMMARY_TEXT}],
        "rawOutput": [{"type": "text", "text": SUMMARY_TEXT}],
        "llmStreamCall": true,
        "shadowedRange": {"start": shadowed.first().copied().unwrap_or(0), "end": shadowed.last().copied().unwrap_or(0)},
        "shadowedSeqs": shadowed,
        "shadowedTokenCount": tokens,
        "provider": "deepseek-official",
        "model": "deepseek-v4-flash",
        "usage": {"inputTokens": 10, "outputTokens": 2, "totalTokens": 12},
    });
    if manual {
        data["sourceCommandId"] = json!("cmd-1");
    }
    event("compaction/summary", seq, data)
}

fn prune_row(seq: u64, shadowed: &[u64], tokens: u64) -> String {
    event(
        "compaction/prune",
        seq,
        json!({
            "shadowedRange": {"start": shadowed.first().copied().unwrap_or(0), "end": shadowed.last().copied().unwrap_or(0)},
            "shadowedSeqs": shadowed,
            "shadowedTokenCount": tokens,
        }),
    )
}

pub(super) fn write_log(
    dsh_home: &Path,
    cwd: &Path,
    session_id: &str,
    rows: &[String],
    compressed: bool,
) -> PathBuf {
    let dir = dsh_home
        .join("sessions")
        .join(project_key(cwd))
        .join(encode_segment(session_id));
    fs::create_dir_all(&dir).unwrap();
    let body = format!("{}\n", rows.join("\n"));
    if compressed {
        let path = dir.join("session.v4.jsonl.zstd");
        let bytes = zstd::stream::encode_all(body.as_bytes(), 0).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    } else {
        let path = dir.join("session.v4.jsonl");
        fs::write(&path, body).unwrap();
        path
    }
}

#[test]
fn layout_matches_the_pinned_dsh_encoding() {
    assert_eq!(
        project_key(Path::new("/Users/me/project")),
        "--Users-me-project--"
    );
    assert_eq!(project_key(Path::new("C:\\work\\app")), "--C-work-app--");
    assert_eq!(project_key(Path::new("/")), "--root--");
    assert_eq!(encode_segment(SESSION), SESSION);
    assert_eq!(encode_segment(".."), "~002E~002E");
    assert_eq!(encode_segment("../x"), "..~002Fx");
}

#[test]
fn reads_exact_items_and_estimated_tokens_from_generated_logs() {
    for compressed in [true, false] {
        let temp = TempDir::new();
        let home = temp.path().join("dsh-home");
        let cwd = Path::new(CWD);
        let rows = vec![
            header(SESSION),
            summary_row(10, "comp-1", true, &[2, 3, 4, 5], 2143),
            prune_row(14, &[14, 15], 5021),
            event(
                "assistant/message",
                20,
                json!({"message": {"role": "assistant", "content": []}}),
            ),
        ];
        write_log(&home, cwd, SESSION, &rows, compressed);
        let log = read_session_log(&home, cwd, SESSION).expect("the synthetic log is readable");
        assert_eq!(log.last_seq, Some(20), "highest event seq");
        assert_eq!(log.compactions.len(), 2);

        let summary = &log.compactions[0];
        assert_eq!(summary.seq, 10);
        assert_eq!(summary.compaction_id.as_deref(), Some("comp-1"));
        assert_eq!(
            summary.trigger, "manual",
            "sourceCommandId marks a manual compaction"
        );
        assert_eq!(summary.covered_items, 4, "exact shadowedSeqs.length");
        assert_eq!(
            summary.covered_tokens,
            Some(2143),
            "DSH shadow-price estimate"
        );
        assert!(!summary.prune);
        let payload = summary.payload();
        assert_eq!(payload["coveredItems"], 4);
        assert_eq!(payload["coveredTokens"], 2143);
        assert_eq!(payload["coveredTokensEstimated"], true);
        assert_eq!(payload["coveredItemsSource"], "deepseek-session-log");
        assert_eq!(payload["coveredTokensSource"], "dsh-shadow-price");
        assert_eq!(payload["trigger"], "manual");
        assert_eq!(payload["compactionId"], "comp-1");
        let text = serde_json::to_string(&payload).unwrap();
        assert!(
            !text.contains(SUMMARY_TEXT),
            "summary content never leaves the reader: {text}"
        );
        assert!(payload.get("summary").is_none());
        assert!(payload.get("rawOutput").is_none());
        assert!(payload.get("beforeTokens").is_none());
        assert!(payload.get("afterTokens").is_none());
        assert!(payload.get("prune").is_none());

        let prune = &log.compactions[1];
        assert_eq!(prune.seq, 14);
        assert_eq!(prune.covered_items, 2);
        assert_eq!(prune.covered_tokens, Some(5021));
        assert!(prune.prune);
        assert_eq!(prune.trigger, "auto");
        assert!(prune.compaction_id.is_none());
        let payload = prune.payload();
        assert_eq!(payload["prune"], true);
        assert_eq!(payload["coveredItems"], 2);
        assert_eq!(payload["coveredTokensEstimated"], true);
        assert!(payload.get("compactionId").is_none());
    }
}

#[test]
fn auto_summary_without_a_command_is_auto() {
    let temp = TempDir::new();
    let home = temp.path().join("dsh-home");
    let cwd = Path::new(CWD);
    let rows = vec![
        header(SESSION),
        summary_row(7, "comp-auto", false, &[1], 42),
    ];
    write_log(&home, cwd, SESSION, &rows, true);
    let log = read_session_log(&home, cwd, SESSION).unwrap();
    assert_eq!(log.compactions.len(), 1);
    assert_eq!(log.compactions[0].trigger, "auto");
    assert_eq!(log.compactions[0].covered_items, 1);
    assert_eq!(log.compactions[0].covered_tokens, Some(42));
}

#[test]
fn missing_malformed_and_unmapped_logs_do_not_invent_counts() {
    let temp = TempDir::new();
    let home = temp.path().join("dsh-home");
    let cwd = Path::new(CWD);

    // Missing session: nothing.
    assert!(read_session_log(&home, cwd, "no-such-session").is_none());

    // Header-only log: readable, no compactions, no last seq.
    let only = write_log(&home, cwd, "header-only", &[header("header-only")], true);
    let log = read_session_log(&home, cwd, "header-only").unwrap();
    assert_eq!(log.last_seq, None);
    assert!(log.compactions.is_empty());
    assert!(only.ends_with("session.v4.jsonl.zstd"));

    // A malformed/truncated tail stops the read: complete compactions before it stand,
    // and the broken row never becomes a count.
    let rows = vec![
        header(SESSION),
        summary_row(10, "comp-1", false, &[1, 2], 100),
        "{\"type\":\"compaction/summary\",\"seq\":12,\"data\":{\"shadowedSeqs\":[".to_owned(),
    ];
    write_log(&home, cwd, SESSION, &rows, true);
    let log = read_session_log(&home, cwd, SESSION).unwrap();
    assert_eq!(log.last_seq, Some(10));
    assert_eq!(log.compactions.len(), 1);
    assert_eq!(log.compactions[0].covered_items, 2);

    // A malformed compaction row (no shadowedSeqs) is skipped; later valid rows stand.
    let rows = vec![
        header(SESSION),
        event("compaction/summary", 11, json!({"compactionId": "bad"})),
        summary_row(13, "good", false, &[4, 5, 6], 300),
    ];
    write_log(&home, cwd, SESSION, &rows, true);
    let log = read_session_log(&home, cwd, SESSION).unwrap();
    assert_eq!(log.last_seq, Some(13));
    assert_eq!(log.compactions.len(), 1);
    assert_eq!(log.compactions[0].compaction_id.as_deref(), Some("good"));
    assert_eq!(log.compactions[0].covered_items, 3);

    // A header id that does not match the requested session is not read.
    let wrong = write_log(&home, cwd, "wrong-id", &[header("another-session")], true);
    assert!(wrong.exists());
    assert!(read_session_log(&home, cwd, "wrong-id").is_none());

    // Corrupt compressed bytes and an unsupported format version are refused.
    let dir = home.join("sessions").join(project_key(cwd)).join("corrupt");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("session.v4.jsonl.zstd"), b"not a zstd frame").unwrap();
    assert!(read_session_log(&home, cwd, "corrupt").is_none());
    let mut future = json!({"type": "session", "version": 9, "id": "future", "createdAt": 1u64});
    future["cwd"] = json!(CWD);
    let rows = vec![future.to_string(), summary_row(1, "c", false, &[1], 1)];
    write_log(&home, cwd, "future", &rows, true);
    assert!(read_session_log(&home, cwd, "future").is_none());

    // The project key is lossy; the session id still finds the one session directory.
    let fallback_cwd = Path::new("/somewhere/else");
    let rows = vec![header(SESSION), summary_row(3, "c", false, &[1, 2], 9)];
    write_log(&home, cwd, SESSION, &rows, true);
    let log = read_session_log(&home, fallback_cwd, SESSION).unwrap();
    assert_eq!(log.compactions.len(), 1);
    assert_eq!(log.compactions[0].covered_items, 2);

    // The highest canonical generation is the complete current one; a retained older
    // generation is not added on top.
    let dir = home.join("sessions").join(project_key(cwd)).join("older");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("session.v3.jsonl"),
        format!(
            "{}\n{}\n",
            header("older"),
            summary_row(5, "old", false, &[1], 50)
        ),
    )
    .unwrap();
    let rows = vec![
        header("older"),
        summary_row(9, "new", false, &[1, 2, 3], 90),
    ];
    write_log(&home, cwd, "older", &rows, true);
    let log = read_session_log(&home, cwd, "older").unwrap();
    assert_eq!(
        log.compactions.len(),
        1,
        "only the current generation is read"
    );
    assert_eq!(log.compactions[0].covered_items, 3);
    assert_eq!(log.compactions[0].seq, 9);
}

fn compacted_values(events: &[EngineEvent]) -> Vec<Value> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "context.compacted" => {
                Some(value.clone())
            }
            _ => None,
        })
        .collect()
}

pub(super) async fn forward(events: &mut mpsc::Receiver<EngineEvent>) -> Vec<EngineEvent> {
    let mut seen = Vec::new();
    while let Some(event) = events.recv().await {
        seen.push(event);
    }
    seen
}

#[tokio::test]
async fn watch_emits_only_the_compactions_this_run_wrote() {
    let temp = TempDir::new();
    let home = temp.path().join("dsh-home");
    let cwd = PathBuf::from(CWD);
    let old = vec![
        header(SESSION),
        summary_row(10, "old", false, &[1, 2], 100),
        event(
            "assistant/message",
            13,
            json!({"message": {"role": "assistant", "content": []}}),
        ),
    ];
    write_log(&home, &cwd, SESSION, &old, true);

    let (events_tx, mut events_rx) = mpsc::channel(64);
    let proxy = watch(events_tx, home.clone(), cwd.clone());
    proxy
        .send(EngineEvent::Session(SESSION.to_owned()))
        .await
        .unwrap();
    let session = events_rx.recv().await.expect("session forwarded");
    assert!(matches!(session, EngineEvent::Session(id) if id == SESSION));

    // The runtime appends a summary and a prune during the run, then finishes.
    let appended = vec![
        header(SESSION),
        summary_row(10, "old", false, &[1, 2], 100),
        event(
            "assistant/message",
            13,
            json!({"message": {"role": "assistant", "content": []}}),
        ),
        summary_row(20, "new", true, &[5, 6, 7], 900),
        prune_row(22, &[20, 21], 300),
        event(
            "assistant/message",
            23,
            json!({"message": {"role": "assistant", "content": []}}),
        ),
    ];
    write_log(&home, &cwd, SESSION, &appended, true);
    proxy
        .send(EngineEvent::Finished(EngineOutcome::Completed))
        .await
        .unwrap();
    drop(proxy);
    let events = forward(&mut events_rx).await;

    let customs = compacted_values(&events);
    assert_eq!(
        customs.len(),
        2,
        "only compactions written during this run: {customs:?}"
    );
    assert_eq!(customs[0]["coveredItems"], 3);
    assert_eq!(customs[0]["coveredTokens"], 900);
    assert_eq!(customs[0]["coveredTokensEstimated"], true);
    assert_eq!(customs[0]["coveredItemsSource"], "deepseek-session-log");
    assert_eq!(customs[0]["coveredTokensSource"], "dsh-shadow-price");
    assert_eq!(customs[0]["trigger"], "manual");
    assert_eq!(customs[0]["compactionId"], "new");
    assert!(customs[0].get("summary").is_none());
    assert_eq!(customs[1]["prune"], true);
    assert_eq!(customs[1]["coveredItems"], 2);
    assert_eq!(customs[1]["coveredTokens"], 300);
    assert_eq!(customs[1]["trigger"], "auto");
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, EngineEvent::Finished(EngineOutcome::Completed)))
            .count(),
        1,
        "Finished is still forwarded once"
    );
}

#[tokio::test]
async fn watch_emits_nothing_when_the_log_is_missing_or_unmapped() {
    let temp = TempDir::new();
    let home = temp.path().join("dsh-home");
    let cwd = PathBuf::from(CWD);
    let (events_tx, mut events_rx) = mpsc::channel(64);
    let proxy = watch(events_tx, home.clone(), cwd.clone());
    proxy
        .send(EngineEvent::Session("unmapped-session".to_owned()))
        .await
        .unwrap();
    let _ = events_rx.recv().await.expect("session forwarded");
    proxy
        .send(EngineEvent::Finished(EngineOutcome::Completed))
        .await
        .unwrap();
    drop(proxy);
    let events = forward(&mut events_rx).await;
    assert!(compacted_values(&events).is_empty());
    assert!(
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Finished(_)))
    );
}

#[tokio::test]
async fn watch_emits_nothing_without_a_session_event() {
    let temp = TempDir::new();
    let home = temp.path().join("dsh-home");
    let cwd = PathBuf::from(CWD);
    let rows = vec![header(SESSION), summary_row(10, "comp", false, &[1, 2], 10)];
    write_log(&home, &cwd, SESSION, &rows, true);
    let (events_tx, mut events_rx) = mpsc::channel(64);
    let proxy = watch(events_tx, home, cwd);
    proxy
        .send(EngineEvent::Finished(EngineOutcome::Completed))
        .await
        .unwrap();
    drop(proxy);
    let events = forward(&mut events_rx).await;
    assert!(compacted_values(&events).is_empty());
}

async fn run_once(
    proxy: mpsc::Sender<EngineEvent>,
    mut rx: mpsc::Receiver<EngineEvent>,
    home: &Path,
    cwd: &Path,
    appended: &[String],
) -> Vec<EngineEvent> {
    // Each run starts from its own pre-run log; a later run must not inherit an
    // earlier run's compaction (the watermark is the log's seq at session open).
    write_log(home, cwd, SESSION, &[header(SESSION)], true);
    proxy
        .send(EngineEvent::Session(SESSION.to_owned()))
        .await
        .unwrap();
    let _ = rx.recv().await.expect("session forwarded");
    // The runtime appends the compaction while the prompt runs, before finishing.
    write_log(home, cwd, SESSION, appended, true);
    proxy
        .send(EngineEvent::Finished(EngineOutcome::Completed))
        .await
        .unwrap();
    drop(proxy);
    forward(&mut rx).await
}

#[tokio::test]
async fn external_and_hosted_hooks_wrap_only_the_deepseek_agent() {
    let temp = TempDir::new();
    let home = temp.path().join("dsh-home");
    let cwd = PathBuf::from(CWD);
    write_log(&home, &cwd, SESSION, &[header(SESSION)], true);
    let appended = vec![header(SESSION), summary_row(10, "comp", false, &[1, 2], 55)];

    // External ACP DeepSeek run resolves DSH_HOME from launch_env.
    let (tx, rx) = mpsc::channel(64);
    let launch_env = vec![("DSH_HOME".to_owned(), home.to_string_lossy().into_owned())];
    let events = run_once(
        watch_acp("deepseek", &launch_env, tx, &cwd),
        rx,
        &home,
        &cwd,
        &appended,
    )
    .await;
    let customs = compacted_values(&events);
    assert_eq!(customs.len(), 1);
    assert_eq!(customs[0]["coveredItems"], 2);

    // Non-DeepSeek external ACP family is untouched.
    let (tx, rx) = mpsc::channel(64);
    let events = run_once(
        watch_acp("codex", &launch_env, tx, &cwd),
        rx,
        &home,
        &cwd,
        &appended,
    )
    .await;
    assert!(compacted_values(&events).is_empty());

    // Hosted hook: the DeepSeek agent with DSH_HOME is wrapped, another family is not.
    let deepseek = HostAcpAgent::new(
        "deepseek",
        "node",
        Vec::new(),
        vec![("DSH_HOME".to_owned(), home.to_string_lossy().into_owned())],
        None,
    );
    let (tx, rx) = mpsc::channel(64);
    let events = run_once(
        watch_hosted(Some(&deepseek), tx, &cwd),
        rx,
        &home,
        &cwd,
        &appended,
    )
    .await;
    assert_eq!(compacted_values(&events).len(), 1);

    let other = HostAcpAgent::new(
        "codex",
        "node",
        Vec::new(),
        vec![("DSH_HOME".to_owned(), home.to_string_lossy().into_owned())],
        None,
    );
    let (tx, rx) = mpsc::channel(64);
    let events = run_once(
        watch_hosted(Some(&other), tx, &cwd),
        rx,
        &home,
        &cwd,
        &appended,
    )
    .await;
    assert!(
        compacted_values(&events).is_empty(),
        "non-DeepSeek hosted agents are untouched"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn watch_offloads_zstd_session_log_reads_off_tokio_worker() {
    let worker_tid = std::thread::current().id();
    let temp = TempDir::new();
    let home = temp.path().join("dsh-home");
    let cwd = temp.path().join("repo");
    fs::create_dir_all(&cwd).unwrap();
    write_log(&home, &cwd, SESSION, &[header(SESSION)], true);
    let appended = vec![header(SESSION), summary_row(2, "c-offload", true, &[1], 50)];

    *LAST_WATCH_READ_THREAD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    let (tx, rx) = mpsc::channel(64);
    let events = run_once(
        watch(tx, home.clone(), cwd.clone()),
        rx,
        &home,
        &cwd,
        &appended,
    )
    .await;
    assert_eq!(compacted_values(&events).len(), 1);
    let read_tid = *LAST_WATCH_READ_THREAD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(read_tid.is_some(), "watch must read session log");
    assert_ne!(
        read_tid,
        Some(worker_tid),
        "watch must offload zstd log I/O off the Tokio worker thread"
    );
}
