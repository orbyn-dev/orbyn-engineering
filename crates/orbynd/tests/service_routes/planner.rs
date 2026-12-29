use crate::support::{Options, Service, TempDir};
use reqwest::{Method, RequestBuilder};
use serde_json::{Value, json};
use std::{fs, io::Read};

const LINK: &str = "/api/connected/planner";
const PROGRESS: &str = "/api/connected/planner/progress";

#[tokio::test]
async fn planner_titles_keep_safe_names_and_hide_prompt_sources() {
    let dir = TempDir::new();
    let s = start(&dir);
    let token = issue(&s).await;
    let db = rusqlite::Connection::open(dir.path().join("data/orbyn.sqlite3")).unwrap();
    db.execute_batch(
        "INSERT INTO projects(id,name,path,trusted,is_git,created_at)
        VALUES ('p','Repo','private',1,1,'2026-01-01T00:00:00Z')",
    )
    .unwrap();
    for (id, title) in [
        ("a", "Generated summary"),
        ("b", "Renamed"),
        ("c", "Fix the build"),
        ("d", "## FIX   the..."),
        ("e", "Fix the\u{2026}"),
        ("f", "Imported"),
        ("g", "Delegated"),
        ("h", "Missing"),
        ("i", &format!("Safe {token}")),
    ] {
        db.execute(
            "INSERT INTO threads(id,project_id,title,engine,cwd,next_seq,created_at,updated_at)
            VALUES (?1,'p',?2,'codex','private',2,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            [id, title],
        )
        .unwrap();
        if id != "h" {
            db.execute(
                "INSERT INTO thread_messages(thread_id,run_key,message_id,seq,role,ts,text)
            VALUES (?1,'',?1,1,'user','2026-01-01T00:00:00Z','> Please fix THE   build today')",
                [id],
            )
            .unwrap();
        }
    }
    db.execute_batch(
        "UPDATE threads SET imported_at=created_at WHERE id='f';
        UPDATE threads SET parent_thread_id='a',relation='subagent' WHERE id='g'",
    )
    .unwrap();
    let result = progress(&s, &token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let names: Vec<_> = result["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["title"].as_str().unwrap())
        .collect();
    assert!(!result.to_string().contains(&token));
    assert_eq!(
        names,
        [
            "Generated summary",
            "Renamed",
            "New thread",
            "New thread",
            "New thread",
            "New thread",
            "New thread",
            "New thread",
            "Safe [redacted]"
        ]
    );
}

#[tokio::test]
async fn planner_threads_are_live_neutral_sorted_and_bounded() {
    let dir = TempDir::new();
    let s = start(&dir);
    let token = issue(&s).await;
    let db = rusqlite::Connection::open(dir.path().join("data/orbyn.sqlite3")).unwrap();
    db.execute_batch(
        "
 INSERT INTO projects(id,name,path,trusted,is_git,created_at,scratch) VALUES
 ('p1','orbyn-planner','private',1,0,'2026-01-01T00:00:00Z',0),
 ('scratch','private','hidden',1,0,'2026-01-01T00:00:00Z',1);
 WITH RECURSIVE ids(n) AS (SELECT 0 UNION ALL SELECT n+1 FROM ids WHERE n<202)
 INSERT INTO threads(id,project_id,title,engine,cwd,next_seq,created_at,updated_at,archived_at)
 SELECT printf('t%03d',n),CASE WHEN n=202 THEN 'scratch' ELSE 'p1' END,
 'private prompt','codex','private',1,'2026-01-01T00:00:00Z',
 CASE WHEN n=200 THEN '2026-12-29T15:20:00Z' ELSE '2026-12-29T15:19:00Z' END,
 CASE WHEN n=201 THEN '2026-12-29T15:21:00Z' END FROM ids;
 INSERT INTO runs(id,thread_id,engine,state,owner_epoch,started_at)
 VALUES ('r1','t000','codex','awaiting_approval','test','2026-12-29T15:19:00Z'),
        ('r2','t001','codex','running','test','2026-12-29T15:19:00Z'),
        ('r3','t002','codex','failed','test','2026-12-29T15:19:00Z');",
    )
    .unwrap();
    let all = progress(&s, &token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(all["projects"], json!([{"id":"p1","name":"orbyn-planner"}]));
    assert_eq!(all["truncated"], true);
    assert_eq!(all["items"].as_array().unwrap().len(), 200);
    assert_eq!(all["items"][0]["key"], "thread:t200");
    assert_eq!(all["items"][1]["key"], "thread:t000");
    assert_eq!(all["items"][1]["state"], "needs_you");
    assert_eq!(all["items"][2]["state"], "running");
    assert_eq!(all["items"][3]["state"], "failed");
    assert!(!all.to_string().contains("private"));
    let recent = progress(&s, &token)
        .query(&[("since", "2026-12-29T16:19:59+01:00")])
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(recent["truncated"], false);
    assert_eq!(
        recent["items"],
        json!([{"key":"thread:t200","project_id":"p1","kind":"thread","title":"New thread","state":"open","number":null,"url":null,"updated_at":"2026-12-29T15:20:00Z","merged_at":null}])
    );
    db.execute(
        "UPDATE projects SET scratch=1, removed_at='2026-12-29T15:22:00Z' WHERE id='p1'",
        [],
    )
    .unwrap();
    let removed = progress(&s, &token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(removed["projects"], json!([]));
    assert_eq!(removed["items"], json!([]));
}

#[tokio::test]
async fn planner_remote_session_cannot_read_progress() {
    let dir = TempDir::new();
    let mut options = Options::isolated(&dir);
    options.args = vec![
        "--remote".into(),
        "--tls-terminated".into(),
        "--parent-stdin".into(),
    ];
    let s = Service::start(&dir.path().join("data"), options);
    let token = issue(&s).await;
    let session = s
        .client
        .post(format!("{}/auth/session", s.url))
        .json(&json!({"key":s.access_key}))
        .send()
        .await
        .unwrap();
    let cookie = session.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let get = |path: &str| {
        s.client
            .get(format!("{}{path}", s.url))
            .header("cookie", cookie)
    };
    assert_eq!(status(get("/api/projects")).await, 200);
    assert_eq!(status(get(PROGRESS)).await, 401);
    assert_eq!(status(progress(&s, &token)).await, 200);
}

fn start(dir: &TempDir) -> Service {
    let mut options = Options::isolated(dir);
    options.args.push("--parent-stdin".into());
    options
        .env
        .push(("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into()));
    options.env.push(("ORBYN_LOG".into(), "debug".into()));
    Service::start(&dir.path().join("data"), options)
}

fn person(s: &Service, method: Method) -> RequestBuilder {
    s.client
        .request(method, format!("{}{LINK}", s.url))
        .bearer_auth(&s.token)
        .header("x-orbyn-person", s.person_key.as_ref().unwrap())
}
async fn issue(s: &Service) -> String {
    let response = person(s, Method::POST).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let body = response.json::<Value>().await.unwrap();
    let token = body["token"].as_str().unwrap();
    assert_eq!(token.strip_prefix("orbyn_planner_").unwrap().len(), 64);
    token.into()
}
async fn status(request: RequestBuilder) -> u16 {
    request.send().await.unwrap().status().as_u16()
}
fn progress(s: &Service, token: &str) -> RequestBuilder {
    s.client
        .get(format!("{}{PROGRESS}", s.url))
        .bearer_auth(token)
}

#[tokio::test]
async fn planner_clean_stop_removes_only_its_own_url() {
    let dir = TempDir::new();
    let file = dir.path().join("data/planner-link.json");
    let mut s = start(&dir);
    issue(&s).await;
    assert!(file.exists());
    drop(s.child.stdin.take());
    s.stop().await;
    assert!(!file.exists());
    let mut s = start(&dir);
    let other = r#"{"url":"http://127.0.0.1:1"}"#;
    fs::write(&file, other).unwrap();
    assert_eq!(status(person(&s, Method::DELETE)).await, 204);
    drop(s.child.stdin.take());
    s.stop().await;
    assert_eq!(fs::read_to_string(file).unwrap(), other);
}

#[test]
fn planner_routes_are_classified() {
    let table: Value = serde_json::from_str(include_str!("../routes.json")).unwrap();
    for row in [
        json!(["GET", PROGRESS, "local"]),
        json!(["GET", LINK, "local"]),
        json!(["POST", LINK, "person"]),
        json!(["DELETE", LINK, "person"]),
    ] {
        assert!(
            table["protected"].as_array().unwrap().contains(&row),
            "{row}"
        );
    }
}

#[tokio::test]
async fn planner_opens_only_exact_progress_get() {
    let dir = TempDir::new();
    let s = start(&dir);
    let token = issue(&s).await;
    assert_eq!(status(progress(&s, &token)).await, 200);
    let mcp = s
        .client
        .post(format!("{}/mcp/{token}", s.url))
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
    assert_eq!(status(mcp).await, 404);
    let table: Value = serde_json::from_str(include_str!("../routes.json")).unwrap();
    for row in table["protected"].as_array().unwrap() {
        let method = row[0].as_str().unwrap();
        let path = row[1]
            .as_str()
            .unwrap()
            .split('/')
            .map(|p| if p.starts_with('{') { "x" } else { p })
            .collect::<Vec<_>>()
            .join("/");
        if path == PROGRESS && method == "GET" {
            continue;
        }
        let request = s
            .client
            .request(method.parse().unwrap(), format!("{}{path}", s.url))
            .bearer_auth(&token);
        assert_eq!(status(request).await, 401, "{method} {path}");
    }
    for path in [
        "/api/connected/planner/Progress",
        "/api/connected/planner/progress/",
        "/api/connected/planner/%70rogress",
        "/api/connected//planner/progress",
        "/mcp/x",
    ] {
        assert!(status(s.client.get(format!("{}{path}", s.url)).bearer_auth(&token)).await >= 400);
    }
    for method in [Method::HEAD, Method::OPTIONS, Method::POST] {
        assert!(
            status(
                s.client
                    .request(method, format!("{}{PROGRESS}", s.url))
                    .bearer_auth(&token)
            )
            .await
                >= 400
        );
    }
    for path in [PROGRESS, "/api/stream", "/ws/terminal/x"] {
        assert!(
            status(
                s.client
                    .get(format!("{}{path}", s.url))
                    .query(&[("token", &token)])
            )
            .await
                >= 400
        );
    }
}

#[tokio::test]
async fn planner_replacement_revocation_and_discovery_keep_secrets_private() {
    let dir = TempDir::new();
    let mut s = start(&dir);
    let file = dir.path().join("data/planner-link.json");
    assert!(!file.exists());
    assert_eq!(
        s.json(LINK).await,
        json!({"connected":false,"created_at":null})
    );
    let old = issue(&s).await;
    let token = issue(&s).await;
    assert_eq!(status(progress(&s, &old)).await, 401);
    let grant = dir.path().join("data/planner-token.json");
    let stored: Value = serde_json::from_slice(&fs::read(&grant).unwrap()).unwrap();
    assert_eq!(stored.as_object().unwrap().len(), 2);
    assert_eq!(
        stored["sha256"],
        orbyn_core::util::sha256_hex(token.as_bytes())
    );
    assert!(!stored.to_string().contains(&token));
    let state = s.json(LINK).await;
    assert!(state["created_at"].is_string());
    assert_eq!(
        state,
        json!({"connected":true,"created_at":state["created_at"]})
    );
    let link = || serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(link(), json!({"url":s.url}));
    let mut found = Vec::new();
    super::person_key::files_holding(&dir.path().join("data"), token.as_bytes(), &mut found);
    assert!(found.is_empty(), "a file contains the Planner credential");
    let mut first_log = s.child.stderr.take().unwrap();
    let mut s = s.restart();
    let mut issued = String::new();
    first_log.read_to_string(&mut issued).unwrap();
    assert!(!issued.contains(&token) && !issued.contains(&old));
    assert_eq!(link(), json!({"url":s.url}));
    assert_eq!(status(progress(&s, &token)).await, 200);
    assert_eq!(status(person(&s, Method::DELETE)).await, 204);
    assert!(!file.exists());
    assert!(!grant.exists());
    let denied = progress(&s, &token).send().await.unwrap();
    assert_eq!(denied.status(), 401);
    assert!(!denied.text().await.unwrap().contains(&token));
    assert_eq!(status(progress(&s, &token)).await, 401);
    // Closing the parent pipe flushes the real shutdown log, even on an idle service.
    let mut stderr = s.child.stderr.take().unwrap();
    drop(s.child.stdin.take());
    s.stop().await;
    let mut log = String::new();
    stderr.read_to_string(&mut log).unwrap();
    assert!(log.contains("stopping"), "missing shutdown log");
    assert!(!log.contains(&token), "the service logged the credential");
    let db = rusqlite::Connection::open(dir.path().join("data/orbyn.sqlite3")).unwrap();
    let count:i64=db.query_row("SELECT count(*) FROM audit_events WHERE instr(detail || target || actor || action, ?1)>0",[&token],|r|r.get(0)).unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn planner_progress_allowlist_and_since() {
    let dir = TempDir::new();
    let s = start(&dir);
    let token = issue(&s).await;
    assert_eq!(
        status(progress(&s, &token).query(&[("since", "yesterday")])).await,
        400
    );
    let body = progress(&s, &token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(body["generated_at"].is_string());
    assert_eq!(
        body,
        json!({"version":1,"generated_at":body["generated_at"],"truncated":false,"projects":[],"items":[]})
    );
}

#[tokio::test]
async fn planner_refuses_foreign_host_and_every_origin() {
    let dir = TempDir::new();
    let s = start(&dir);
    let token = issue(&s).await;
    for (name, value) in [
        ("host", "foreign.invalid"),
        ("origin", "https://foreign.invalid"),
        ("origin", &s.url),
        ("origin", "tauri://localhost"),
    ] {
        assert_eq!(status(progress(&s, &token).header(name, value)).await, 403);
    }
}

#[tokio::test]
async fn planner_keeps_service_and_person_access_separate() {
    let dir = TempDir::new();
    let s = start(&dir);
    assert_eq!(status(s.get("/api/projects")).await, 200);
    assert_eq!(status(s.post(LINK)).await, 403);
    assert_eq!(
        status(
            s.client
                .delete(format!("{}{LINK}", s.url))
                .bearer_auth(&s.token)
        )
        .await,
        403
    );
    issue(&s).await;
    assert_eq!(status(s.get(PROGRESS)).await, 401);
    assert_eq!(
        status(
            s.get(PROGRESS)
                .header("x-orbyn-person", s.person_key.as_ref().unwrap())
        )
        .await,
        401
    );
}
