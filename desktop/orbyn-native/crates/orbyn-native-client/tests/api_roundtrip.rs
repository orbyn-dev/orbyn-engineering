use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use orbyn_contracts::{
    AddProject, AnswerQuestion, ApprovalState, CloneProject, CreateMemoryInput, CreateThread,
    DecideApproval, MemoryScope, NewProject, QuestionState, RenameProject, SetPreferences,
    SkillProfile, StartRun, SteerRun, UpdateMemoryInput, UpdateSessionPlan, UpdateThread,
};
use orbyn_native_client::api::SubscribeTopicRequest;
use orbyn_native_client::{AuthCredentials, ClientError, OrbyndClient};
use serde::de::DeserializeOwned;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone)]
struct RecordedReq {
    method: String,
    target: String,
    headers: BTreeMap<String, String>,
}

struct Reply {
    status: u16,
    content_type: &'static str,
    body: String,
}

impl Reply {
    fn json(status: u16, s: impl Into<String>) -> Self {
        Self {
            status,
            content_type: "application/json",
            body: s.into(),
        }
    }
    fn ok(s: impl Into<String>) -> Self {
        Self::json(200, s)
    }
    fn empty(status: u16) -> Self {
        Self {
            status,
            content_type: "application/json",
            body: String::new(),
        }
    }
}

fn j<T: DeserializeOwned>(s: &str) -> T {
    serde_json::from_str(s).expect("fixture")
}

fn has_target(reqs: &Arc<Mutex<Vec<RecordedReq>>>, t: &str) -> bool {
    reqs.lock().expect("lock").iter().any(|r| r.target == t)
}

macro_rules! ok {
    ($expr:expr, $msg:expr) => {
        $expr.await.expect($msg)
    };
}

async fn read_http_request(socket: &mut tokio::net::TcpStream) -> RecordedReq {
    let (mut buf, mut tmp) = (Vec::new(), [0u8; 4096]);
    let header_end = loop {
        let n = socket.read(&mut tmp).await.expect("read");
        assert!(n > 0, "unexpected EOF before headers");
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.split("\r\n");
    let mut parts = lines.next().expect("line").split_whitespace();
    let method = parts.next().expect("method").to_owned();
    let target = parts.next().expect("target").to_owned();
    let (mut headers, mut clen) = (BTreeMap::new(), 0usize);
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let (key, val) = (k.trim().to_ascii_lowercase(), v.trim().to_owned());
            if key == "content-length" {
                clen = val.parse().unwrap_or(0);
            }
            headers.insert(key, val);
        }
    }
    let mut body_len = buf.len() - header_end;
    while body_len < clen {
        let n = socket.read(&mut tmp).await.expect("body");
        if n == 0 {
            break;
        }
        body_len += n;
    }
    RecordedReq {
        method,
        target,
        headers,
    }
}

async fn spawn_router(
    handler: impl Fn(&str, &str) -> Reply + Send + Sync + 'static,
) -> (OrbyndClient, Arc<Mutex<Vec<RecordedReq>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let rec_clone = Arc::clone(&recorded);
    let handler = Arc::new(handler);

    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let req = read_http_request(&mut socket).await;
            let reply = handler(&req.method, &req.target);
            rec_clone.lock().expect("lock").push(req);
            let reason = match reply.status {
                201 => "Created",
                202 => "Accepted",
                204 => "No Content",
                500 => "Internal Server Error",
                _ => "OK",
            };
            let head = format!(
                "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                reply.status,
                reply.content_type,
                reply.body.len()
            );
            socket.write_all(head.as_bytes()).await.expect("head");
            if !reply.body.is_empty() {
                socket.write_all(reply.body.as_bytes()).await.expect("body");
            }
        }
    });

    let creds = AuthCredentials::new("tok-roundtrip", Some("pk-roundtrip".into()));
    let client = OrbyndClient::new(&format!("http://{addr}"), creds).expect("client");
    (client, recorded)
}

const PROJ_JSON: &str = r#"{"id":"p1","name":"orbyn","path":"/repo","trusted":true,"is_git":true,"created_at":"2026-01-01T00:00:00Z"}"#;
const THREAD_JSON: &str = r#"{"id":"t1","project_id":"p1","title":"Fix bug","engine":"claude","model":"sonnet","cwd":"/repo","worktree":null,"skill_profile":null,"active_run":null,"last_run_state":null,"created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:01:00Z"}"#;
const RUN_JSON: &str = r#"{"id":"r1","thread_id":"t1","state":"admitted","error":null,"started_at":"2026-01-01T00:00:00Z","ended_at":null}"#;
const APPROVAL_JSON: &str = r#"{"id":"a1","thread_id":"t1","run_id":"r1","kind":"command","summary":"cargo test","detail":{},"state":"pending","decided_by":null,"decided_at":null,"created_at":"2026-01-01T00:00:00Z","via":null}"#;
const QUESTION_JSON: &str = r#"{"id":"q1","thread_id":"t1","run_id":"r1","questions":[],"state":"pending","answers":null,"attachments":null,"decided_by":null,"decided_at":null,"created_at":"2026-01-01T00:00:00Z"}"#;
const SETTINGS_JSON: &str = r#"{"auto_settle":{"after_days":null,"on_merge":false,"keep_pull_requests":true},"snooze_presets":[],"title_instructions":null}"#;

#[tokio::test]
async fn workspace_and_threads_api_roundtrips() {
    let (client, recorded) = spawn_router(|method, target| {
        let path = target.split('?').next().unwrap_or(target);
        match (method, path) {
            ("GET", "/api/health/dependencies") => Reply::ok(r#"{"checked_at":"2026-01-01T00:00:00Z","github":{"host":"github.com","checked":true,"reachable":true,"status":200,"latency_ms":12,"message":null},"providers":[]}"#),
            ("GET" | "PUT", "/api/settings") => Reply::ok(SETTINGS_JSON),
            ("GET" | "PUT", "/api/preferences") => Reply::ok("[]"),
            ("GET", "/api/workspace") => Reply::ok(r#"{"configured":true,"default_url":"https://example.com","library":null,"targets":[]}"#),
            ("POST", "/api/projects/add" | "/api/projects/create" | "/api/projects/clone") => Reply::json(201, PROJ_JSON),
            ("PATCH", "/api/projects/p1") | ("POST", "/api/projects/p1/trust") => Reply::ok(PROJ_JSON),
            ("DELETE", "/api/projects/p1") => Reply::ok(r#"{"files_removed":false,"kept_path":null}"#),
            ("POST", "/api/threads") => Reply::json(201, THREAD_JSON),
            ("GET" | "PATCH", "/api/threads/t1") => Reply::ok(THREAD_JSON),
            ("DELETE", "/api/threads/t1") | ("DELETE", "/api/attachments/att1") => Reply::empty(204),
            ("GET", "/api/threads/t1/messages") => Reply::ok(r#"[{"message_id":"m1","seq":1,"role":"user","ts":"2026-01-01T00:00:00Z","text":"hi"}]"#),
            ("GET", "/api/threads/t1/items" | "/api/threads/t1/attachments") => Reply::ok("[]"),
            ("POST", "/api/threads/t1/runs") => Reply::json(202, RUN_JSON),
            ("POST", "/api/runs/r1/cancel") | ("POST", "/api/stream/s1/subscribe" | "/api/stream/s1/unsubscribe") => Reply::empty(204),
            ("POST", "/api/threads/t1/force-stop") => Reply::ok(r#"{"run_id":"r1","state":"cancelled"}"#),
            ("POST", "/api/threads/t1/steer") => Reply::json(202, r#"{"message_id":"sm1","state":"delivered"}"#),
            ("POST", "/api/threads/t1/attachments") => Reply::json(201, r#"{"id":"att1","thread_id":"t1","name":"note.txt","mime":"text/plain","size":5,"created_at":"2026-01-01T00:00:00Z"}"#),
            ("GET", "/api/attachments/att1/content") => Reply { status: 200, content_type: "text/plain", body: "hello".into() },
            ("GET", "/api/approvals") => Reply::ok(format!("[{APPROVAL_JSON}]")),
            ("POST", "/api/approvals/a1/decide") => Reply::ok(APPROVAL_JSON),
            ("GET", "/api/questions") => Reply::ok(format!("[{QUESTION_JSON}]")),
            ("POST", "/api/questions/q1/answer" | "/api/questions/q1/dismiss") => Reply::ok(QUESTION_JSON),
            ("POST", "/api/threads/t1/session-plan") => Reply::ok(r#"{"revision":1,"plan":null}"#),
            ("GET", "/api/threads/t1/session-plan/history") => Reply::ok(r#"[{"revision":1,"plan":null}]"#),
            _ => Reply::json(404, r#"{"error":"not_found"}"#),
        }
    }).await;

    let ok = ok!(client.health_dependencies(true), "health")
        .github
        .reachable;
    assert!(ok);
    let s = ok!(client.get_settings(), "settings");
    ok!(client.update_settings(&s), "up_settings");
    ok!(client.list_preferences(Some("p1")), "prefs");
    let sp_in = SetPreferences {
        values: BTreeMap::new(),
    };
    ok!(client.set_preferences(&sp_in), "sp");
    assert!(ok!(client.workspace_status(), "ws").configured);
    ok!(
        client.add_project(&AddProject {
            path: "/repo".into()
        }),
        "add"
    );
    let np = NewProject {
        name: "x".into(),
        readme: true,
        path: None,
    };
    ok!(client.create_project(&np), "new");
    let cp = CloneProject {
        url: "https://g.test/r".into(),
        name: None,
        path: None,
    };
    ok!(client.clone_project(&cp), "clone");
    ok!(
        client.rename_project("p1", &RenameProject { name: "new".into() }),
        "ren"
    );
    ok!(client.delete_project("p1", true, false), "del");
    ok!(client.trust_project("p1"), "trust");

    ok!(client.get_thread("t1"), "get_t");
    let ct: CreateThread = j(
        r#"{"project_id":"p1","engine":"claude","model":null,"title":null,"worktree":null,"skill_profile":null}"#,
    );
    ok!(client.create_thread(&ct), "create_t");
    ok!(
        client.update_thread("t1", &UpdateThread::default()),
        "upd_t"
    );
    ok!(client.rename_thread("t1", "Renamed"), "ren_t");
    ok!(client.set_thread_archived("t1", true), "arch_t");
    ok!(client.delete_thread("t1"), "del_t");
    assert_eq!(
        ok!(client.list_thread_messages("t1", Some(50)), "msgs").len(),
        1
    );
    ok!(client.list_thread_items("t1"), "items");
    ok!(
        client.send_turn("t1", &j::<StartRun>(r#"{"prompt":"go"}"#)),
        "turn"
    );
    ok!(client.cancel_run("r1"), "cancel");
    ok!(client.force_stop_thread("t1"), "fstop");
    ok!(
        client.steer_run("t1", &j::<SteerRun>(r#"{"prompt":"steer"}"#)),
        "steer"
    );
    ok!(client.list_attachments("t1"), "att_list");
    let att = ok!(
        client.upload_attachment("t1", "note.txt", "text/plain", b"hello".to_vec()),
        "up"
    );
    assert_eq!(att.id, "att1");
    let (ct_hdr, bytes) = ok!(client.attachment_content("att1"), "att_bytes");
    assert_eq!(ct_hdr.as_deref(), Some("text/plain"));
    assert_eq!(bytes, b"hello");
    ok!(client.delete_attachment("att1"), "del_att");
    assert_eq!(
        ok!(client.list_approvals(Some(ApprovalState::Pending)), "apps").len(),
        1
    );
    let da = DecideApproval {
        allow: true,
        remember: false,
        feedback: None,
    };
    ok!(client.decide_approval("a1", &da), "dec");
    ok!(client.approve_request("a1", true, None), "app");
    ok!(client.deny_request("a1", Some("no".into())), "deny");
    assert_eq!(
        ok!(
            client.list_questions(Some(QuestionState::Pending), Some("t1")),
            "qs"
        )
        .len(),
        1
    );
    let aq = AnswerQuestion {
        answers: BTreeMap::new(),
        attachments: None,
    };
    ok!(client.answer_question("q1", &aq), "ans");
    ok!(client.dismiss_question("q1"), "dis");
    let usp = UpdateSessionPlan {
        expected_revision: 0,
        plan: None,
    };
    ok!(client.update_session_plan("t1", &usp), "sp");
    ok!(client.session_plan_history("t1"), "sph");
    let sub = SubscribeTopicRequest {
        topic: "thread:t1".into(),
        last_seq: Some(4),
        epoch: Some("e1".into()),
    };
    ok!(client.subscribe_stream_topic("s1", &sub), "sub");
    ok!(client.unsubscribe_stream_topic("s1", "thread:t1"), "unsub");

    assert_eq!(recorded.lock().expect("lock").len(), 39);
    assert!(has_target(
        &recorded,
        "/api/threads/t1/attachments?name=note.txt"
    ));
    assert!(has_target(&recorded, "/api/approvals?state=pending"));
    assert!(has_target(
        &recorded,
        "/api/questions?state=pending&thread_id=t1"
    ));
    assert_eq!(
        recorded.lock().expect("lock")[0]
            .headers
            .get("authorization")
            .map(String::as_str),
        Some("Bearer tok-roundtrip")
    );
    assert_eq!(
        recorded.lock().expect("lock")[0]
            .headers
            .get("x-orbyn-person")
            .map(String::as_str),
        Some("pk-roundtrip")
    );
}

#[tokio::test]
async fn engines_catalog_partial_failure_skills_usage_memory() {
    let eng_claude = r#"{"id":"claude","name":"claude","tier":"native","capabilities":{"streaming":true,"approvals":true,"resume":true,"mcp":true,"sandbox":false,"managed":true,"skill_delivery":[]},"installed":true,"path":"/bin/eng","version":"1.0","auth":"logged_in","installer":"homebrew","latest":null,"support":"tested","update_command":null,"manual_hint":null,"sign_in_command":null,"updating":false,"problem":null}"#;
    let eng_codex = eng_claude.replace(r#""claude""#, r#""codex""#);
    let eng_uninst = r#"{"id":"uninst","name":"uninst","tier":"native","capabilities":{"streaming":false,"approvals":false,"resume":false,"mcp":false,"sandbox":false,"managed":false,"skill_delivery":[]},"installed":false,"path":null,"version":null,"auth":"unknown","installer":"unknown","latest":null,"support":"unknown","update_command":null,"manual_hint":null,"sign_in_command":null,"updating":false,"problem":null}"#;
    let mem = r#"{"id":"mem1","title":"t","lesson":"l","why":"w","scope":"personal","project_id":null,"saved_by":"user","status":"approved","created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z","checked_at":null}"#;

    let (client, recorded) = spawn_router(move |method, target| {
        let path = target.split('?').next().unwrap_or(target);
        match (method, path) {
            ("GET", "/api/engines") => Reply::ok(format!("[{eng_claude},{eng_codex},{eng_uninst}]")),
            ("POST", "/api/engines/refresh") => Reply::ok(format!("[{eng_claude}]")),
            ("GET", "/api/engines/claude/models") => Reply::ok(r#"{"engine":"claude","source":"engine","models":[{"id":"sonnet-4","label":"Sonnet 4","description":null,"is_default":true,"custom":false,"options":[]}],"error":null,"checked_at":"2026-01-01T00:00:00Z"}"#),
            ("GET", "/api/engines/codex/models") => Reply::json(500, r#"{"error":"codex down"}"#),
            ("GET", "/api/providers") => Reply::ok(r#"{"providers":[],"install_commands":{}}"#),
            ("GET", "/api/skills") => Reply::ok(r#"{"version":"1","digest":"abc","signature_valid":true,"source":null,"skills":[]}"#),
            ("GET", "/api/skills/profiles") => Reply::ok(r#"[{"id":"sp1","name":"default","skills":["tdd"]}]"#),
            ("POST", "/api/skills/profiles") => Reply::json(201, r#"{"id":"sp2","name":"custom","skills":[]}"#),
            ("DELETE", "/api/skills/profiles/sp2") | ("DELETE", "/api/memory/mem1") => Reply::empty(204),
            ("GET", "/api/usage") => Reply::ok(r#"{"host_id":"h1","scanned_at":"2026-01-01T00:00:00Z","engines":[]}"#),
            ("GET", "/api/limits") => Reply::ok(r#"{"pooled":[],"engines":[],"unavailable":[]}"#),
            ("GET", "/api/threads/t1/limits") => Reply::ok(r#"{"engine":"claude","checked_at":"2026-01-01T00:00:00Z","limits":{}}"#),
            ("GET", "/api/threads/t1/usage") => Reply::ok("null"),
            ("GET", "/api/memory") => Reply::ok(r#"{"entries":[],"pending_count":0,"total_count":0,"mcp_running":true}"#),
            ("POST", "/api/memory") => Reply::json(201, mem),
            ("PATCH", "/api/memory/mem1") => Reply::ok(mem),
            _ => Reply::json(404, r#"{"error":"not_found"}"#),
        }
    }).await;

    let catalog = ok!(client.cross_provider_model_catalog(false), "catalog");
    assert_eq!(catalog.groups.len(), 2);
    assert_eq!(catalog.entries.len(), 1);
    assert!(catalog.groups[0].error.is_none());
    assert!(
        catalog.groups[1]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("500"))
    );

    ok!(client.list_engines(), "engines");
    ok!(client.refresh_engines(), "refresh");
    ok!(client.list_providers(), "providers");
    ok!(client.skills_status(), "skills");
    ok!(client.list_skill_profiles(), "profiles");
    let sp = SkillProfile {
        id: "sp2".into(),
        name: "custom".into(),
        skills: vec![],
    };
    ok!(client.save_skill_profile(&sp), "save");
    ok!(client.delete_skill_profile("sp2"), "del_sp");
    ok!(client.usage_report(Some(7), Some("dev1")), "usage");
    ok!(client.limits_overview(true), "limits");
    ok!(client.thread_limits("t1", true), "tlimits");
    assert!(ok!(client.thread_usage("t1"), "tusage").is_none());
    ok!(
        client.list_memory(Some("personal"), Some("p1"), Some("rust")),
        "mem"
    );
    let cm = CreateMemoryInput {
        title: "t".into(),
        lesson: "l".into(),
        why: None,
        scope: MemoryScope::Personal,
        project_id: None,
        saved_by: None,
    };
    ok!(client.create_memory(&cm), "cmem");
    let um = UpdateMemoryInput {
        title: Some("t2".into()),
        lesson: None,
        why: None,
    };
    ok!(client.update_memory("mem1", &um), "umem");
    ok!(client.delete_memory("mem1"), "dmem");

    assert!(has_target(&recorded, "/api/usage?days=7&device=dev1"));
    assert!(has_target(
        &recorded,
        "/api/memory?scope=personal&project_id=p1&q=rust"
    ));
    assert!(matches!(
        client.get_settings().await,
        Err(ClientError::UnexpectedStatus { status: 404, .. })
    ));
}
