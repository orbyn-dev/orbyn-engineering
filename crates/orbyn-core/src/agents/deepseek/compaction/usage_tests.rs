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
    assert_eq!(usages[1].total_tokens, Some(1800));
    assert!(usages[1].raw.get("runSummaryOnly").is_none());
    assert_eq!(usages[2].total_tokens, Some(3000));
    assert_eq!(usages[2].raw["inputTokens"], 2500);
    assert_eq!(usages[2].raw["outputTokens"], 500);
    assert_eq!(usages[2].raw["cacheReadTokens"], 1750);
    assert_eq!(usages[2].raw["cacheWriteTokens"], 50);
    assert_eq!(usages[2].raw["runSummaryOnly"], true);
}
