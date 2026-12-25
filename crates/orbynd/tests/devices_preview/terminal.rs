//! Terminals through the real service: several per thread, read-only observers,
//! scrollback and project scripts.

use crate::support;

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use support::{Options, Service, TempDir, setup};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// A line for the terminal's shell that prints `label-sum`, worked out by the shell so
/// the echoed line itself never matches.
fn sum_line(label: &str, left: u32, right: u32) -> Message {
    #[cfg(windows)]
    let line = format!("echo \"{label}-$({left}+{right})\"\r");
    #[cfg(not(windows))]
    let line = format!("echo {label}-$(({left}+{right}))\r");
    Message::binary(line.into_bytes())
}

async fn socket(service: &Service, thread: &str, terminal: &str, observe: bool) -> Socket {
    let url = format!(
        "{}/ws/terminal/{thread}/{terminal}?token={}&observe={observe}&browser=true",
        service.url.replacen("http", "ws", 1),
        service.token
    );
    connect_async(url).await.unwrap().0
}

async fn until_seen(socket: &mut Socket, text: &str) -> bool {
    let mut seen = String::new();
    // PowerShell takes a while to start on a shared runner.
    tokio::time::timeout(Duration::from_secs(45), async {
        while let Some(Ok(frame)) = socket.next().await {
            assert!(!frame.is_text(), "unexpected control frame");
            if let Message::Binary(bytes) = frame {
                seen.push_str(&String::from_utf8_lossy(&bytes));
                if seen.contains(text) {
                    return true;
                }
            }
        }
        false
    })
    .await
    .unwrap_or(false)
}

async fn open(service: &Service, thread: &str, body: Value) -> Value {
    let (code, info) = service
        .send(&format!("/api/threads/{thread}/terminals"), body)
        .await;
    assert_eq!(code, 201, "{info}");
    info
}

#[tokio::test]
async fn a_thread_holds_several_terminals_with_their_own_output_and_splits() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let first = open(&service, &thread, json!({ "title": "One" })).await;
    let id = first["id"].as_str().unwrap();
    let second = open(
        &service,
        &thread,
        json!({ "split_of": id, "direction": "vertical" }),
    )
    .await;
    assert_eq!(second["group"], first["group"]);
    assert_eq!(second["direction"], "vertical");
    let other = second["id"].as_str().unwrap();

    let mut one = socket(&service, &thread, id, false).await;
    one.send(sum_line("first", 1, 1)).await.unwrap();
    assert!(until_seen(&mut one, "first-2").await);
    let back = service
        .json(&format!(
            "/api/threads/{thread}/terminals/{other}/scrollback"
        ))
        .await;
    assert!(!back["text"].as_str().unwrap().contains("first-2"));

    let list = service
        .json(&format!("/api/threads/{thread}/terminals"))
        .await;
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(list[0]["alive"], true);
    assert_eq!(list[0]["clients"], 1);

    let rename = service
        .client
        .patch(format!(
            "{}/api/threads/{thread}/terminals/{id}",
            service.url
        ))
        .bearer_auth(&service.token)
        .json(&json!({ "title": "Build" }))
        .send()
        .await
        .unwrap();
    assert_eq!(rename.status(), 200);
    let gone = service
        .client
        .delete(format!(
            "{}/api/threads/{thread}/terminals/{other}",
            service.url
        ))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(gone.status(), 204);
    let list = service
        .json(&format!("/api/threads/{thread}/terminals"))
        .await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["title"], "Build");
    let (code, _) = service.patch(&thread, json!({ "settled": true })).await;
    assert_eq!(code, 200);
    let list = service
        .json(&format!("/api/threads/{thread}/terminals"))
        .await;
    assert_eq!(list.as_array().unwrap().len(), 0, "settling closes them");
    service.stop().await;
}

#[tokio::test]
async fn an_observer_sees_output_and_cannot_type() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let info = open(&service, &thread, json!({})).await;
    let id = info["id"].as_str().unwrap();
    let mut owner = socket(&service, &thread, id, false).await;
    let mut observer = socket(&service, &thread, id, true).await;
    observer.send(sum_line("intruder", 3, 4)).await.unwrap();
    owner.send(sum_line("owner", 2, 3)).await.unwrap();
    assert!(until_seen(&mut observer, "owner-5").await);
    let back = service
        .json(&format!("/api/threads/{thread}/terminals/{id}/scrollback"))
        .await;
    assert!(!back["text"].as_str().unwrap().contains("intruder-7"));
    let cleared = service
        .client
        .delete(format!(
            "{}/api/threads/{thread}/terminals/{id}/scrollback",
            service.url
        ))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(cleared.status(), 204);
    let back = service
        .json(&format!("/api/threads/{thread}/terminals/{id}/scrollback"))
        .await;
    assert!(!back["text"].as_str().unwrap().contains("owner-5"));
    service.stop().await;
}

#[tokio::test]
async fn scripts_come_from_the_project_file_and_need_trust() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let body = service.json(&format!("/api/threads/{thread}")).await;
    let cwd = std::path::PathBuf::from(body["cwd"].as_str().unwrap());
    #[cfg(windows)]
    let file = r#"{"scripts":[{"name":"Say hi","command":"echo script-11"}]}"#;
    #[cfg(not(windows))]
    let file = r#"{"scripts":[{"name":"Say hi","command":"echo script-$((5+6))"}]}"#;
    std::fs::write(cwd.join("orbyn.json"), file).unwrap();
    let view = service
        .json(&format!("/api/threads/{thread}/scripts"))
        .await;
    assert_eq!(view["path"], "orbyn.json");
    assert_eq!(view["file"]["scripts"][0]["name"], "Say hi");
    let (code, info) = service
        .send(
            &format!("/api/threads/{thread}/scripts"),
            json!({ "name": "Say hi" }),
        )
        .await;
    assert_eq!(code, 201, "{info}");
    assert_eq!(info["script"], "Say hi");
    let id = info["id"].as_str().unwrap();
    support::poll_until(Duration::from_secs(40), || async {
        let back = service
            .json(&format!("/api/threads/{thread}/terminals/{id}/scrollback"))
            .await;
        back["text"]
            .as_str()
            .unwrap()
            .contains("script-11")
            .then_some(())
    })
    .await
    .expect("the script's output stays readable");
    let (code, _) = service
        .send(
            &format!("/api/threads/{thread}/scripts"),
            json!({ "name": "Not there" }),
        )
        .await;
    assert_eq!(code, 404);
    let audit = service.audit(&thread).await;
    assert!(audit.iter().any(|row| row["action"] == "script.run"));
    service.stop().await;
}

#[tokio::test]
async fn an_untrusted_folder_opens_no_terminal() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let folder = dir.path().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let project = service.project(&folder, false).await;
    let thread = service.thread(&project, "codex").await;
    let (code, body) = service
        .send(&format!("/api/threads/{thread}/terminals"), json!({}))
        .await;
    assert_eq!(
        (code, body["code"].as_str()),
        (403, Some("folder_untrusted"))
    );
    service.stop().await;
}

#[tokio::test]
async fn a_settle_script_runs_in_the_threads_own_worktree() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let repo = dir.path().join("settling");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(
        repo.join("orbyn.json"),
        r#"{"scripts":[{"name":"Tidy","command":"echo done> settled-here","runOnSettle":true}]}"#,
    )
    .unwrap();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-qm",
            "x",
        ],
    ] {
        let status = std::process::Command::new("git")
            .args(&args)
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(status.success());
    }
    let project = service.project(&repo, true).await;
    let (code, thread) = service
        .send(
            "/api/threads",
            json!({
                "project_id": project, "engine": "codex", "model": null, "title": null,
                "worktree": "tidy", "skill_profile": null,
            }),
        )
        .await;
    assert_eq!(code, 201, "{thread}");
    let id = thread["id"].as_str().unwrap();
    let worktree = std::path::PathBuf::from(thread["cwd"].as_str().unwrap());
    let (code, body) = service.patch(id, json!({ "settled": true })).await;
    assert_eq!(code, 200, "{body}");
    let marker = worktree.join("settled-here");
    support::poll_until(Duration::from_secs(5), || {
        std::future::ready(marker.exists().then_some(()))
    })
    .await;
    assert!(marker.exists(), "the script ran in the worktree");
    assert!(
        !repo.join("settled-here").exists(),
        "and not in the primary clone"
    );
}

#[tokio::test]
async fn open_attention_items_are_read_for_a_known_thread_only() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    // A plain shell never waits, so a known thread lists nothing.
    let listed = service
        .json(&format!("/api/threads/{thread}/terminal-attention"))
        .await;
    assert_eq!(listed, json!({ "items": [] }));
    let missing = service
        .get("/api/threads/no-such-thread/terminal-attention")
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn browser_requests_follow_the_owning_shell_and_skip_observers() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let route = format!("/api/threads/{thread}/terminals");
    let (status, named) = service
        .send(&format!("{route}?browser=true"), json!({}))
        .await;
    assert_eq!(status, 201);
    let id = named["id"].as_str().unwrap();
    let second = TempDir::new();
    let (other, other_thread) = setup(&second, Options::default(), "codex").await;
    assert_ne!(thread, other_thread);
    let host = other.url.replacen("http", "ws", 1);
    let url = format!(
        "{host}/ws/terminal/{other_thread}?token={}&browser=true",
        other.token
    );
    let missing = connect_async(format!("{url}&observe=true")).await;
    assert!(
        matches!(missing, Err(tokio_tungstenite::tungstenite::Error::Http(response)) if response.status() == 404)
    );
    let mut main = connect_async(url).await.unwrap().0;
    let mut split = socket(&service, &thread, id, false).await;
    let mut observer = socket(&service, &thread, id, true).await;
    for (socket, terminal, owner) in [
        (&mut main, "main", &other_thread),
        (&mut split, id, &thread),
    ] {
        let line = "case \"$BROWSER\" in /tmp/orbyn-*/orbyn-browser) \"$BROWSER\" 'https://user:pwd@localhost/' ; \"$BROWSER\" 'http://localhost:8123/a?b=1&c=2' ;; esac\r";
        socket
            .send(Message::binary(line.as_bytes().to_vec()))
            .await
            .unwrap();
        let frame = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Message::Text(text) = socket.next().await.unwrap().unwrap() {
                    break serde_json::from_str::<Value>(&text).unwrap();
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(
            frame,
            json!({"type":"browser.open", "threadId":owner, "terminalId":terminal,
            "url":"http://localhost:8123/a?b=1&c=2"})
        );
    }
    split.send(sum_line("complete", 2, 3)).await.unwrap();
    assert!(until_seen(&mut observer, "complete-5").await);

    // Socket negotiation alone cannot change an older client's shell environment.
    let legacy = open(&service, &thread, json!({})).await;
    let mut plain = socket(&service, &thread, legacy["id"].as_str().unwrap(), false).await;
    plain
        .send(Message::binary(b"echo legacy-${BROWSER-unset}\r".to_vec()))
        .await
        .unwrap();
    assert!(until_seen(&mut plain, "legacy-unset").await);
    other.stop().await;
    service.stop().await;
}
