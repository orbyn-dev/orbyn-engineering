use std::fs;
use std::path::{Path, PathBuf};

use orbyn_contracts::ThreadUsage;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::*;
use crate::agents::driver::{EngineEvent, EngineOutcome};
use crate::testing::TempDir;

const SESSION: &str = "b2c31325-f830-4e5f-a421-85847d366f2f";
const CWD: &str = "/Users/me/project";

fn header(id: &str) -> String {
    serde_json::to_string(&json!({
        "type": "session", "version": 4, "id": id, "createdAt": 1u64,
        "cwd": CWD, "isSeeded": false, "delegationDepth": 0
    }))
    .unwrap()
}

fn event(kind: &str, seq: u64, data: Value) -> String {
    serde_json::to_string(&json!({"type": kind, "seq": seq, "time": 1000 + seq, "data": data}))
        .unwrap()
}

fn write_log(dsh_home: &Path, cwd: &Path, session_id: &str, rows: &[String], compressed: bool) {
    let dir = dsh_home
        .join("sessions")
        .join(project_key(cwd))
        .join(encode_segment(session_id));
    fs::create_dir_all(&dir).unwrap();
    let body = format!("{}\n", rows.join("\n"));
    if compressed {
        let bytes = zstd::stream::encode_all(body.as_bytes(), 0).unwrap();
        fs::write(dir.join("session.v4.jsonl.zstd"), bytes).unwrap();
    } else {
        fs::write(dir.join("session.v4.jsonl"), body).unwrap();
    }
}

async fn forward(rx: &mut mpsc::Receiver<EngineEvent>) -> Vec<EngineEvent> {
    let mut out = Vec::new();
    while let Some(event) = rx.recv().await {
        out.push(event);
    }
    out
}

#[test]
fn reads_per_turn_billable_usage_from_dsh_session_logs() {
    for compressed in [true, false] {
        let temp = TempDir::new();
        let home = temp.path().join("dsh-home");
        let cwd = Path::new(CWD);
        let rows = vec![
            header(SESSION),
            event(
                "assistant/message",
                12,
                json!({
                    "provider": "deepseek-official",
                    "model": "deepseek-v4-flash",
                    "usage": {
                        "inputTokens": 1000,
                        "outputTokens": 200,
                        "cacheReadTokens": 750,
                        "cacheWriteTokens": 0,
                        "totalTokens": 1200
                    }
                }),
            ),
        ];
        write_log(&home, cwd, SESSION, &rows, compressed);
        let log = read_session_log(&home, cwd, SESSION).expect("session log");
        assert_eq!(log.usages.len(), 1);
        let u = &log.usages[0];
        assert_eq!(u.seq, 12);
        assert_eq!(u.input_tokens, 1000);
        assert_eq!(u.output_tokens, 200);
        assert_eq!(u.cache_read_tokens, Some(750));
        assert_eq!(u.cache_write_tokens, Some(0));
        assert_eq!(u.total_tokens, 1200);
        assert_eq!(u.model.as_deref(), Some("deepseek-v4-flash"));
    }
}

#[tokio::test]
async fn watch_emits_dsh_usage_only_when_acp_emitted_no_billable_usage() {
    let temp = TempDir::new();
    let home = temp.path().join("dsh-home");
    let cwd = PathBuf::from(CWD);
    let initial = vec![
        header(SESSION),
        event(
            "assistant/message",
            5,
            json!({
                "model": "deepseek-v4-flash",
                "usage": { "inputTokens": 500, "outputTokens": 50, "totalTokens": 550 }
            }),
        ),
    ];
    let appended = vec![
        header(SESSION),
        initial[1].clone(),
        event(
            "assistant/message",
            15,
            json!({
                "model": "deepseek-v4-flash",
                "usage": {
                    "inputTokens": 1000,
                    "outputTokens": 200,
                    "cacheReadTokens": 750,
                    "cacheWriteTokens": 0,
                    "totalTokens": 1200
                }
            }),
        ),
    ];

    // Context-only ACP usage_update must not suppress DSH durable billable usage.
    write_log(&home, &cwd, SESSION, &initial, true);
    let (tx, mut rx) = mpsc::channel(64);
    let proxy = watch(tx, home.clone(), cwd.clone());
    proxy
        .send(EngineEvent::Session(SESSION.to_owned()))
        .await
        .unwrap();
    let _ = rx.recv().await.unwrap();
    proxy
        .send(EngineEvent::Usage(ThreadUsage {
            total_tokens: Some(4096),
            context_window: Some(128_000),
            raw: json!({ "sessionUpdate": "usage_update", "used": 4096, "size": 128_000 }),
        }))
        .await
        .unwrap();
    let _ = rx.recv().await.unwrap();
    write_log(&home, &cwd, SESSION, &appended, true);
    proxy
        .send(EngineEvent::Finished(EngineOutcome::Completed))
        .await
        .unwrap();
    drop(proxy);
    let events = forward(&mut rx).await;
    let usages: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Usage(u) => Some(u),
            _ => None,
        })
        .collect();
    assert_eq!(
        usages.len(),
        1,
        "only new seq > 5 usage emitted: {usages:?}"
    );
    assert_eq!(usages[0].total_tokens, Some(1200));
    assert_eq!(usages[0].raw["inputTokens"], 1000);
    assert_eq!(usages[0].raw["cacheReadTokens"], 750);

    // When ACP already emitted billable usage, DSH log usage must not duplicate it.
    write_log(&home, &cwd, SESSION, &initial, true);
    let (tx, mut rx) = mpsc::channel(64);
    let proxy = watch(tx, home.clone(), cwd.clone());
    proxy
        .send(EngineEvent::Session(SESSION.to_owned()))
        .await
        .unwrap();
    let _ = rx.recv().await.unwrap();
    proxy
        .send(EngineEvent::Usage(ThreadUsage {
            total_tokens: Some(1200),
            context_window: None,
            raw: json!({ "inputTokens": 1000, "outputTokens": 200 }),
        }))
        .await
        .unwrap();
    let _ = rx.recv().await.unwrap();
    write_log(&home, &cwd, SESSION, &appended, true);
    proxy
        .send(EngineEvent::Finished(EngineOutcome::Completed))
        .await
        .unwrap();
    drop(proxy);
    let events = forward(&mut rx).await;
    assert!(
        events.iter().all(|e| !matches!(e, EngineEvent::Usage(_))),
        "must not emit duplicate usage when ACP already sent billable usage"
    );

    // An empty/tokenless usage_update must also not suppress DSH durable billable usage.
    write_log(&home, &cwd, SESSION, &initial, true);
    let (tx, mut rx) = mpsc::channel(64);
    let proxy = watch(tx, home.clone(), cwd.clone());
    proxy
        .send(EngineEvent::Session(SESSION.to_owned()))
        .await
        .unwrap();
    let _ = rx.recv().await.unwrap();
    proxy
        .send(EngineEvent::Usage(ThreadUsage {
            total_tokens: None,
            context_window: None,
            raw: json!({ "sessionUpdate": "usage_update" }),
        }))
        .await
        .unwrap();
    let _ = rx.recv().await.unwrap();
    write_log(&home, &cwd, SESSION, &appended, true);
    proxy
        .send(EngineEvent::Finished(EngineOutcome::Completed))
        .await
        .unwrap();
    drop(proxy);
    let events = forward(&mut rx).await;
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, EngineEvent::Usage(_)))
            .count(),
        1,
        "tokenless usage_update must not suppress DSH durable billable usage"
    );
}

#[tokio::test]
async fn watch_emits_per_message_rows_and_turn_sum_for_multi_message_turn() {
    let temp = TempDir::new();
    let home = temp.path().join("dsh-home");
    let cwd = PathBuf::from(CWD);
    let initial = vec![header(SESSION)];
    let appended = vec![
        header(SESSION),
        event(
            "assistant/message",
            10,
            json!({
                "model": "deepseek-v4-flash",
                "usage": {
                    "inputTokens": 1000,
                    "outputTokens": 200,
                    "cacheReadTokens": 750,
                    "cacheWriteTokens": 0,
                    "totalTokens": 1200
                }
            }),
        ),
        event(
            "assistant/message",
            14,
            json!({
                "model": "deepseek-v4-flash",
                "usage": {
                    "inputTokens": 1500,
                    "outputTokens": 300,
                    "cacheReadTokens": 1000,
                    "cacheWriteTokens": 50,
                    "totalTokens": 1800
                }
            }),
        ),
    ];

    write_log(&home, &cwd, SESSION, &initial, true);
    let (tx, mut rx) = mpsc::channel(64);
    let proxy = watch(tx, home.clone(), cwd.clone());
    proxy
        .send(EngineEvent::Session(SESSION.to_owned()))
        .await
        .unwrap();
    let _ = rx.recv().await.unwrap();
    write_log(&home, &cwd, SESSION, &appended, true);
    proxy
        .send(EngineEvent::Finished(EngineOutcome::Completed))
        .await
        .unwrap();
    drop(proxy);
    let events = forward(&mut rx).await;
    let usages: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Usage(u) => Some(u),
            _ => None,
        })
        .collect();
    assert_eq!(
        usages.len(),
        3,
        "2 per-message rows + 1 turn summary: {usages:?}"
    );
    assert_eq!(usages[0].total_tokens, Some(1200));
    assert!(usages[0].raw.get("runSummaryOnly").is_none());
    assert_eq!(usages[0].raw["requestId"], format!("dsh:{SESSION}:10"));
    assert_eq!(usages[0].raw["inputAccounting"], "disjoint");
    assert_eq!(usages[1].total_tokens, Some(1800));
    assert!(usages[1].raw.get("runSummaryOnly").is_none());
    assert_eq!(usages[1].raw["requestId"], format!("dsh:{SESSION}:14"));
    assert_eq!(usages[1].raw["inputAccounting"], "disjoint");
    assert_eq!(usages[2].total_tokens, Some(3000));
    assert_eq!(usages[2].raw["inputTokens"], 2500);
    assert_eq!(usages[2].raw["outputTokens"], 500);
    assert_eq!(usages[2].raw["cacheReadTokens"], 1750);
    assert_eq!(usages[2].raw["cacheWriteTokens"], 50);
    assert_eq!(usages[2].raw["runSummaryOnly"], true);
    assert_eq!(usages[2].raw["inputAccounting"], "disjoint");
    assert!(usages[2].raw.get("requestId").is_none());
}

#[test]
fn dsh_usage_disjoint_total_with_and_without_total_tokens() {
    use crate::agents::usage::provider_usage::{Provider, parse_usage};

    let temp = TempDir::new();
    let home = temp.path().join("dsh-home");
    let cwd = Path::new(CWD);
    let rows = vec![
        header(SESSION),
        event(
            "assistant/message",
            10,
            json!({
                "model": "deepseek-v4-flash",
                "usage": {
                    "inputTokens": 1000,
                    "cacheReadTokens": 600,
                    "cacheWriteTokens": 50,
                    "outputTokens": 200,
                    "totalTokens": 1850
                }
            }),
        ),
        event(
            "assistant/message",
            12,
            json!({
                "model": "deepseek-v4-flash",
                "usage": {
                    "inputTokens": 1000,
                    "cacheReadTokens": 600,
                    "cacheWriteTokens": 50,
                    "outputTokens": 200
                }
            }),
        ),
    ];
    write_log(&home, cwd, SESSION, &rows, true);
    let log = read_session_log(&home, cwd, SESSION).expect("session log");
    assert_eq!(log.usages.len(), 2);
    for (idx, expected_seq) in [10u64, 12u64].into_iter().enumerate() {
        let u = &log.usages[idx];
        assert_eq!(u.seq, expected_seq);
        assert_eq!(u.input_tokens, 1000);
        assert_eq!(u.cache_read_tokens, Some(600));
        assert_eq!(u.cache_write_tokens, Some(50));
        assert_eq!(u.output_tokens, 200);
        assert_eq!(u.total_tokens, 1850);

        let thread_usage = u.to_thread_usage(SESSION);
        assert_eq!(thread_usage.total_tokens, Some(1850));
        assert_eq!(thread_usage.raw["inputAccounting"], "disjoint");
        assert_eq!(
            thread_usage.raw["requestId"],
            format!("dsh:{SESSION}:{expected_seq}")
        );

        let parsed = parse_usage(Provider::DeepSeek, &thread_usage.raw).expect("parsed");
        assert_eq!(parsed.tokens.input, Some(1000));
        assert_eq!(parsed.tokens.cache_read, Some(600));
        assert_eq!(parsed.tokens.cache_write, Some(50));
        assert_eq!(parsed.tokens.prompt, Some(1650));
        assert_eq!(parsed.tokens.output, Some(200));
        assert_eq!(parsed.tokens.total(), Some(1850));
    }
}

#[tokio::test]
async fn watch_skips_fallback_billable_usage_when_initial_baseline_read_fails() {
    let temp = TempDir::new();
    let home = temp.path().join("dsh-home");
    let cwd = PathBuf::from(CWD);
    let dir = home
        .join("sessions")
        .join(project_key(&cwd))
        .join(encode_segment(SESSION));
    fs::create_dir_all(&dir).unwrap();
    // Corrupt/unreadable session log when the session opens -> LogBaseline::Unknown.
    fs::write(dir.join("session.v4.jsonl.zstd"), b"not a zstd frame").unwrap();

    let (tx, mut rx) = mpsc::channel(64);
    let proxy = watch(tx, home.clone(), cwd.clone());
    proxy
        .send(EngineEvent::Session(SESSION.to_owned()))
        .await
        .unwrap();
    let _ = rx.recv().await.unwrap();

    // Later read at Finished succeeds with both pre-resume and new rows.
    let recovered = vec![
        header(SESSION),
        event(
            "assistant/message",
            5,
            json!({
                "model": "deepseek-v4-flash",
                "usage": { "inputTokens": 500, "outputTokens": 50, "totalTokens": 550 }
            }),
        ),
        event(
            "assistant/message",
            15,
            json!({
                "model": "deepseek-v4-flash",
                "usage": { "inputTokens": 1000, "outputTokens": 200, "totalTokens": 1200 }
            }),
        ),
    ];
    write_log(&home, &cwd, SESSION, &recovered, true);
    proxy
        .send(EngineEvent::Finished(EngineOutcome::Completed))
        .await
        .unwrap();
    drop(proxy);

    let events = forward(&mut rx).await;
    let usages: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, EngineEvent::Usage(_)))
        .collect();
    assert!(
        usages.is_empty(),
        "unknown baseline must emit zero fallback billable usage rows: {usages:?}"
    );
}
