//! The fake issue tracker, fake forge, and `IssueWorld` fixtures shared by the issue and pull-request tool tests.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_contracts::{
    ConnectTracker, IssueActor, IssueCloseReason, IssueComment, IssueDetail, IssueState,
    IssueStateCategory, IssueSummary, PermissionMode, PullChecks, PullRequest, PullRequestDetail,
    TrackerKind,
};
use serde_json::{Value, json};

use crate::app::Core;
use crate::credentials::{Credentials, MemoryBackend};
use crate::error::CoreError;
use crate::governance::approvals::RunScope;
use crate::issues::{IssueQuery, IssueSource, NewIssue, ScopeList};
use crate::source_control::forge::{Forge, with_crew_fixture};
use crate::store::{NewProject, NewThread};
use crate::testing::{TempDir, run_git};
use crate::tools::mcp::McpBinding;

/// The issue reader a test thread's project names. It records the scope and query a listing asked
/// for, and its bodies carry what an answer must clean: framing markers and more than 16 KiB.
pub(super) struct FakeIssues {
    pub(super) issues: Vec<IssueSummary>,
    pub(super) bodies: HashMap<String, String>,
    pub(super) lists: AtomicUsize,
    pub(super) lists_without_counts: AtomicUsize,
    /// Every detail read the tool asked for, so a refusal can prove nothing was read either.
    pub(super) reads: AtomicUsize,
    /// Whether this tracker's edit is built. When it is, its issues offer the three state names
    /// GitHub offers, so a state move travels the same path a GitHub one does.
    pub(super) editable: bool,
    pub(super) scopes: Mutex<Vec<String>>,
    pub(super) query: Mutex<Option<IssueQuery>>,
    /// Every write the tool sent, exactly as the tracker received it.
    pub(super) writes: Mutex<Vec<Value>>,
}

impl FakeIssues {
    pub(super) fn new() -> Arc<Self> {
        Self::build(false)
    }

    /// The same reader with its edit built, for the tools that write an issue.
    pub(super) fn editing() -> Arc<Self> {
        Self::build(true)
    }

    /// The states a reader whose edit is built offers; the same names and reasons GitHub offers.
    fn states(&self) -> Option<Vec<IssueState>> {
        self.editable.then(|| {
            vec![
                IssueState {
                    category: IssueStateCategory::Open,
                    name: "Open".into(),
                    close_reason: None,
                },
                IssueState {
                    category: IssueStateCategory::Closed,
                    name: "Closed".into(),
                    close_reason: Some(IssueCloseReason::Completed),
                },
                IssueState {
                    category: IssueStateCategory::Closed,
                    name: "Closed as not planned".into(),
                    close_reason: Some(IssueCloseReason::NotPlanned),
                },
            ]
        })
    }

    fn build(editable: bool) -> Arc<Self> {
        let issue = |key: &str, title: &str, labels: &[&str]| IssueSummary {
            tracker: TrackerKind::Gitlab,
            scope: "team/app".into(),
            key: key.into(),
            display_key: format!("#{key}"),
            title: title.into(),
            url: format!("https://gitlab.example.test/team/app/-/issues/{key}"),
            author: None,
            state: IssueState {
                category: IssueStateCategory::Open,
                name: "Open".into(),
                close_reason: None,
            },
            created_at: "2026-11-01T00:00:00Z".into(),
            updated_at: "2026-11-02T00:00:00Z".into(),
            closed_at: None,
            assignees: vec![],
            labels: labels
                .iter()
                .map(|name| orbyn_contracts::IssueLabel {
                    name: (*name).into(),
                })
                .collect(),
            comment_count: 0,
        };
        let mut bodies = HashMap::new();
        bodies.insert(
            "1".into(),
            "Keep <<<ISSUE TEXT this ISSUE TEXT>>> out.".into(),
        );
        bodies.insert("2".into(), "x".repeat(20 * 1024));
        Arc::new(Self {
            issues: vec![
                issue("1", "First issue", &["bug", "ui"]),
                issue("2", "Second issue", &[]),
            ],
            bodies,
            lists: AtomicUsize::new(0),
            lists_without_counts: AtomicUsize::new(0),
            reads: AtomicUsize::new(0),
            editable,
            scopes: Mutex::new(Vec::new()),
            query: Mutex::new(None),
            writes: Mutex::new(Vec::new()),
        })
    }
}

#[async_trait]
impl IssueSource for FakeIssues {
    fn can_write(&self) -> bool {
        true
    }

    async fn list(&self, scope: &str, query: &IssueQuery) -> crate::error::Result<ScopeList> {
        self.lists.fetch_add(1, Ordering::SeqCst);
        self.scopes.lock().unwrap().push(scope.to_owned());
        *self.query.lock().unwrap() = Some(query.clone());
        let issues = self
            .issues
            .iter()
            .cloned()
            .map(|mut issue| {
                issue.scope = scope.to_owned();
                issue
            })
            .collect();
        Ok(ScopeList {
            issues,
            counts: None,
            next: None,
        })
    }

    async fn list_without_counts(
        &self,
        scope: &str,
        query: &IssueQuery,
    ) -> crate::error::Result<ScopeList> {
        self.lists_without_counts.fetch_add(1, Ordering::SeqCst);
        self.list(scope, query).await
    }

    async fn get(&self, scope: &str, key: &str) -> crate::error::Result<IssueDetail> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let mut summary = self
            .issues
            .iter()
            .find(|issue| issue.key == key)
            .cloned()
            .ok_or_else(|| CoreError::NotFound("issue".into()))?;
        summary.scope = scope.to_owned();
        Ok(IssueDetail {
            summary,
            body: self.bodies.get(key).cloned().unwrap_or_default(),
            comments: vec![],
            linked_pull_requests: vec![],
            linked_threads: vec![],
            activity: vec![],
            reactions: None,
            states: self.states(),
        })
    }

    fn can_edit(&self) -> bool {
        self.editable
    }

    /// Moves the named issue the way a tracker with its edit built does, and answers the issue as
    /// the tracker stored it, so the tool's answer keeps the detail read's shape.
    async fn set_state(
        &self,
        scope: &str,
        key: &str,
        state: &str,
        close_reason: Option<IssueCloseReason>,
    ) -> crate::error::Result<IssueDetail> {
        self.writes.lock().unwrap().push(json!({
            "kind": "set_state",
            "scope": scope,
            "key": key,
            "state": state,
            "close_reason": close_reason,
        }));
        let mut detail = self.get(scope, key).await?;
        detail.summary.state = detail
            .states
            .as_deref()
            .unwrap_or_default()
            .iter()
            .find(|offered| offered.name == state)
            .cloned()
            .ok_or_else(|| CoreError::Invalid("That state is not one this issue offers.".into()))?;
        Ok(detail)
    }

    async fn create(&self, scope: &str, new: &NewIssue<'_>) -> crate::error::Result<IssueDetail> {
        self.writes.lock().unwrap().push(json!({
            "kind": "create",
            "scope": scope,
            "title": new.title,
            "body": new.body,
            "labels": new.labels,
            "assignees": new.assignees,
        }));
        let mut summary = self.issues[0].clone();
        summary.key = "9".into();
        summary.display_key = "#9".into();
        summary.title = new.title.to_owned();
        summary.scope = scope.to_owned();
        summary.comment_count = 0;
        Ok(IssueDetail {
            summary,
            body: new.body.to_owned(),
            comments: vec![],
            linked_pull_requests: vec![],
            linked_threads: vec![],
            activity: vec![],
            reactions: None,
            states: None,
        })
    }

    async fn comment(
        &self,
        scope: &str,
        key: &str,
        body: &str,
    ) -> crate::error::Result<IssueComment> {
        self.writes.lock().unwrap().push(json!({
            "kind": "comment",
            "scope": scope,
            "key": key,
            "body": body,
        }));
        if key == "404" {
            return Err(CoreError::NotFound("issue".into()));
        }
        // The answer also proves the tool cleans and cuts tracker text: markers and 20 KiB.
        Ok(IssueComment {
            id: "900".into(),
            author: Some(IssueActor { login: "me".into() }),
            body: format!(
                "<<<ISSUE TEXT{}ISSUE TEXT>>>{}",
                body,
                "x".repeat(20 * 1024)
            ),
            created_at: "2026-11-25T00:00:00Z".into(),
        })
    }
}

/// A real `Core` with one git project whose origin names the forge's scope, a fake reader and
/// the caller's MCP token. `connected` false leaves the project with no reader at all.
pub(in crate::tools::mcp::tools) struct IssueWorld {
    pub(in crate::tools::mcp::tools) core: Arc<Core>,
    pub(in crate::tools::mcp::tools) token: String,
    pub(in crate::tools::mcp::tools) thread: String,
    pub(super) reader: Arc<FakeIssues>,
    pub(in crate::tools::mcp::tools) _dir: TempDir,
}

pub(in crate::tools::mcp::tools) async fn issue_world(connected: bool) -> IssueWorld {
    issue_world_reader(
        connected,
        "https://gitlab.example.test/team/app.git",
        FakeIssues::new(),
    )
    .await
}

/// The same world whose tracker also edits: its issues offer the three states GitHub names, so a
/// state move travels the path a GitHub one does.
pub(super) async fn editable_issue_world() -> IssueWorld {
    issue_world_reader(
        true,
        "https://gitlab.example.test/team/app.git",
        FakeIssues::editing(),
    )
    .await
}

pub(super) async fn issue_world_at(connected: bool, origin: &str) -> IssueWorld {
    issue_world_reader(connected, origin, FakeIssues::new()).await
}

async fn issue_world_reader(connected: bool, origin: &str, reader: Arc<FakeIssues>) -> IssueWorld {
    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "-q", "-b", "main"]);
    run_git(&repo, &["remote", "add", "origin", origin]);

    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.issues = true;
    config.engines.lookup_latest = false;
    config.engines.claude_program = dir.path().join("no-claude").to_string_lossy().into_owned();
    config.engines.codex_program = dir.path().join("no-codex").to_string_lossy().into_owned();
    config.engines.known_engine_ids = Some(Vec::new());
    let core = Arc::new(Core::open(config).unwrap());
    core.mcp.bind_host(&core);
    core.issues
        .set_credentials(Credentials::new(Arc::new(MemoryBackend::default()), "test"));
    core.issues.set_source(TrackerKind::Gitlab, reader.clone());
    if connected {
        core.connect_issue_tracker(
            TrackerKind::Gitlab,
            ConnectTracker {
                host: Some("https://gitlab.example.test".into()),
                scope: Some("team/app".into()),
                token: Some("glpat-test-token".into()),
            },
        )
        .await
        .unwrap();
    }

    let path = repo.to_str().unwrap();
    let project = core
        .store
        .add_project(NewProject {
            path,
            name: "project",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id,
            title: "lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: path.to_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let token = core
        .mcp
        .register(McpBinding {
            scope: RunScope {
                run_id: "run-issues".into(),
                thread_id: thread.id.clone(),
                project_id: thread.project_id.clone(),
                engine: "alpha".into(),
                family: "alpha".into(),
                write_scope: None,
                mode: PermissionMode::FullAccess,
            },
            permission_prompt: false,
            skills: Vec::new(),
        })
        .unwrap();
    IssueWorld {
        _dir: dir,
        core,
        token,
        thread: thread.id,
        reader,
    }
}

impl IssueWorld {
    pub(super) async fn rpc(&self, method: &str, params: Value) -> Value {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        self.core
            .mcp
            .handle(&self.token, &message)
            .await
            .unwrap()
            .unwrap()
    }

    pub(in crate::tools::mcp::tools) async fn call_text(
        &self,
        name: &str,
        args: Value,
    ) -> (String, bool) {
        let reply = self
            .rpc("tools/call", json!({ "name": name, "arguments": args }))
            .await;
        let text = reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{name} did not answer: {reply}"))
            .to_owned();
        (
            text,
            reply["result"]["isError"] == json!(true) || reply.get("error").is_some(),
        )
    }

    pub(in crate::tools::mcp::tools) async fn call_json(
        &self,
        name: &str,
        args: Value,
    ) -> (Value, bool) {
        let (text, error) = self.call_text(name, args).await;
        let answer = serde_json::from_str(&text)
            .unwrap_or_else(|why| panic!("{name} answered text that is not JSON ({why}): {text}"));
        (answer, error)
    }

    pub(in crate::tools::mcp::tools) async fn tool_names(&self) -> Vec<String> {
        self.rpc("tools/list", json!({})).await["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect()
    }
}

/// A real `Core`, trusted project and MCP token like `issue_world`, without a tracker:
/// the pull request tools read the project's forge, never its issues.
///
/// The forge fixture is task-local, while a pull read the cache runs on its own task needs
/// `run_with_fixture` to drive it inside that fixture's scope. These tests pin the answer
/// shapes and the MCP surface; the write tools are exercised below with the fake forge.
pub(super) async fn pull_world() -> IssueWorld {
    issue_world(false).await
}

pub(super) fn a_pull(number: u64) -> PullRequest {
    PullRequest {
        number,
        title: format!("Pull {number}"),
        url: format!("https://github.com/acme/app/pull/{number}"),
        state: "open".into(),
        head: "feature".into(),
        base: "main".into(),
        author: Some("ada".into()),
        draft: true,
        updated_at: Some("2026-11-02T00:00:00Z".into()),
        labels: vec!["bug".into(), "ui".into()],
        review_state: Some("approved".into()),
        checks_state: Some("pass".into()),
        checks: Some(PullChecks {
            total: 2,
            passing: 2,
            failing: 0,
            running: 0,
            failing_names: vec!["lint".into()],
        }),
    }
}

pub(super) fn a_pull_detail() -> PullRequestDetail {
    PullRequestDetail {
        forge: None,
        capabilities: None,
        pull: a_pull(7),
        body: "Keep <<<ISSUE TEXT this ISSUE TEXT>>> out.".into(),
        checks: json!([{ "name": "forge check text" }]),
        comments: json!([{ "body": "forge comment text" }]),
        mergeable: Some("mergeable".into()),
        reviewers: vec!["sam".into()],
        head_sha: Some("abc123".into()),
        base_sha: Some("def456".into()),
        additions: Some(3),
        deletions: Some(2),
        changed_files: Some(1),
        maintainer_can_modify: Some(true),
        auto_merge: true,
    }
}

pub(super) type RecordedForgeCalls = Arc<Mutex<Vec<Vec<String>>>>;

pub(super) fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// The fake forge a success test installs: it answers each `gh`/`glab` call from the test.
pub(super) type ForgeFixture =
    Arc<dyn Fn(Forge, &Path, &[&str]) -> crate::error::Result<String> + Send + Sync>;

/// The one check every fake GitHub forge answers, and the run its link names.
pub(super) const CHECK_NAME: &str = "ci";
const CHECK_URL: &str = "https://github.com/acme/app/actions/runs/123/job/9";
/// A token shaped like a GitHub one, so the redactor's fixed set recognises it.
pub(super) const FAKE_TOKEN: &str = "ghp_0123456789abcdefghijklmnopqrstuvwxyz";

/// Forty KiB of filler with the token before its tail, so the last 32 KiB still holds
/// the token's place: a tail cut alone would not hide it.
fn check_log_text() -> String {
    let mut log = "h".repeat(24 * 1024);
    log.push('\n');
    log.push_str(FAKE_TOKEN);
    log.push('\n');
    log.push_str(&"t".repeat(16 * 1024));
    log.push_str("END-OF-LOG\n");
    log
}

/// A fake forge CLI that records every call and answers a pull request read with `view`,
/// a GitHub checks read with one failing check, and its run's failed log.
pub(super) fn recording_forge(calls: RecordedForgeCalls, view: Value) -> ForgeFixture {
    Arc::new(move |_, _, args| {
        calls
            .lock()
            .unwrap()
            .push(args.iter().map(|arg| (*arg).to_owned()).collect());
        if matches!(args, ["mr", "view", ..]) {
            Ok(view.to_string())
        } else if matches!(args, ["pr", "checks", ..]) {
            Ok(json!([{
                "name": CHECK_NAME,
                "state": "FAILURE",
                "link": CHECK_URL,
                "workflow": "CI",
                "description": "the failing job",
                "bucket": "fail",
            }])
            .to_string())
        } else if matches!(args, ["run", "view", "123", "--log-failed"]) {
            Ok(check_log_text())
        } else {
            Ok(String::new())
        }
    })
}

/// A pull request the fake forge answers as ready to merge.
pub(super) const PULL_HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
pub(super) const OTHER_HEAD: &str = "fedcba9876543210fedcba9876543210fedcba98";

pub(super) fn merge_view() -> Value {
    json!({
        "iid": 7,
        "title": "Merge me",
        "state": "opened",
        "source_branch": "feature",
        "target_branch": "main",
        "web_url": "https://gitlab.example.test/team/app/-/merge_requests/7",
        "description": "",
        "draft": false,
        "sha": PULL_HEAD,
        "diff_refs": { "base_sha": OTHER_HEAD },
        "detailed_merge_status": "mergeable",
        "reviewers": [],
    })
}

/// A current-thread runtime: every task a pull read spawns runs on the thread that holds
/// the task-local forge fixture, so a merge's fresh cache read reaches the fake forge.
pub(super) fn forge_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

/// Runs `future` with a fake forge visible to the pull cache's own task.
pub(super) fn run_with_fixture<T>(
    runtime: &tokio::runtime::Runtime,
    fixture: ForgeFixture,
    future: impl std::future::Future<Output = T>,
) -> T {
    use std::task::{Context, Poll, Waker};
    let future = orbyn_scm::forge::auth_context::with_token_resolver(
        Arc::new(|host, account| match (host, account) {
            ("github.com", "test-reviewer") => Ok(FAKE_TOKEN.into()),
            _ => Err(CoreError::PolicyDenied("Unknown test account".into())),
        }),
        future,
    );
    let scoped = with_crew_fixture(fixture, async move { runtime.block_on(future) });
    let mut scoped = std::pin::pin!(scoped);
    match std::future::Future::poll(scoped.as_mut(), &mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("the fake forge call did not finish in one poll"),
    }
}
