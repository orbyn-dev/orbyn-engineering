//! `GET /api/issues/templates` and templated `POST /api/issues/item/create` at the real HTTP edge (docs/issues.md,
//! "Create, comment, react, templates and project binding"). The router and Core are real. GitHub uses a stand-in
//! `gh` shell script (Unix only); GitLab, Linear and Forgejo use local `TcpListener` stand-in servers wired through
//! `ORBYN_E2E_TRACKER_ORIGIN_*` and `ORBYN_E2E_MEMORY_CREDENTIALS=1`, recording every wire request they receive.

use crate::support;

use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine;
use serde_json::{Value, json};
use support::{Options, Service, TempDir};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

// Template previews stay untouched. Created issues get exactly one attribution paragraph
// after the selected body, including when the caller overrides the template.
fn attributed(body: &str) -> String {
    format!(
        "{body}\n\nCo-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)"
    )
}

#[cfg(unix)]
const FOLDER: &str = "repos/acme/app/contents/.github/ISSUE_TEMPLATE";

fn contents_with_path(name: &str, path: &str, text: &str) -> Value {
    let wrapped: String = base64::engine::general_purpose::STANDARD
        .encode(text)
        .as_bytes()
        .chunks(60)
        .map(|chunk| format!("{}\n", std::str::from_utf8(chunk).unwrap()))
        .collect();
    json!({
        "name": name,
        "path": path,
        "type": "file",
        "encoding": "base64",
        "content": wrapped,
    })
}

#[cfg(unix)]
fn contents(name: &str, text: &str) -> Value {
    contents_with_path(name, &format!(".github/ISSUE_TEMPLATE/{name}"), text)
}

fn listing_in(dir_path: &str, entries: &[(&str, &str)]) -> Value {
    Value::Array(
        entries
            .iter()
            .map(|(name, kind)| {
                json!({ "name": name, "path": format!("{dir_path}/{name}"), "type": kind })
            })
            .collect(),
    )
}

#[cfg(unix)]
fn listing(entries: &[(&str, &str)]) -> Value {
    listing_in(".github/ISSUE_TEMPLATE", entries)
}

/// A `gh` that answers `gh api <FOLDER>` and `gh api <FOLDER>/<file>` from `answers/<file>` (`folder.json` for the
/// folder), optionally handles `POST repos/acme/app/issues --input -`, logs every argument list to `calls.log` (and
/// created payloads to `creates.log`), and fails with GitHub's own 404 words for anything else.
#[cfg(unix)]
fn stand_in_gh(dir: &TempDir, folder: Option<Value>, files: &[(&str, Value)]) {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.path().join("bin");
    let answers = dir.path().join("answers");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&answers).unwrap();
    if let Some(folder) = folder {
        std::fs::write(answers.join("folder.json"), folder.to_string()).unwrap();
    }
    for (name, value) in files {
        std::fs::write(answers.join(name), value.to_string()).unwrap();
    }
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> '{log}'\n\
         if [ \"$1\" = api ] && [ \"$2\" = -X ] && [ \"$3\" = POST ] && [ \"$4\" = 'repos/acme/app/issues' ]; then\n\
         python3 -c 'import json,sys; p=json.load(sys.stdin); open(sys.argv[1],\"a\").write(json.dumps(p)+\"\\n\"); print(json.dumps({{\"number\":12,\"title\":p[\"title\"],\"body\":p.get(\"body\",\"\"),\"state\":\"open\",\"html_url\":\"https://github.com/acme/app/issues/12\",\"user\":{{\"login\":\"ada\"}},\"created_at\":\"2026-12-06T00:00:00Z\",\"updated_at\":\"2026-12-06T00:00:00Z\",\"closed_at\":None,\"assignees\":[],\"labels\":[],\"comments\":0}}))' '{creates}'\n\
         exit 0; fi\n\
         if [ \"$1\" = api ] && [ \"$2\" = '{FOLDER}' ] && [ -f '{a}/folder.json' ]; then cat '{a}/folder.json'; exit 0; fi\n\
         if [ \"$1\" = api ]; then f=\"${{2#{FOLDER}/}}\"; if [ \"$f\" != \"$2\" ] && [ -f \"{a}/$f\" ]; then cat \"{a}/$f\"; exit 0; fi; fi\n\
         echo 'gh: Not Found (HTTP 404)' >&2\nexit 1\n",
        log = dir.path().join("calls.log").display(),
        creates = dir.path().join("creates.log").display(),
        a = answers.display(),
    );
    std::fs::write(bin.join("gh"), script).unwrap();
    std::fs::set_permissions(bin.join("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
fn calls(dir: &TempDir) -> Vec<String> {
    std::fs::read_to_string(dir.path().join("calls.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[cfg(unix)]
fn gh_creates(dir: &TempDir) -> Vec<Value> {
    std::fs::read_to_string(dir.path().join("creates.log"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[cfg(unix)]
fn options(dir: &TempDir, issues: bool) -> Options {
    let mut paths = vec![dir.path().join("bin")];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    Options {
        args: Vec::new(),
        env: vec![
            (
                "PATH".into(),
                std::env::join_paths(paths)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            ),
            ("ORBYN_ISSUES".into(), if issues { "1" } else { "0" }.into()),
        ],
    }
}

#[cfg(unix)]
async fn connected(dir: &TempDir) -> Service {
    let service = Service::start(&dir.path().join("data"), options(dir, true));
    let (status, body) = service
        .send(
            "/api/issues/trackers/github/connect",
            json!({ "scope": "acme/app" }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    service
}

async fn read(service: &Service, query: &str) -> (u16, Value) {
    let response = service
        .get(&format!("/api/issues/templates?{query}"))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[cfg(unix)]
#[tokio::test]
async fn the_route_lists_markdown_templates_only_and_reads_one_file_each() {
    let dir = TempDir::new();
    stand_in_gh(
        &dir,
        Some(listing(&[
            ("bug_report.md", "file"),
            ("feature.yml", "file"),
            ("config.yml", "file"),
            ("plain.md", "file"),
            ("old", "dir"),
        ])),
        &[
            (
                "bug_report.md",
                contents(
                    "bug_report.md",
                    "---\nname: Bug report\nabout: Something is broken\nlabels: 'bug, ui'\n---\n\n**What happened?**\n",
                ),
            ),
            ("plain.md", contents("plain.md", "Describe the change.\n")),
        ],
    );
    let service = connected(&dir).await;
    let (status, body) = read(&service, "tracker=github&scope=acme%2Fapp").await;
    assert_eq!(status, 200, "{body}");
    let list = body.as_array().expect("a list");
    assert_eq!(
        list.len(),
        2,
        "forms, config and folders are not templates: {body}"
    );
    assert_eq!(list[0]["id"], "bug_report.md", "{body}");
    assert_eq!(list[0]["name"], "Bug report", "{body}");
    assert_eq!(list[0]["description"], "Something is broken", "{body}");
    assert_eq!(list[0]["labels"], json!(["bug", "ui"]), "{body}");
    assert_eq!(list[0]["body"], "\n**What happened?**\n", "{body}");
    assert_eq!(list[1]["id"], "plain.md", "{body}");
    assert_eq!(
        list[1]["name"], "plain.md",
        "no front matter: the file name is the name"
    );
    assert_eq!(list[1]["body"], "Describe the change.\n", "{body}");
    assert_eq!(
        calls(&dir),
        vec![
            format!("api {FOLDER}"),
            format!("api {FOLDER}/bug_report.md"),
            format!("api {FOLDER}/plain.md"),
        ],
        "one listing and one read per markdown file, nothing else"
    );
    service.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_repository_with_no_template_folder_answers_an_empty_list_not_an_error() {
    let dir = TempDir::new();
    stand_in_gh(&dir, None, &[]);
    let service = connected(&dir).await;
    let (status, body) = read(&service, "tracker=github&scope=acme%2Fapp").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!([]));
    assert_eq!(calls(&dir), vec![format!("api {FOLDER}")], "one listing");
    service.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_body_over_sixteen_kib_is_cut_in_the_answer() {
    let dir = TempDir::new();
    let big = "a".repeat(20 * 1024);
    stand_in_gh(
        &dir,
        Some(listing(&[("big.md", "file")])),
        &[("big.md", contents("big.md", &big))],
    );
    let service = connected(&dir).await;
    let (status, body) = read(&service, "tracker=github&scope=acme%2Fapp").await;
    assert_eq!(status, 200, "{body}");
    let text = body[0]["body"].as_str().unwrap();
    assert_eq!(text.len(), 16 * 1024, "cut to 16 KiB");
    service.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_gates_refuse_before_any_gh_call() {
    let dir = TempDir::new();
    stand_in_gh(&dir, Some(listing(&[])), &[]);
    let service = connected(&dir).await;
    // A scope outside the connection.
    let (status, body) = read(&service, "tracker=github&scope=other%2Frepo").await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["code"], "invalid_input", "{body}");
    // A tracker that is not connected.
    let (status, body) = read(&service, "tracker=gitlab&scope=grp%2Fproj").await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["code"], "tracker_not_connected", "{body}");
    // A query missing its scope, and an unknown tracker.
    let (status, _) = read(&service, "tracker=github").await;
    assert_eq!(status, 400);
    let (status, _) = read(&service, "tracker=jira&scope=acme%2Fapp").await;
    assert_eq!(status, 400);
    assert_eq!(calls(&dir), Vec::<String>::new(), "gh was never run");
    service.stop().await;

    let off = TempDir::new();
    stand_in_gh(&off, Some(listing(&[])), &[]);
    let service = Service::start(&off.path().join("data"), options(&off, false));
    let (status, body) = read(&service, "tracker=github&scope=acme%2Fapp").await;
    assert_eq!(status, 404, "{body}");
    service.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn github_create_with_template_fills_omitted_body_keeps_caller_body_and_refuses_unknown() {
    let dir = TempDir::new();
    stand_in_gh(
        &dir,
        Some(listing(&[("bug_report.md", "file")])),
        &[(
            "bug_report.md",
            contents(
                "bug_report.md",
                "---\nname: Bug report\nabout: Something is broken\nlabels: 'bug, ui'\n---\n\n**What happened?**\n",
            ),
        )],
    );
    let service = connected(&dir).await;

    // 1. Omitted body is filled from the named template without listing the folder or merging template labels.
    let (status, created) = service
        .send(
            "/api/issues/item/create",
            json!({
                "tracker": "github",
                "scope": "acme/app",
                "title": "Crash on launch",
                "template": "bug_report.md",
            }),
        )
        .await;
    assert_eq!(status, 200, "{created}");
    assert_eq!(
        created["body"],
        attributed("\n**What happened?**"),
        "{created}"
    );
    assert_eq!(
        calls(&dir),
        vec![
            format!("api {FOLDER}/bug_report.md"),
            "api -X POST repos/acme/app/issues --input -".to_owned(),
        ],
        "templated create reads only the named template file before creating"
    );
    let sent = gh_creates(&dir);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["title"], "Crash on launch");
    assert_eq!(sent[0]["body"], attributed("\n**What happened?**"));
    assert_eq!(sent[0]["labels"], json!([]));

    // 2. Caller-provided body wins over the template's body.
    let (status, created) = service
        .send(
            "/api/issues/item/create",
            json!({
                "tracker": "github",
                "scope": "acme/app",
                "title": "Caller wins",
                "body": "Caller body wins.",
                "template": "bug_report.md",
            }),
        )
        .await;
    assert_eq!(status, 200, "{created}");
    assert_eq!(
        created["body"],
        attributed("Caller body wins."),
        "{created}"
    );
    let sent = gh_creates(&dir);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["body"], attributed("Caller body wins."));

    // 3. Unknown template id refuses 400 invalid_input before calling create.
    let calls_before = calls(&dir).len();
    let (status, error) = service
        .send(
            "/api/issues/item/create",
            json!({
                "tracker": "github",
                "scope": "acme/app",
                "title": "Bad template",
                "template": "missing.md",
            }),
        )
        .await;
    assert_eq!(status, 400, "{error}");
    assert_eq!(error["code"], "invalid_input", "{error}");
    assert_eq!(error["message"], "Unknown issue template.", "{error}");
    assert_eq!(gh_creates(&dir).len(), 2, "create was never called");
    assert_eq!(
        &calls(&dir)[calls_before..],
        &[format!("api {FOLDER}/missing.md")],
        "only the missing template read ran"
    );

    service.stop().await;
}

#[derive(Clone, Debug)]
struct Seen {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Seen {
    fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or_default()
    }

    fn query(&self) -> Option<&str> {
        self.target.split_once('?').map(|(_, q)| q)
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn json(&self) -> Option<Value> {
        serde_json::from_str(&self.body).ok()
    }
}

struct Reply {
    status: u16,
    body: Vec<u8>,
}

impl Reply {
    fn json(value: &Value) -> Self {
        Self::with_status(200, value)
    }

    fn with_status(status: u16, value: &Value) -> Self {
        Self {
            status,
            body: value.to_string().into_bytes(),
        }
    }
}

struct StandIn {
    origin: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    task: tokio::task::JoinHandle<()>,
}

impl StandIn {
    async fn start(handler: impl Fn(&Seen) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::new(Mutex::new(Vec::new()));
        let handler: Arc<dyn Fn(&Seen) -> Reply + Send + Sync> = Arc::new(handler);
        let log = seen.clone();
        let task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let log = log.clone();
                let handler = handler.clone();
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut chunk = [0u8; 2048];
                    let header_end = loop {
                        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            break at + 4;
                        }
                        let count = stream.read(&mut chunk).await.unwrap_or(0);
                        if count == 0 {
                            return;
                        }
                        raw.extend_from_slice(&chunk[..count]);
                    };
                    let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
                    let mut lines = head.split("\r\n");
                    let request_line = lines.next().unwrap_or_default();
                    let mut parts = request_line.split(' ');
                    let method = parts.next().unwrap_or_default().to_owned();
                    let target = parts.next().unwrap_or_default().to_owned();
                    let headers: Vec<(String, String)> = lines
                        .take_while(|line| !line.is_empty())
                        .filter_map(|line| line.split_once(':'))
                        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
                        .collect();
                    let length = headers
                        .iter()
                        .find(|(k, _)| k == "content-length")
                        .and_then(|(_, v)| v.parse::<usize>().ok())
                        .unwrap_or(0);
                    while raw.len() < header_end + length {
                        let count = stream.read(&mut chunk).await.unwrap_or(0);
                        if count == 0 {
                            break;
                        }
                        raw.extend_from_slice(&chunk[..count]);
                    }
                    let end = (header_end + length).min(raw.len());
                    let body = String::from_utf8_lossy(&raw[header_end..end]).into_owned();
                    let request = Seen {
                        method,
                        target,
                        headers,
                        body,
                    };
                    log.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(request.clone());
                    let reply = handler(&request);
                    let response_head = format!(
                        "HTTP/1.1 {} OK\r\nconnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
                        reply.status,
                        reply.body.len(),
                    );
                    let _ = stream.write_all(response_head.as_bytes()).await;
                    let _ = stream.write_all(&reply.body).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self { origin, seen, task }
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn tracker_service(dir: &TempDir, origins: &[(&str, &str)]) -> Service {
    let mut env = vec![
        ("ORBYN_ISSUES".to_owned(), "1".to_owned()),
        ("ORBYN_E2E_MEMORY_CREDENTIALS".to_owned(), "1".to_owned()),
    ];
    for (name, origin) in origins {
        env.push(((*name).to_owned(), (*origin).to_owned()));
    }
    Service::start(
        &dir.path().join("data"),
        Options {
            args: Vec::new(),
            env,
        },
    )
}

async fn connect_tracker(service: &Service, tracker: &str, body: Value) {
    let (status, answer) = service
        .send(&format!("/api/issues/trackers/{tracker}/connect"), body)
        .await;
    assert_eq!(status, 200, "{tracker}: {answer}");
    assert_eq!(answer["connected"], true, "{tracker}: {answer}");
}

fn gitlab_stand_in_handler(req: &Seen) -> Reply {
    assert_eq!(req.header("private-token"), Some("glpat-test-token"));
    match (req.method.as_str(), req.path()) {
        ("GET", "/api/v4/projects/grp%2Fproj/templates/issues") => Reply::json(&json!([
            { "key": "bug", "name": "Bug report" },
            { "key": "missing", "name": "Missing" },
            { "key": "plain", "name": "" },
        ])),
        ("GET", "/api/v4/projects/grp%2Fproj/templates/issues/bug") => Reply::json(&json!({
            "name": "Ignored",
            "content": "**Steps:**\n",
        })),
        ("GET", "/api/v4/projects/grp%2Fproj/templates/issues/plain") => Reply::json(&json!({
            "name": "Plain",
            "content": "x".repeat(20 * 1024),
        })),
        ("GET", "/api/v4/projects/grp%2Fproj/templates/issues/missing")
        | ("GET", "/api/v4/projects/grp%2Fproj/templates/issues/unknown") => {
            Reply::with_status(404, &json!({ "message": "404 Not Found" }))
        }
        ("POST", "/api/v4/projects/grp%2Fproj/issues") => {
            let sent = req.json().unwrap();
            Reply::with_status(
                201,
                &json!({
                    "iid": 101,
                    "title": sent["title"],
                    "description": sent["description"],
                    "state": "opened",
                    "web_url": "https://gitlab.example.test/grp/proj/-/issues/101",
                    "author": { "username": "ada" },
                    "created_at": "2026-12-06T00:00:00Z",
                    "updated_at": "2026-12-06T00:00:00Z",
                    "closed_at": null,
                    "assignees": [],
                    "labels": [],
                    "user_notes_count": 0,
                }),
            )
        }
        other => panic!("unexpected GitLab request: {other:?}"),
    }
}

fn linear_stand_in_handler(req: &Seen) -> Reply {
    assert_eq!(req.method, "POST");
    assert_eq!(req.path(), "/graphql");
    assert_eq!(req.header("authorization"), Some("lin-test-token"));
    let payload = req.json().unwrap();
    let query = payload["query"].as_str().unwrap_or_default();
    if query.contains("OrbynTeamTemplates") {
        assert_eq!(payload["variables"], json!({ "key": "ENG" }));
        return Reply::json(&json!({
            "data": {
                "teams": {
                    "nodes": [{
                        "templates": {
                            "nodes": [
                                {
                                    "id": "tpl-bug",
                                    "name": "Bug report",
                                    "description": "Report a crash",
                                    "content": "**What broke?**\n",
                                    "type": "issue",
                                    "hasFormFields": false,
                                    "templateData": { "labelIds": ["lbl-1", "lbl-2", "lbl-ops"] },
                                },
                                {
                                    "id": "tpl-form",
                                    "name": "Form template",
                                    "description": "",
                                    "content": null,
                                    "type": "issue",
                                    "hasFormFields": true,
                                    "templateData": {},
                                },
                                {
                                    "id": "tpl-proj",
                                    "name": "Project template",
                                    "description": "",
                                    "content": "Ignored",
                                    "type": "project",
                                    "hasFormFields": false,
                                    "templateData": {},
                                },
                            ]
                        }
                    }]
                }
            }
        }));
    }
    if query.contains("OrbynLabels") {
        return Reply::json(&json!({
            "data": {
                "issueLabels": {
                    "nodes": [
                        { "id": "lbl-1", "name": "bug", "team": { "key": "ENG" } },
                        { "id": "lbl-2", "name": "triage", "team": null },
                        { "id": "lbl-ops", "name": "ops", "team": { "key": "OPS" } },
                    ]
                }
            }
        }));
    }
    if query.contains("OrbynTeamId") {
        assert_eq!(payload["variables"], json!({ "key": "ENG" }));
        return Reply::json(&json!({
            "data": { "teams": { "nodes": [{ "id": "team-uuid-1", "key": "ENG" }] } }
        }));
    }
    if query.contains("OrbynIssueCreate") {
        let input = &payload["variables"]["input"];
        assert_eq!(input["teamId"], "team-uuid-1");
        return Reply::json(&json!({
            "data": {
                "issueCreate": {
                    "success": true,
                    "issue": {
                        "identifier": "ENG-42",
                        "title": input["title"],
                        "description": input["description"],
                        "url": "https://linear.app/issue/ENG-42",
                        "createdAt": "2026-12-06T00:00:00Z",
                        "updatedAt": "2026-12-06T00:00:00Z",
                        "completedAt": null,
                        "canceledAt": null,
                        "state": { "name": "Todo", "type": "unstarted" },
                        "creator": { "name": "ada", "displayName": "Ada" },
                        "assignee": null,
                        "labels": { "nodes": [] },
                        "team": { "states": { "nodes": [{ "id": "st-1", "name": "Todo", "type": "unstarted" }] } },
                    }
                }
            }
        }));
    }
    panic!("unexpected Linear GraphQL query: {query}");
}

fn forgejo_stand_in_handler(req: &Seen) -> Reply {
    assert_eq!(req.header("authorization"), Some("token fj-test-token"));
    match (req.method.as_str(), req.path()) {
        ("GET", "/api/v1/repos/acme/app/contents/.forgejo/ISSUE_TEMPLATE") => {
            Reply::json(&listing_in(
                ".forgejo/ISSUE_TEMPLATE",
                &[
                    ("bug_report.md", "file"),
                    ("feature.yml", "file"),
                    ("config.yml", "file"),
                    ("plain.md", "file"),
                    ("old", "dir"),
                ],
            ))
        }
        ("GET", "/api/v1/repos/acme/app/contents/.forgejo/ISSUE_TEMPLATE/bug_report.md") => {
            Reply::json(&contents_with_path(
                "bug_report.md",
                ".forgejo/ISSUE_TEMPLATE/bug_report.md",
                "---\nname: Bug report\nabout: Something is broken\nlabels: 'bug, ui'\n---\n\n**What happened?**\n",
            ))
        }
        ("GET", "/api/v1/repos/acme/app/contents/.forgejo/ISSUE_TEMPLATE/plain.md") => {
            Reply::json(&contents_with_path(
                "plain.md",
                ".forgejo/ISSUE_TEMPLATE/plain.md",
                "Describe the change.\n",
            ))
        }
        ("GET", path) if path.starts_with("/api/v1/repos/acme/app/contents/") => {
            Reply::with_status(404, &json!({ "message": "Not Found" }))
        }
        ("POST", "/api/v1/repos/acme/app/issues") => {
            let sent = req.json().unwrap();
            Reply::with_status(
                201,
                &json!({
                    "number": 7,
                    "title": sent["title"],
                    "body": sent["body"],
                    "state": "open",
                    "html_url": "https://forge.example.test/acme/app/issues/7",
                    "user": { "login": "ada" },
                    "created_at": "2026-12-06T00:00:00Z",
                    "updated_at": "2026-12-06T00:00:00Z",
                    "closed_at": null,
                    "assignees": [],
                    "labels": [],
                    "comments": 0,
                    "pull_request": null,
                }),
            )
        }
        other => panic!("unexpected Forgejo request: {other:?}"),
    }
}

#[tokio::test]
async fn gitlab_templates_route_lists_project_templates_and_reads_bodies() {
    let dir = TempDir::new();
    let gitlab = StandIn::start(gitlab_stand_in_handler).await;
    let service = tracker_service(&dir, &[("ORBYN_E2E_TRACKER_ORIGIN_GITLAB", &gitlab.origin)]);
    connect_tracker(
        &service,
        "gitlab",
        json!({
            "host": "https://gitlab.example.test",
            "scope": "grp/proj",
            "token": "glpat-test-token",
        }),
    )
    .await;

    let (status, body) = read(&service, "tracker=gitlab&scope=grp%2Fproj").await;
    assert_eq!(status, 200, "{body}");
    let list = body.as_array().expect("a list");
    assert_eq!(
        list.len(),
        2,
        "missing template body is skipped, others answer: {body}"
    );
    assert_eq!(list[0]["id"], "bug", "{body}");
    assert_eq!(list[0]["name"], "Bug report", "{body}");
    assert_eq!(list[0]["description"], Value::Null, "{body}");
    assert_eq!(list[0]["labels"], json!([]), "{body}");
    assert_eq!(list[0]["body"], "**Steps:**\n", "{body}");
    assert_eq!(list[1]["id"], "plain", "{body}");
    assert_eq!(list[1]["name"], "plain", "{body}");
    assert_eq!(
        list[1]["body"].as_str().unwrap().len(),
        16 * 1024,
        "template body is cut to 16 KiB"
    );

    let seen = gitlab.seen();
    let wire: Vec<(&str, &str, Option<&str>)> = seen
        .iter()
        .map(|req| (req.method.as_str(), req.path(), req.query()))
        .collect();
    assert_eq!(
        wire,
        vec![
            (
                "GET",
                "/api/v4/projects/grp%2Fproj/templates/issues",
                Some("per_page=100")
            ),
            (
                "GET",
                "/api/v4/projects/grp%2Fproj/templates/issues/bug",
                None
            ),
            (
                "GET",
                "/api/v4/projects/grp%2Fproj/templates/issues/missing",
                None
            ),
            (
                "GET",
                "/api/v4/projects/grp%2Fproj/templates/issues/plain",
                None
            ),
        ]
    );
    service.stop().await;
}

#[tokio::test]
async fn linear_templates_route_lists_body_shaped_issue_templates_with_label_names() {
    let dir = TempDir::new();
    let linear = StandIn::start(linear_stand_in_handler).await;
    let service = tracker_service(&dir, &[("ORBYN_E2E_TRACKER_ORIGIN_LINEAR", &linear.origin)]);
    connect_tracker(
        &service,
        "linear",
        json!({
            "scope": "ENG",
            "token": "lin-test-token",
        }),
    )
    .await;

    let (status, body) = read(&service, "tracker=linear&scope=ENG").await;
    assert_eq!(status, 200, "{body}");
    let list = body.as_array().expect("a list");
    assert_eq!(
        list.len(),
        1,
        "form-shaped and non-issue templates are skipped: {body}"
    );
    assert_eq!(list[0]["id"], "tpl-bug", "{body}");
    assert_eq!(list[0]["name"], "Bug report", "{body}");
    assert_eq!(list[0]["description"], "Report a crash", "{body}");
    assert_eq!(list[0]["body"], "**What broke?**\n", "{body}");
    assert_eq!(list[0]["labels"], json!(["bug", "triage"]), "{body}");

    let seen = linear.seen();
    assert_eq!(seen.len(), 2);
    assert!(
        seen[0]
            .json()
            .unwrap()
            .get("query")
            .and_then(Value::as_str)
            .unwrap()
            .contains("OrbynTeamTemplates")
    );
    assert_eq!(
        seen[0].json().unwrap()["variables"],
        json!({ "key": "ENG" })
    );
    assert!(
        seen[1]
            .json()
            .unwrap()
            .get("query")
            .and_then(Value::as_str)
            .unwrap()
            .contains("OrbynLabels")
    );
    assert_eq!(seen[1].json().unwrap()["variables"], json!({}));
    service.stop().await;
}

#[tokio::test]
async fn forgejo_templates_route_lists_markdown_templates_only() {
    let dir = TempDir::new();
    let forgejo = StandIn::start(forgejo_stand_in_handler).await;
    let service = tracker_service(
        &dir,
        &[("ORBYN_E2E_TRACKER_ORIGIN_FORGEJO", &forgejo.origin)],
    );
    connect_tracker(
        &service,
        "forgejo",
        json!({
            "host": "https://forge.example.test",
            "scope": "acme/app",
            "token": "fj-test-token",
        }),
    )
    .await;

    let (status, body) = read(&service, "tracker=forgejo&scope=acme%2Fapp").await;
    assert_eq!(status, 200, "{body}");
    let list = body.as_array().expect("a list");
    assert_eq!(
        list.len(),
        2,
        "forms, config and folders are not templates: {body}"
    );
    assert_eq!(list[0]["id"], "bug_report.md", "{body}");
    assert_eq!(list[0]["name"], "Bug report", "{body}");
    assert_eq!(list[0]["description"], "Something is broken", "{body}");
    assert_eq!(list[0]["labels"], json!(["bug", "ui"]), "{body}");
    assert_eq!(list[0]["body"], "\n**What happened?**\n", "{body}");
    assert_eq!(list[1]["id"], "plain.md", "{body}");
    assert_eq!(list[1]["name"], "plain.md", "{body}");
    assert_eq!(list[1]["description"], Value::Null, "{body}");
    assert_eq!(list[1]["labels"], json!([]), "{body}");
    assert_eq!(list[1]["body"], "Describe the change.\n", "{body}");

    let seen = forgejo.seen();
    let wire: Vec<(&str, &str)> = seen
        .iter()
        .map(|req| (req.method.as_str(), req.path()))
        .collect();
    assert_eq!(
        wire,
        vec![
            (
                "GET",
                "/api/v1/repos/acme/app/contents/.forgejo/ISSUE_TEMPLATE"
            ),
            (
                "GET",
                "/api/v1/repos/acme/app/contents/.forgejo/ISSUE_TEMPLATE/bug_report.md"
            ),
            (
                "GET",
                "/api/v1/repos/acme/app/contents/.forgejo/ISSUE_TEMPLATE/plain.md"
            ),
        ],
        "one folder listing and one file read per markdown template"
    );
    service.stop().await;
}

#[tokio::test]
async fn gitlab_create_with_template_fills_missing_body_prefers_caller_body_and_refuses_unknown() {
    let dir = TempDir::new();
    let gitlab = StandIn::start(gitlab_stand_in_handler).await;
    let service = tracker_service(&dir, &[("ORBYN_E2E_TRACKER_ORIGIN_GITLAB", &gitlab.origin)]);
    connect_tracker(
        &service,
        "gitlab",
        json!({
            "host": "https://gitlab.example.test",
            "scope": "grp/proj",
            "token": "glpat-test-token",
        }),
    )
    .await;

    // 1. Omitted body is filled from the template; only the named template is read before POST.
    let (status, created) = service
        .send(
            "/api/issues/item/create",
            json!({
                "tracker": "gitlab",
                "scope": "grp/proj",
                "title": "GL omitted body",
                "template": "bug",
            }),
        )
        .await;
    assert_eq!(status, 200, "{created}");
    assert_eq!(created["body"], attributed("**Steps:**"), "{created}");
    let seen = gitlab.seen();
    assert_eq!(seen.len(), 2);
    assert_eq!(
        (seen[0].method.as_str(), seen[0].path()),
        ("GET", "/api/v4/projects/grp%2Fproj/templates/issues/bug")
    );
    assert_eq!(
        (seen[1].method.as_str(), seen[1].path()),
        ("POST", "/api/v4/projects/grp%2Fproj/issues")
    );
    assert_eq!(
        seen[1].json().unwrap()["description"],
        attributed("**Steps:**")
    );

    // 2. Null body is also treated as missing and filled from the template.
    let (status, created) = service
        .send(
            "/api/issues/item/create",
            json!({
                "tracker": "gitlab",
                "scope": "grp/proj",
                "title": "GL null body",
                "body": null,
                "template": "bug",
            }),
        )
        .await;
    assert_eq!(status, 200, "{created}");
    assert_eq!(created["body"], attributed("**Steps:**"), "{created}");

    let null_post = gitlab
        .seen()
        .into_iter()
        .rfind(|req| req.method == "POST")
        .unwrap();
    let null_payload = null_post.json().unwrap();
    assert_eq!(null_payload["title"], "GL null body");
    assert_eq!(null_payload["description"], attributed("**Steps:**"));

    // 3. Caller-provided body wins over the template body.
    let (status, created) = service
        .send(
            "/api/issues/item/create",
            json!({
                "tracker": "gitlab",
                "scope": "grp/proj",
                "title": "GL caller body",
                "body": "Caller body wins.",
                "template": "bug",
            }),
        )
        .await;
    assert_eq!(status, 200, "{created}");
    assert_eq!(
        created["body"],
        attributed("Caller body wins."),
        "{created}"
    );
    let last_post = gitlab
        .seen()
        .into_iter()
        .rfind(|req| req.method == "POST")
        .unwrap();
    assert_eq!(
        last_post.json().unwrap()["description"],
        attributed("Caller body wins.")
    );

    // 4. Unknown template id returns 400 invalid_input without calling create.
    let posts_before = gitlab
        .seen()
        .iter()
        .filter(|req| req.method == "POST")
        .count();
    for bad_id in ["unknown", "bad/segment"] {
        let (status, error) = service
            .send(
                "/api/issues/item/create",
                json!({
                    "tracker": "gitlab",
                    "scope": "grp/proj",
                    "title": "GL unknown template",
                    "template": bad_id,
                }),
            )
            .await;
        assert_eq!(status, 400, "{bad_id}: {error}");
        assert_eq!(error["code"], "invalid_input", "{bad_id}: {error}");
        assert_eq!(
            error["message"], "Unknown issue template.",
            "{bad_id}: {error}"
        );
    }
    let posts_after = gitlab
        .seen()
        .iter()
        .filter(|req| req.method == "POST")
        .count();
    assert_eq!(posts_after, posts_before, "create was never called");
    service.stop().await;
}

#[tokio::test]
async fn linear_create_with_template_fills_missing_body_prefers_caller_body_and_refuses_unknown() {
    let dir = TempDir::new();
    let linear = StandIn::start(linear_stand_in_handler).await;
    let service = tracker_service(&dir, &[("ORBYN_E2E_TRACKER_ORIGIN_LINEAR", &linear.origin)]);
    connect_tracker(
        &service,
        "linear",
        json!({
            "scope": "ENG",
            "token": "lin-test-token",
        }),
    )
    .await;

    // 1. Omitted body is filled from the template; template labels are never merged into the create.
    let (status, created) = service
        .send(
            "/api/issues/item/create",
            json!({
                "tracker": "linear",
                "scope": "ENG",
                "title": "LN omitted body",
                "template": "tpl-bug",
            }),
        )
        .await;
    assert_eq!(status, 200, "{created}");
    assert_eq!(created["body"], attributed("**What broke?**"), "{created}");
    let create_req = linear
        .seen()
        .into_iter()
        .find(|req| req.body.contains("OrbynIssueCreate"))
        .expect("issueCreate mutation was sent");
    let create_vars = &create_req.json().unwrap()["variables"]["input"];
    assert_eq!(create_vars["description"], attributed("**What broke?**"));
    assert_eq!(create_vars["labelIds"], json!([]));

    // 2. Caller-provided body wins over the template body.
    let (status, created) = service
        .send(
            "/api/issues/item/create",
            json!({
                "tracker": "linear",
                "scope": "ENG",
                "title": "LN caller body",
                "body": "Caller body wins.",
                "template": "tpl-bug",
            }),
        )
        .await;
    assert_eq!(status, 200, "{created}");
    assert_eq!(
        created["body"],
        attributed("Caller body wins."),
        "{created}"
    );
    let last_create = linear
        .seen()
        .into_iter()
        .rfind(|req| req.body.contains("OrbynIssueCreate"))
        .unwrap();
    assert_eq!(
        last_create.json().unwrap()["variables"]["input"]["description"],
        attributed("Caller body wins.")
    );

    // 3. Unknown template id returns 400 invalid_input before calling teamId or issueCreate.
    let before = linear.seen().len();
    let (status, error) = service
        .send(
            "/api/issues/item/create",
            json!({
                "tracker": "linear",
                "scope": "ENG",
                "title": "LN unknown template",
                "template": "tpl-unknown",
            }),
        )
        .await;
    assert_eq!(status, 400, "{error}");
    assert_eq!(error["code"], "invalid_input", "{error}");
    assert_eq!(error["message"], "Unknown issue template.", "{error}");
    let after = linear.seen();
    assert!(
        !after[before..]
            .iter()
            .any(|req| req.body.contains("OrbynIssueCreate") || req.body.contains("OrbynTeamId")),
        "create was never called"
    );
    service.stop().await;
}

#[tokio::test]
async fn forgejo_create_with_template_fills_missing_body_prefers_caller_body_and_refuses_unknown() {
    let dir = TempDir::new();
    let forgejo = StandIn::start(forgejo_stand_in_handler).await;
    let service = tracker_service(
        &dir,
        &[("ORBYN_E2E_TRACKER_ORIGIN_FORGEJO", &forgejo.origin)],
    );
    connect_tracker(
        &service,
        "forgejo",
        json!({
            "host": "https://forge.example.test",
            "scope": "acme/app",
            "token": "fj-test-token",
        }),
    )
    .await;

    // 1. Omitted body is filled from the named markdown file without listing the folder or merging labels.
    let (status, created) = service
        .send(
            "/api/issues/item/create",
            json!({
                "tracker": "forgejo",
                "scope": "acme/app",
                "title": "FJ omitted body",
                "template": "bug_report.md",
            }),
        )
        .await;
    assert_eq!(status, 200, "{created}");
    assert_eq!(
        created["body"],
        attributed("\n**What happened?**"),
        "{created}"
    );
    let seen = forgejo.seen();
    assert_eq!(seen.len(), 2);
    assert_eq!(
        (seen[0].method.as_str(), seen[0].path()),
        (
            "GET",
            "/api/v1/repos/acme/app/contents/.forgejo/ISSUE_TEMPLATE/bug_report.md"
        )
    );
    assert_eq!(
        (seen[1].method.as_str(), seen[1].path()),
        ("POST", "/api/v1/repos/acme/app/issues")
    );
    let sent = seen[1].json().unwrap();
    assert_eq!(sent["body"], attributed("\n**What happened?**"));
    assert_eq!(sent["labels"], json!([]));

    // 2. Caller-provided body wins over the template body.
    let (status, created) = service
        .send(
            "/api/issues/item/create",
            json!({
                "tracker": "forgejo",
                "scope": "acme/app",
                "title": "FJ caller body",
                "body": "Caller body wins.",
                "template": "bug_report.md",
            }),
        )
        .await;
    assert_eq!(status, 200, "{created}");
    assert_eq!(
        created["body"],
        attributed("Caller body wins."),
        "{created}"
    );
    let last_post = forgejo
        .seen()
        .into_iter()
        .rfind(|req| req.method == "POST")
        .unwrap();
    assert_eq!(
        last_post.json().unwrap()["body"],
        attributed("Caller body wins.")
    );

    // 3. Unknown template id returns 400 invalid_input without calling create (and non-markdown id sends nothing).
    let posts_before = forgejo
        .seen()
        .iter()
        .filter(|req| req.method == "POST")
        .count();
    for bad_id in ["missing.md", "feature.yml"] {
        let (status, error) = service
            .send(
                "/api/issues/item/create",
                json!({
                    "tracker": "forgejo",
                    "scope": "acme/app",
                    "title": "FJ unknown template",
                    "template": bad_id,
                }),
            )
            .await;
        assert_eq!(status, 400, "{bad_id}: {error}");
        assert_eq!(error["code"], "invalid_input", "{bad_id}: {error}");
        assert_eq!(
            error["message"], "Unknown issue template.",
            "{bad_id}: {error}"
        );
    }
    let posts_after = forgejo
        .seen()
        .iter()
        .filter(|req| req.method == "POST")
        .count();
    assert_eq!(posts_after, posts_before, "create was never called");
    service.stop().await;
}
