use std::io::Cursor;
use std::path::Path;

use serde_json::{Value, json};

use super::*;
use crate::agents::history_import::Kind;
use crate::store::{NewProject, NewThread};
use crate::{CoreConfig, testing::TempDir};

fn core(dir: &TempDir) -> Core {
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    Core::open(config).unwrap()
}

fn project(core: &Core, dir: &TempDir) -> String {
    let path = dir.path().join("work");
    std::fs::create_dir_all(&path).unwrap();
    core.store
        .add_project(NewProject {
            path: path.to_str().unwrap(),
            name: "work",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap()
        .id
}

fn imported(core: &Core, project_id: &str, cwd: &str, engine: &str, session: &str) -> String {
    let (thread, _) = core
        .store
        .import_native_thread(
            NewThread {
                project_id: project_id.to_owned(),
                title: "Imported".into(),
                engine: engine.into(),
                model: None,
                cwd: cwd.into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            },
            session,
            &[],
        )
        .unwrap();
    thread.id
}

fn write(path: &Path, lines: &[Value]) -> Vec<u8> {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text: Vec<String> = lines.iter().map(ToString::to_string).collect();
    let bytes = text.join("\n").into_bytes();
    std::fs::write(path, &bytes).unwrap();
    bytes
}

fn claude_user(cwd: &str, session: &str, text: &str) -> Value {
    json!({
        "type": "user", "sessionId": session, "cwd": cwd,
        "message": {"role": "user", "content": [{"type": "text", "text": text}]},
    })
}

fn parse(engine: Kind, text: &str) -> Result<Vec<Mapped>> {
    parse_session(engine, Cursor::new(text.as_bytes()), None)
}

#[test]
fn claude_maps_text_thinking_tools_images_and_meta() {
    let text = [
        json!({"type": "summary", "summary": "ignored"}),
        json!({"type": "user", "isSidechain": true, "message": {"content": "SUBAGENT"}}),
        json!({"type": "user", "message": {"role": "user", "content": [
            {"type": "text", "text": "hello"},
            {"type": "tool_result", "tool_use_id": "t0", "content": "OUTPUT_SENTINEL"}
        ]}}),
        json!({"type": "assistant", "message": {"id": "a1", "role": "assistant", "content": [
            {"type": "thinking", "thinking": "THINKING_SENTINEL"},
            {"type": "text", "text": "answer"},
            {"type": "tool_use", "id": "t1", "name": "Read", "input": {"file_path": "/ARG_SENTINEL"}},
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}}
        ]}}),
        // Claude writes an assistant message repeatedly while it streams; the last line stands.
        json!({"type": "assistant", "message": {"id": "a2", "role": "assistant", "content": [
            {"type": "text", "text": "streamed"}
        ]}}),
        json!({"type": "assistant", "message": {"id": "a2", "role": "assistant", "content": [
            {"type": "text", "text": "complete"}
        ]}}),
        json!({"type": "system", "content": "META_SENTINEL"}),
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    let messages = parse(Kind::Claude, &text).unwrap();
    let pairs: Vec<(&str, &str)> = messages
        .iter()
        .map(|message| (message.role.as_str(), message.text.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("user", "hello"),
            ("assistant", "answer"),
            ("tool", "Read a file"),
            ("assistant", "[image]"),
            ("assistant", "complete"),
        ]
    );
    assert!(!format!("{messages:?}").contains("SUBAGENT"));
    assert!(!format!("{messages:?}").contains("THINKING_SENTINEL"));
    assert!(!format!("{messages:?}").contains("ARG_SENTINEL"));
    assert!(!format!("{messages:?}").contains("OUTPUT_SENTINEL"));
    assert!(!format!("{messages:?}").contains("META_SENTINEL"));
}

#[test]
fn codex_maps_event_messages_tools_thinking_and_duplicates() {
    let text = [
        json!({"type": "session_meta", "payload": {"id": "k1", "cwd": "/work", "cli_version": "0.166.0"}}),
        json!({"type": "turn_context", "payload": {"model": "gpt-5"}}),
        // The same prompt as a response item and an event; it appears once.
        json!({"type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "run it"}]}}),
        json!({"type": "event_msg", "payload": {"type": "user_message", "message": "run it"}}),
        json!({"type": "response_item", "payload": {"type": "reasoning", "summary": [{"type": "summary_text", "text": "THINKING_SENTINEL"}]}}),
        json!({"type": "response_item", "payload": {"type": "function_call", "name": "shell", "arguments": "{\"command\":\"curl ARG_SENTINEL\"}", "call_id": "c1"}}),
        json!({"type": "response_item", "payload": {"type": "function_call_output", "call_id": "c1", "output": "OUTPUT_SENTINEL"}}),
        json!({"type": "event_msg", "payload": {"type": "agent_message", "message": "done"}}),
        json!({"type": "response_item", "payload": {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "done"}]}}),
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    let messages = parse(Kind::Codex, &text).unwrap();
    let pairs: Vec<(&str, &str)> = messages
        .iter()
        .map(|message| (message.role.as_str(), message.text.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("user", "run it"),
            ("tool", "Ran a command"),
            ("assistant", "done"),
        ]
    );
    let debug = format!("{messages:?}");
    assert!(!debug.contains("THINKING_SENTINEL"));
    assert!(!debug.contains("ARG_SENTINEL"));
    assert!(!debug.contains("OUTPUT_SENTINEL"));
}

#[test]
fn an_unreadable_or_newer_session_is_refused() {
    assert!(parse(Kind::Claude, "not json").is_err());
    assert!(parse(Kind::Claude, "").is_err());
    assert!(parse(Kind::Codex, "{\"no\":\"conversation\"}\n").is_err());
    let newer_claude = json!({"type": "user", "version": "3.0.0",
        "message": {"content": "hello"}})
    .to_string();
    assert!(parse(Kind::Claude, &newer_claude).is_err());
    let newer_codex =
        json!({"type": "session_meta", "payload": {"id": "k1", "cli_version": "1.0.0"}})
            .to_string();
    assert!(parse(Kind::Codex, &newer_codex).is_err());
    let newer_shape = json!({"type": "user", "format_version": 2,
        "message": {"content": "hello"}})
    .to_string();
    assert!(parse(Kind::Claude, &newer_shape).is_err());
}

#[test]
fn a_page_is_the_last_fifty_or_the_one_before_the_cursor_and_the_cursor_is_bound_to_the_file() {
    let dir = TempDir::new();
    let core = core(&dir);
    let project_id = project(&core, &dir);
    let cwd = dir.path().join("work").to_str().unwrap().to_owned();
    let root = dir.path().join("history");
    let file = root.join("projects/-work/s-pages.jsonl");
    let lines: Vec<Value> = (0..120)
        .map(|at| claude_user(&cwd, "s-pages", &format!("message {at}")))
        .collect();
    let bytes = write(&file, &lines);
    let thread = imported(&core, &project_id, &cwd, "claude", "s-pages");

    let first = core.earlier_messages_in(&thread, None, &root).unwrap();
    assert_eq!(first.total, 120);
    assert_eq!(
        first.imported_at,
        core.store.thread(&thread).unwrap().imported_at.unwrap()
    );
    assert_eq!(first.messages.len(), 50);
    assert_eq!(first.messages[0].text, "message 70");
    assert_eq!(first.messages[49].text, "message 119");
    let cursor = first.next_before.clone().unwrap();

    let second = core
        .earlier_messages_in(&thread, Some(&cursor), &root)
        .unwrap();
    assert_eq!(second.messages[0].text, "message 20");
    assert_eq!(second.messages[49].text, "message 69");
    let cursor = second.next_before.clone().unwrap();

    let third = core
        .earlier_messages_in(&thread, Some(&cursor), &root)
        .unwrap();
    assert_eq!(third.messages.len(), 20);
    assert_eq!(third.messages[0].text, "message 0");
    assert!(third.next_before.is_none());
    assert_eq!(std::fs::read(&file).unwrap(), bytes);

    let changed = core.earlier_messages_in(&thread, Some("not-a-cursor"), &root);
    assert_eq!(
        changed.unwrap_err().code(),
        "bad_cursor",
        "a malformed cursor is its own refusal"
    );

    let mut appended = bytes.clone();
    appended.extend_from_slice(b"\n");
    appended.extend_from_slice(
        claude_user(&cwd, "s-pages", "appended")
            .to_string()
            .as_bytes(),
    );
    std::fs::write(&file, &appended).unwrap();
    let changed = core.earlier_messages_in(&thread, Some(&cursor), &root);
    assert_eq!(changed.unwrap_err().code(), "history_unreadable");
}

#[test]
fn missing_oversized_and_unreadable_files_are_history_unreadable() {
    let dir = TempDir::new();
    let core = core(&dir);
    let project_id = project(&core, &dir);
    let cwd = dir.path().join("work").to_str().unwrap().to_owned();
    let root = dir.path().join("history");
    let file = root.join("projects/-work/s-bad.jsonl");
    write(&file, &[claude_user(&cwd, "s-bad", "hello")]);
    let thread = imported(&core, &project_id, &cwd, "claude", "s-bad");

    std::fs::rename(&file, file.with_extension("moved")).unwrap();
    assert_eq!(
        core.earlier_messages_in(&thread, None, &root)
            .unwrap_err()
            .code(),
        "history_unreadable"
    );

    let oversized = file.with_file_name("s-big.jsonl");
    write(&oversized, &[claude_user(&cwd, "s-big", "hello")]);
    let big = imported(&core, &project_id, &cwd, "claude", "s-big");
    let handle = std::fs::OpenOptions::new()
        .write(true)
        .open(&oversized)
        .unwrap();
    handle.set_len(MAX_SESSION_BYTES + 1).unwrap();
    drop(handle);
    assert_eq!(
        core.earlier_messages_in(&big, None, &root)
            .unwrap_err()
            .code(),
        "history_unreadable"
    );

    let malformed = file.with_file_name("s-malformed.jsonl");
    write(
        &malformed,
        &[
            json!({"type": "user", "sessionId": "s-malformed", "cwd": cwd,
            "message": {"content": "hello"}}),
        ],
    );
    let bad = imported(&core, &project_id, &cwd, "claude", "s-malformed");
    std::fs::write(&malformed, "not json at all").unwrap();
    // The head no longer names the session, so the file cannot be resolved either.
    assert_eq!(
        core.earlier_messages_in(&bad, None, &root)
            .unwrap_err()
            .code(),
        "history_unreadable"
    );
}

#[test]
fn a_thread_without_an_import_record_is_not_imported_and_a_missing_thread_is_not_found() {
    let dir = TempDir::new();
    let core = core(&dir);
    let project_id = project(&core, &dir);
    let cwd = dir.path().join("work").to_str().unwrap().to_owned();
    let root = dir.path().join("history");
    let thread = core
        .store
        .import_transcript_thread(
            NewThread {
                project_id,
                title: "From a file".into(),
                engine: "claude".into(),
                model: None,
                cwd,
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            },
            &[],
            0,
        )
        .unwrap();
    assert_eq!(
        core.earlier_messages_in(&thread.id, None, &root)
            .unwrap_err()
            .code(),
        "not_imported"
    );
    assert!(matches!(
        core.earlier_messages_in("missing", None, &root),
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn a_read_writes_no_row_and_redacts_and_cuts_every_text() {
    let dir = TempDir::new();
    let core = core(&dir);
    let project_id = project(&core, &dir);
    let cwd = dir.path().join("work").to_str().unwrap().to_owned();
    let root = dir.path().join("history");
    let file = root.join("projects/-work/s-text.jsonl");
    let secret = "sk-ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let long = "x".repeat(20_000);
    let bytes = write(
        &file,
        &[
            claude_user(&cwd, "s-text", &format!("key {secret}")),
            claude_user(&cwd, "s-text", &long),
        ],
    );
    let thread = imported(&core, &project_id, &cwd, "claude", "s-text");
    let counts = || {
        let conn = core.store.reader();
        let count = |table: &str| -> i64 {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
        };
        (
            count("threads"),
            count("thread_events"),
            count("thread_messages"),
            count("audit_events"),
        )
    };
    let before = counts();
    let page = core.earlier_messages_in(&thread, None, &root).unwrap();
    assert_eq!(counts(), before);
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    // The redactor may fold the words before a key into its label; what matters is that the
    // key is gone and its marker stays.
    assert!(
        page.messages[0].text.ends_with("[hidden: API key]"),
        "{}",
        page.messages[0].text
    );
    assert!(page.messages[1].text.ends_with('…'));
    assert!(page.messages[1].text.len() <= 16 * 1024);
    assert!(!format!("{page:?}").contains(secret));
}

fn pi_head(id: &str, cwd: &str) -> Value {
    json!({"type": "session", "version": 3, "id": id, "timestamp": "2026-12-05T10:00:00.000Z", "cwd": cwd})
}

fn pi_msg(id: &str, parent: Option<&str>, role: &str, content: Value) -> Value {
    json!({"type": "message", "id": id, "parentId": parent,
        "timestamp": "2026-01-01T00:00:01.000Z",
        "message": {"role": role, "content": content}})
}

#[test]
fn pi_maps_the_active_branch_text_tools_and_images_only() {
    let text = [
        pi_head("p1", "/work"),
        json!({"type": "model_change", "id": "m0", "parentId": null, "provider": "ollama", "modelId": "q"}),
        pi_msg("u0", Some("m0"), "user", json!([{"type": "text", "text": "first"}])),
        pi_msg("a0", Some("u0"), "assistant", json!([
            {"type": "thinking", "thinking": "THINKING_SENTINEL"},
            {"type": "text", "text": "answer"},
            {"type": "toolCall", "id": "c", "name": "bash", "arguments": {"command": "ARG_SENTINEL"}}
        ])),
        pi_msg("t0", Some("a0"), "toolResult", json!([{"type": "text", "text": "OUTPUT_SENTINEL"}])),
        // An abandoned branch from `u0`, then the branch the session continues on.
        pi_msg("a1", Some("u0"), "assistant", json!([{"type": "text", "text": "ABANDONED"}])),
        pi_msg("u1", Some("t0"), "user", json!([{"type": "text", "text": "again"}, {"type": "image", "data": "AAAA"}])),
        pi_msg("a2", Some("u1"), "assistant", json!("plain string")),
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    let messages = parse(Kind::Pi, &text).unwrap();
    let pairs: Vec<(&str, &str)> = messages
        .iter()
        .map(|message| (message.role.as_str(), message.text.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("user", "first"),
            ("assistant", "answer"),
            ("tool", "Ran a command"),
            ("user", "again"),
            ("user", "[image]"),
            ("assistant", "plain string"),
        ]
    );
    let debug = format!("{messages:?}");
    for hidden in [
        "THINKING_SENTINEL",
        "ARG_SENTINEL",
        "OUTPUT_SENTINEL",
        "ABANDONED",
    ] {
        assert!(!debug.contains(hidden), "{hidden}");
    }
}

#[test]
fn a_pi_file_without_ids_reads_in_file_order_and_a_bad_one_is_refused() {
    let text = [
        pi_head("p2", "/work"),
        json!({"type": "message", "message": {"role": "user", "content": "one"}}),
        "not json".into(),
        json!({"type": "message", "message": {"role": "assistant", "content": "two"}}),
    ]
    .iter()
    .map(|line: &Value| match line.as_str() {
        Some(raw) => raw.to_owned(),
        None => line.to_string(),
    })
    .collect::<Vec<_>>()
    .join("\n");
    let messages = parse(Kind::Pi, &text).unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1].text, "two");
    assert!(parse(Kind::Pi, "").is_err());
    assert!(parse(Kind::Pi, "not json").is_err());
    assert!(parse(Kind::Pi, "{\"no\":\"conversation\"}\n").is_err());
    let newer = json!({"type": "session", "version": 4, "id": "p3", "cwd": "/work"}).to_string();
    assert!(parse(Kind::Pi, &newer).is_err());
    // A parent loop cannot be walked forever.
    let looped = [
        pi_head("p4", "/work"),
        pi_msg("x", Some("y"), "user", json!("a")),
        pi_msg("y", Some("x"), "user", json!("b")),
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    assert!(parse(Kind::Pi, &looped).is_err());
}

#[test]
fn an_imported_pi_thread_reads_its_earlier_messages_by_its_session_file() {
    let dir = TempDir::new();
    let core = core(&dir);
    let project_id = project(&core, &dir);
    let cwd = dir.path().join("work").to_str().unwrap().to_owned();
    let root = dir.path().join("pi-agent/sessions");
    let id = "019b0000-0000-7000-8000-0000000000bb";
    let file = root.join(format!("--work--/2026-12-05T10-00-00-000Z_{id}.jsonl"));
    let mut lines = vec![pi_head(id, &cwd)];
    let mut parent: Option<String> = None;
    for at in 0..60 {
        let role = if at % 2 == 0 { "user" } else { "assistant" };
        let entry = format!("e{at}");
        lines.push(pi_msg(
            &entry,
            parent.as_deref(),
            role,
            json!([{"type": "text", "text": format!("message {at}")}]),
        ));
        parent = Some(entry);
    }
    write(&file, &lines);
    let session = file.to_str().unwrap();
    let thread = imported(&core, &project_id, &cwd, "pi", session);
    // The thread resumes inside this file: what Pi appends afterwards is not "earlier".
    {
        use std::io::Write;
        let mut handle = std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap();
        let mut later = pi_msg(
            "late",
            Some("e59"),
            "user",
            json!([{"type": "text", "text": "after the import"}]),
        );
        later["timestamp"] = json!("2999-01-01T00:00:00.000Z");
        writeln!(handle).unwrap();
        write!(handle, "{later}").unwrap();
    }
    let bytes = std::fs::read(&file).unwrap();

    let first = core.earlier_messages_in(&thread, None, &root).unwrap();
    assert_eq!(first.source, "Pi");
    assert_eq!(first.total, 60);
    assert_eq!(first.messages.len(), 50);
    assert_eq!(first.messages[0].text, "message 10");
    assert_eq!(first.messages[0].role, "user");
    let cursor = first.next_before.unwrap();
    let second = core
        .earlier_messages_in(&thread, Some(&cursor), &root)
        .unwrap();
    assert_eq!(second.messages.len(), 10);
    assert_eq!(second.messages[0].text, "message 0");
    assert!(second.next_before.is_none());
    assert_eq!(std::fs::read(&file).unwrap(), bytes);

    // A session path outside the scanned folder, or no longer a file in it, is refused.
    let outside = dir.path().join("elsewhere.jsonl");
    write(&outside, &lines);
    let stray = imported(&core, &project_id, &cwd, "pi", outside.to_str().unwrap());
    assert_eq!(
        core.earlier_messages_in(&stray, None, &root)
            .unwrap_err()
            .code(),
        "history_unreadable"
    );
    std::fs::remove_file(&file).unwrap();
    assert_eq!(
        core.earlier_messages_in(&thread, None, &root)
            .unwrap_err()
            .code(),
        "history_unreadable"
    );
}

#[cfg(unix)]
#[test]
fn a_linked_pi_session_file_is_not_followed() {
    let dir = TempDir::new();
    let core = core(&dir);
    let project_id = project(&core, &dir);
    let cwd = dir.path().join("work").to_str().unwrap().to_owned();
    let root = dir.path().join("pi-agent/sessions");
    let real = dir.path().join("real.jsonl");
    write(
        &real,
        &[
            pi_head("019b0000-0000-7000-8000-0000000000cc", &cwd),
            pi_msg("u0", None, "user", json!("hi")),
        ],
    );
    let link =
        root.join("--work--/2026-12-05T10-00-00-000Z_019b0000-0000-7000-8000-0000000000cc.jsonl");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let thread = imported(&core, &project_id, &cwd, "pi", link.to_str().unwrap());
    assert_eq!(
        core.earlier_messages_in(&thread, None, &root)
            .unwrap_err()
            .code(),
        "history_unreadable"
    );
}
