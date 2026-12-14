use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use futures_util::StreamExt;
use orbyn_contracts::{
    CreateIssue, CrewGlobalSettings, GitAction, ProjectCrewProfile, ResolveThreadPath,
    ThreadPathBasis, ThreadPostRequest, WriteFile,
};
use orbyn_native_client::api::{
    DiffScope, GoalControlRequest, GoalStartRequest, UnstagePatchRequest,
};
use orbyn_native_client::{AuthCredentials, ClientError, OrbyndClient};
use serde::de::DeserializeOwned;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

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

fn has_target(reqs: &Arc<Mutex<Vec<String>>>, target: &str) -> bool {
    reqs.lock().expect("lock").iter().any(|t| t == target)
}

macro_rules! ok {
    ($expr:expr, $msg:expr) => {
        $expr.await.expect($msg)
    };
}

async fn read_http_target(socket: &mut tokio::net::TcpStream) -> (String, String) {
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
    let mut clen = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            clen = v.trim().parse().unwrap_or(0);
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
    (method, target)
}

async fn spawn_router(
    handler: impl Fn(&str, &str) -> Reply + Send + Sync + 'static,
) -> (OrbyndClient, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let rec_clone = Arc::clone(&recorded);
    let handler = Arc::new(handler);

    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (method, target) = read_http_target(&mut socket).await;
            let reply = handler(&method, &target);
            rec_clone.lock().expect("lock").push(target);
            let reason = match reply.status {
                202 => "Accepted",
                204 => "No Content",
                400 => "Bad Request",
                404 => "Not Found",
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

    let creds = AuthCredentials::new("tok-scm", Some("pk-scm".into()));
    let client = OrbyndClient::new(&format!("http://{addr}"), creds).expect("client");
    (client, recorded)
}

#[tokio::test]
async fn crew_and_scm_api_roundtrips_with_diff_scopes_issues_and_crew_home() {
    let profile = serde_json::to_string(&ProjectCrewProfile::unconfigured("p1")).expect("profile");
    let gs = serde_json::to_string(&CrewGlobalSettings::default()).expect("gs");
    let bots = r#"{"thread_id":"t1","state":"idle","bots":[]}"#;
    let run = r#"{"id":"r1","thread_id":"t1","state":"admitted","error":null,"started_at":"2026-01-01T00:00:00Z","ended_at":null}"#;
    let goal = r#"{"id":"g1","plan":{"objective":"o","acceptance":"a","delivery":"patch","steps":[]},"state":"active","attempts":[],"created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"}"#;
    let dash = r#"{"project":"p1","days":30,"as_of":100,"min_rate_sample":5,"min_median_sample":5,"merges":0,"unaided":0,"reverted":0,"reverted_auto":0,"reverted_by_person":0,"cycle":null,"weeks":[],"engines":[],"areas":[],"reverts":[],"recent":[],"live":{"needs_you":[],"working":[],"idle":false,"truncated":false},"truncated":false}"#;
    let dash_projects =
        r#"{"days":60,"as_of":100,"projects":[{"project":"p1","merges":3}],"truncated":false}"#;
    let fcontent = r#"{"path":"a.rs","content":"fn main(){}","revision":"r1","size":11,"binary":false,"truncated":false}"#;
    let pr = r#"{"number":12,"title":"PR","url":"https://g/12","state":"open","head":"feat","base":"main","author":"alice","draft":false}"#;
    let pr_detail =
        format!(r#"{{"pull":{pr},"body":"","checks":[],"comments":[],"head_sha":"abc"}}"#);
    let issue = r##"{"tracker":"github","scope":"o/r","key":"1","display_key":"#1","title":"Bug","url":"https://g/1","author":null,"state":{"name":"open","category":"open"},"created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z","assignees":[],"labels":[],"comment_count":0,"body":"","comments":[],"linked_pull_requests":[],"linked_threads":[]}"##;

    let (client, recorded) = spawn_router(move |method, target| {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        match (method, path) {
            ("GET" | "PUT", "/api/crew/settings") => Reply::ok(&gs),
            ("PUT" | "DELETE", "/api/crew/projects/p1/profile") => Reply::ok(&profile),
            ("POST", "/api/crew/projects/p1/profile/probe") => Reply::ok(format!(
                r#"{{"profile":{profile},"available_providers":[],"detected_stack":[],"detected_checks":[],"warnings":[]}}"#
            )),
            ("GET", "/api/crew/threads/t1/bots")
            | ("POST", "/api/crew/threads/t1/bots/b1/stop" | "/api/crew/threads/t1/stop-all") => Reply::ok(bots),
            ("POST", "/api/crew/threads/t1/channel/post") => {
                Reply::ok(r#"{"thread_id":"t1","state":"cos_direct","target":{"kind":"cos_direct"},"llm_routing_calls":0}"#)
            }
            ("POST", "/api/crew/threads/t1/goal/start") => Reply::json(202, run),
            ("POST", "/api/crew/threads/t1/goal") => Reply::ok(goal),
            ("GET", "/api/crew/needs-you") => Reply::ok(r#"{"items":[],"count":0}"#),
            ("POST", "/api/crew/needs-you/answer") => Reply::ok(r#"{"message_id":"m1","delivery":"live"}"#),
            ("POST", "/api/crew/needs-you/dismiss") => Reply::ok(r#"{"dismissed":true}"#),
            ("GET", "/api/crew/dashboard") => {
                if !query.contains("project=") {
                    return Reply::json(400, r#"{"error":"project is required"}"#);
                }
                Reply::ok(dash)
            }
            ("GET", "/api/crew/dashboard/projects") => Reply::ok(dash_projects),
            ("GET", "/api/crew/lead/t1/live") => Reply::ok(r#"{"tasks":[]}"#),
            ("GET", "/api/crew/flow/board") => {
                Reply::ok(r#"{"crew":"c1","total":0,"engines":[],"kinds":[],"columns":[],"truncated":false}"#)
            }
            ("GET", "/api/crew/threads/t1/channel/stream") => Reply {
                status: 200,
                content_type: "text/event-stream",
                body: "event: snapshot\ndata: {\"thread_id\":\"t1\",\"state\":\"idle\",\"bots\":[],\"timestamp\":\"2026-01-01T00:00:00Z\"}\n\n".into(),
            },
            ("GET", "/api/projects/p1/worktrees") => Reply::ok(r#"{"project_id":"p1","git":true,"worktrees":[]}"#),
            ("GET", "/api/projects/p1/worktrees/wt1/tree") => {
                Reply::ok(r#"{"worktree_id":"wt1","path":"","entries":[],"truncated":false,"total":0,"total_at_least":false,"changes":"ready","read_only":false}"#)
            }
            ("GET", "/api/projects/p1/worktrees/wt1/file") => {
                Reply::ok(r#"{"worktree_id":"wt1","path":"a.rs","kind":"text","content":"","size":0,"revision":null,"change":null,"read_only":false}"#)
            }
            ("GET", "/api/threads/t1/files" | "/api/threads/t1/diff" | "/api/threads/t1/branches" | "/api/threads/t1/commits" | "/api/issues/trackers") => Reply::ok("[]"),
            ("GET" | "PUT", "/api/threads/t1/files/content") => Reply::ok(fcontent),
            ("POST", "/api/threads/t1/paths/resolve") => Reply::ok(r#"{"cwd":"/repo","checkout_path":"a.rs","repository_path":"a.rs"}"#),
            ("POST", "/api/threads/t1/vcs/refresh-status") => {
                Reply::ok(r#"{"branch":"main","detached":false,"head":"abc","upstream":null,"ahead":0,"behind":0,"changed":0,"untracked":0,"conflicted":0}"#)
            }
            ("POST", "/api/threads/t1/vcs/refresh-branch") => {
                Reply::ok(r#"{"project_id":"p1","worktree_id":"wt1","branch":"main","detached":false,"head":"abc","upstream":null,"ahead":0,"behind":0}"#)
            }
            ("POST", "/api/threads/t1/git/action") => Reply::ok(r#"{"phases":[]}"#),
            ("POST", "/api/threads/t1/diff/unstage") => Reply::empty(204),
            ("GET", "/api/pulls") => Reply::ok(r#"{"pulls":[],"failed":[]}"#),
            ("GET", "/api/projects/p1/pulls") => Reply::ok(format!("[{pr}]")),
            ("GET", "/api/projects/p1/pulls/12") => Reply::ok(&pr_detail),
            ("GET", "/api/issues") => {
                if query.split('&').any(|kv| kv.starts_with("scope=")) {
                    return Reply::json(400, r#"{"error":"unsupported query param scope"}"#);
                }
                Reply::ok(r#"{"issues":[],"counts":null,"failed":[],"next_cursors":{}}"#)
            }
            ("GET", "/api/issues/item") | ("POST", "/api/issues/item/create") => Reply::ok(issue),
            ("GET", "/api/settings") => Reply::ok("not-json"),
            _ => Reply::json(404, r#"{"error":"missing"}"#),
        }
    }).await;

    ok!(client.crew_settings(), "cs");
    ok!(
        client.update_crew_settings(&CrewGlobalSettings::default()),
        "ucs"
    );
    ok!(
        client.update_crew_profile("p1", &ProjectCrewProfile::unconfigured("p1")),
        "ucp"
    );
    ok!(client.delete_crew_profile("p1"), "dcp");
    ok!(client.probe_crew_profile("p1"), "probe");
    ok!(client.crew_thread_bots("t1"), "bots");
    ok!(
        client.post_crew_channel(
            "t1",
            &j::<ThreadPostRequest>(r#"{"project_id":"p1","text":"hi"}"#)
        ),
        "post_ch"
    );
    ok!(client.stop_crew_bot("t1", "b1"), "stop_bot");
    ok!(client.stop_all_crew_bots("t1"), "stop_all");
    ok!(
        client.start_crew_goal(
            "t1",
            &GoalStartRequest {
                prompt: "ship".into(),
                expected_goal_id: None
            }
        ),
        "gstart"
    );
    ok!(
        client.control_crew_goal(
            "t1",
            &GoalControlRequest {
                goal_id: "g1".into(),
                action: "pause".into()
            }
        ),
        "gctrl"
    );
    ok!(client.crew_needs_you(), "ny");
    ok!(
        client.answer_crew_needs_you(&j(r#"{"question_id":"q1","answer":"yes"}"#)),
        "nya"
    );
    ok!(
        client.dismiss_crew_needs_you(&j(r#"{"kind":"watch_failing","id":"w1"}"#)),
        "nyd"
    );
    assert_eq!(ok!(client.crew_home("p1"), "home").project, "p1");
    assert_eq!(
        ok!(client.crew_home_projects(), "home_proj").projects[0].merges,
        3
    );
    ok!(client.crew_dashboard("p1", Some(30), Some(-420)), "dash");
    ok!(client.crew_lead_live("t1"), "lead");
    ok!(client.crew_flow_board("c1", Some("auth")), "board");
    let mut ch = ok!(client.stream_crew_channel("t1"), "ch_stream");
    assert_eq!(
        ch.next()
            .await
            .expect("frame")
            .expect("ok")
            .event
            .as_deref(),
        Some("snapshot")
    );

    ok!(client.explorer_worktrees("p1", Some("t1"), true), "wt");
    ok!(
        client.explorer_tree("p1", "wt1", Some("src"), Some("rs"), true, Some("r1")),
        "tree"
    );
    ok!(client.explorer_file("p1", "wt1", "a.rs", None), "efile");
    ok!(client.thread_files("t1", Some("src"), None), "tfiles");
    ok!(client.read_thread_file("t1", "a.rs", None, true), "rfile");
    let wf = WriteFile {
        path: "a.rs".into(),
        content: "fn main(){}".into(),
        base_revision: None,
        repo_id: None,
    };
    ok!(client.write_thread_file("t1", &wf), "wfile");
    let rp = ResolveThreadPath {
        path: "a.rs".into(),
        basis: ThreadPathBasis::Thread,
        cwd: "/repo".into(),
        repo_id: None,
    };
    ok!(client.resolve_thread_path("t1", &rp), "rpath");
    ok!(client.git_refresh_status("t1"), "git_st");
    ok!(client.git_refresh_branch("t1"), "git_br");

    ok!(
        client.thread_diff("t1", DiffScope::Worktree, None),
        "diff_wt"
    );
    ok!(
        client.thread_diff("t1", DiffScope::Staged, Some("r1")),
        "diff_st"
    );
    ok!(client.thread_diff("t1", DiffScope::Thread, None), "diff_th");
    ok!(
        client.thread_diff(
            "t1",
            DiffScope::Turn {
                run: "run_9".into()
            },
            None
        ),
        "diff_turn"
    );
    ok!(
        client.thread_diff(
            "t1",
            DiffScope::Branch {
                base: "main".into()
            },
            Some("r1")
        ),
        "diff_br"
    );
    ok!(
        client.thread_diff(
            "t1",
            DiffScope::Commit {
                sha: "deadbeef".into()
            },
            None
        ),
        "diff_cm"
    );

    let mut ga_map = BTreeMap::new();
    ga_map.insert("commit_message", "msg");
    assert!(!ga_map.is_empty());
    ok!(
        client.git_action("t1", &j::<GitAction>(r#"{"commit_message":"msg"}"#)),
        "gact"
    );
    ok!(
        client.unstage_patch(
            "t1",
            &UnstagePatchRequest {
                path: "a.rs".into(),
                patch: "@@".into(),
                repo_id: None
            }
        ),
        "unstage"
    );
    ok!(client.list_branches("t1", None), "branches");
    ok!(client.list_commits("t1", None), "commits");
    ok!(client.list_pulls(Some("open"), Some("fix"), true), "pulls");
    ok!(
        client.project_pulls("p1", Some("open"), None, false, None),
        "ppulls"
    );
    ok!(client.pull_detail("p1", 12), "pdetail");
    ok!(
        client.list_issues(Some("github"), Some("open"), Some("bug")),
        "issues"
    );
    ok!(client.issue_detail("github", "o/r", "1"), "idetail");
    ok!(client.list_issue_trackers(), "trackers");
    ok!(
        client.create_issue(&j::<CreateIssue>(
            r#"{"tracker":"github","scope":"o/r","title":"Bug"}"#
        )),
        "cissue"
    );

    assert!(matches!(
        client.get_settings().await,
        Err(ClientError::Decode(_))
    ));
    assert!(matches!(
        client.get_thread("t_missing").await,
        Err(ClientError::UnexpectedStatus { status: 404, .. })
    ));
    assert!(matches!(
        client.get_thread("..").await,
        Err(ClientError::InvalidUrl(_))
    ));

    assert!(has_target(&recorded, "/api/crew/dashboard?project=p1"));
    assert!(has_target(&recorded, "/api/crew/dashboard/projects"));
    assert!(has_target(&recorded, "/api/threads/t1/diff?scope=worktree"));
    assert!(has_target(
        &recorded,
        "/api/threads/t1/diff?scope=staged&repo_id=r1"
    ));
    assert!(has_target(&recorded, "/api/threads/t1/diff?scope=thread"));
    assert!(has_target(
        &recorded,
        "/api/threads/t1/diff?scope=turn&run=run_9"
    ));
    assert!(has_target(
        &recorded,
        "/api/threads/t1/diff?scope=branch&base=main&repo_id=r1"
    ));
    assert!(has_target(
        &recorded,
        "/api/threads/t1/diff?scope=commit&sha=deadbeef"
    ));
    assert!(has_target(
        &recorded,
        "/api/issues?tracker=github&state=open&q=bug"
    ));
    assert!(
        !recorded
            .lock()
            .expect("lock")
            .iter()
            .any(|t| t.starts_with("/api/issues?") && t.contains("scope="))
    );
}
