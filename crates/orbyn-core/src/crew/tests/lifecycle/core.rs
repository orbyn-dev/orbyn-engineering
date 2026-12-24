//! `crew_route` through the real MCP service of a real `Core`, on scripted engine drivers.
//! The drivers count every run they are asked to start; a dry run must start none.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use orbyn_contracts::{
    AuthState, CrewObject, EngineTier, ModelInfo, PermissionMode, RouteDecision,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::tests::support::fake::{caps, draft, model};
use crate::error::{CoreError, Result};
use crate::governance::approvals::RunScope;
use crate::testing::TempDir;
use crate::tools::mcp::McpBinding;
use crate::{CoreConfig, store::NewProject, store::NewThread};

struct Scripted {
    id: &'static str,
    installed: bool,
    auth: AuthState,
    models: Vec<ModelInfo>,
    used_percent: Option<f64>,
    /// A dry run must never ask for limits: this driver panics if it is asked.
    limits_panic: bool,
    starts: Arc<AtomicUsize>,
}

fn scripted(id: &'static str, starts: &Arc<AtomicUsize>) -> Scripted {
    Scripted {
        id,
        installed: true,
        auth: AuthState::NotApplicable,
        models: vec![model(&format!("{id}-model"), id, true)],
        used_percent: None,
        limits_panic: false,
        starts: starts.clone(),
    }
}
#[async_trait]
impl EngineDriver for Scripted {
    fn descriptor(&self) -> EngineDescriptor {
        let mut capabilities = caps();
        capabilities.permission_modes = PermissionMode::ALL.to_vec();
        EngineDescriptor {
            id: self.id.into(),
            name: self.id.into(),
            tier: EngineTier::Acp,
            capabilities,
        }
    }

    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: self.installed.then(|| "/bin/sh".into()),
            version: Some("1.0.0".into()),
            auth: Some(self.auth),
            ..EngineProbe::default()
        }
    }

    async fn models(&self) -> Result<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(self.models.clone())))
    }

    async fn limits(&self) -> Result<Option<Value>> {
        assert!(
            !self.limits_panic,
            "a dry run asked an engine for its limits"
        );
        Ok(self.used_percent.map(|used| {
            json!({ "windows": [{ "id": "w", "label": "5h", "used_percent": used,
                "window_minutes": 300, "resets_at": null }] })
        }))
    }

    async fn start_run(&self, _: RunSpec, _: mpsc::Sender<EngineEvent>) -> Result<RunHandle> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        Err(CoreError::Invalid("a dry run starts nothing".into()))
    }
}

struct Fixture {
    core: Arc<Core>,
    token: String,
    starts: Arc<AtomicUsize>,
    project: String,
    _dir: TempDir,
}

fn fixture(preview: bool, build: impl FnOnce(&Arc<AtomicUsize>) -> Vec<Scripted>) -> Fixture {
    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    // The real Claude and Codex are not on this test's machine, whatever the developer has.
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = preview;
    // These tests route; the confinement the router now reads is tested in `confined` and `crew_refusal`, and a platform with no
    // restriction (Linux, Windows) would otherwise refuse every engine here.
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    core.mcp.bind_host(&core);
    let starts = Arc::new(AtomicUsize::new(0));
    for driver in build(&starts) {
        core.engines.register(Arc::new(driver));
    }
    let project = core
        .store
        .add_project(NewProject {
            path: "/project",
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: "/project".into(),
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
                run_id: "run-lead".into(),
                thread_id: thread.id,
                project_id: project.id.clone(),
                engine: "alpha".into(),
                family: "alpha".into(),
                write_scope: None,
                mode: PermissionMode::Supervised,
            },
            permission_prompt: false,
            skills: Vec::new(),
        })
        .unwrap();
    Fixture {
        _dir: dir,
        core,
        token,
        starts,
        project: project.id,
    }
}

impl Fixture {
    async fn rpc(&self, method: &str, params: Value) -> Value {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        self.core
            .mcp
            .handle(&self.token, &message)
            .await
            .unwrap()
            .unwrap()
    }

    /// Calls `crew_route`; returns the tool result's JSON and whether it is an error.
    async fn route(&self, arguments: Value) -> (Value, bool) {
        let reply = self
            .rpc(
                "tools/call",
                json!({ "name": "crew_route", "arguments": arguments }),
            )
            .await;
        let result = &reply["result"];
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{reply}"));
        (
            serde_json::from_str(text).unwrap(),
            result["isError"] == json!(true),
        )
    }

    fn count(&self, table: &str) -> i64 {
        self.core
            .store
            .reader()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }
}

/// The folder a fixture makes is gone once the fixture does: the store's connections and the data-folder lock close first,
/// because `TempDir` is the fixture's last field. A folder left behind grows the temp folder on every run, and on Windows a
/// removal that runs while a file is still open refuses and leaves the whole tree.
#[tokio::test]
async fn a_fixture_removes_its_temp_directory_when_it_drops() {
    let f = fixture(true, three);
    let path = f._dir.path().to_path_buf();
    assert!(path.exists(), "the fixture made no folder to remove");
    drop(f);
    assert!(!path.exists(), "the fixture left {} behind", path.display());
}

/// The detached recovery start is never joined, so it must not own the core: a strong handle there keeps the store and the
/// data-folder lock open past the fixture that made them.
#[tokio::test]
async fn the_recovery_start_does_not_hold_the_core_alive() {
    let f = fixture(true, three);
    let core = Arc::downgrade(&f.core);
    // Nothing is awaited between the start and the drop, so the spawned task has not run yet: only a strong handle of its
    // own can still upgrade after the fixture is gone.
    f.core.recover_crew_tasks_soon();
    drop(f);
    assert!(
        core.upgrade().is_none(),
        "the detached recovery kept the core, its store and its data-folder lock alive"
    );
}

fn three(starts: &Arc<AtomicUsize>) -> Vec<Scripted> {
    let mut signed_out = scripted("bravo", starts);
    signed_out.auth = AuthState::LoggedOut;
    let mut absent = scripted("charlie", starts);
    absent.installed = false;
    vec![
        scripted("alpha", starts),
        signed_out,
        absent,
        scripted("Zulu", starts),
    ]
}

fn names(reply: &Value) -> Vec<String> {
    reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn with_the_preview_flag_off_the_tool_does_not_exist() {
    let f = fixture(false, three);
    assert!(!f.core.crew_enabled());
    assert!(!names(&f.rpc("tools/list", json!({})).await).contains(&"crew_route".to_owned()));
    let reply = f
        .rpc(
            "tools/call",
            json!({ "name": "crew_route", "arguments": { "brief": draft(json!({})) } }),
        )
        .await;
    assert_eq!(reply["error"]["message"], "Unknown tool crew_route.");
    assert!(CoreConfig::new("/x".into(), "http://127.0.0.1:1".into()).crew_preview);
}

#[tokio::test]
async fn the_dry_run_routes_from_the_machines_own_engines_and_starts_nothing() {
    let f = fixture(true, three);
    assert!(names(&f.rpc("tools/list", json!({})).await).contains(&"crew_route".to_owned()));
    let threads = f
        .core
        .store
        .list_threads(Some(&f.project), false)
        .unwrap()
        .len();

    let (answer, error) = f.route(json!({ "brief": draft(json!({})) })).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["dry_run"], true);
    assert_eq!(answer["routed"], true);
    let decision = &answer["decision"];
    assert_eq!(decision["engine"], "alpha");
    assert_eq!(decision["model"], "alpha-model");
    assert_eq!(decision["effort"], "medium");
    // Valid protocol object whose id is its hash, written by the core.
    assert!(matches!(
        CrewObject::parse(decision),
        Ok(CrewObject::RouteDecision(_))
    ));
    assert_eq!(decision["author"]["role"], "core");
    // Engines the machine has not got are rejected with reasons; none is routed to.
    let rejected: Vec<(String, String)> = decision["rejected"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["engine"].as_str().unwrap().into(),
                r["why"].as_str().unwrap().into(),
            )
        })
        .collect();
    for pair in [
        ("bravo", "not_signed_in"),
        ("charlie", "not_installed"),
        ("claude", "not_installed"),
        ("codex", "not_installed"),
    ] {
        assert!(
            rejected.contains(&(pair.0.into(), pair.1.into())),
            "{rejected:?}"
        );
    }
    assert_eq!(answer["alternatives"], json!([]));
    // An engine a decision cannot name is listed with why, not dropped silently.
    assert_eq!(answer["left_out"][0]["engine"], "Zulu");
    assert!(
        answer["left_out"][0]["why"]
            .as_str()
            .unwrap()
            .contains("protocol token")
    );

    // Nothing started, nothing stored.
    assert_eq!(f.starts.load(Ordering::SeqCst), 0);
    assert_eq!(
        f.core
            .store
            .list_threads(Some(&f.project), false)
            .unwrap()
            .len(),
        threads
    );
    assert_eq!(f.count("crew_tasks"), 0);
    assert_eq!(f.count("crew_route_decisions"), 0);
}

#[tokio::test]
async fn an_explicit_engine_is_checked_and_a_refusal_says_why() {
    let f = fixture(true, three);
    let ask = |id: &str| json!({ "brief": draft(json!({ "engine": { "id": id, "assigned_by": "person", "tag": format!("@{id}") } })) });
    let (answer, error) = f.route(ask("bravo")).await;
    assert!(!error);
    assert_eq!(answer["routed"], false);
    assert_eq!(answer["refusal"]["message"], "bravo isn't signed in.");
    assert_eq!(answer["refusal"]["requested"]["engine"], "bravo");
    assert_eq!(answer["refusal"]["rejected"][0]["why"], "not_signed_in");

    let (answer, _) = f.route(ask("cursor")).await;
    assert_eq!(answer["routed"], false);
    assert_eq!(answer["refusal"]["rejected"][0]["why"], "not_installed");

    let (answer, _) = f.route(ask("alpha")).await;
    assert_eq!(answer["decision"]["assigned_by"], "person");
    assert_eq!(f.starts.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn usage_the_default_engine_and_turned_off_engines_come_from_the_machine() {
    let f = fixture(true, |starts| {
        let mut full = scripted("alpha", starts);
        full.used_percent = Some(100.0);
        vec![full, scripted("bravo", starts), scripted("delta", starts)]
    });
    // This test compares the machine's eligible providers. SameAsLead is
    // qualified separately and would intentionally pin this worker to Alpha.
    set(&f, &f.project, orbyn_contracts::CrewWorkerProvider::Any);
    // An explicit account-unbound read must not become routing quota state.
    f.core.engine_limits("alpha", false).await.unwrap();
    assert!(f.core.cached_limits("alpha").is_none());
    let (answer, _) = f.route(json!({ "brief": draft(json!({})) })).await;
    let why = |engine: &str| {
        answer["decision"]["rejected"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["engine"] == engine)
            .map(|r| r["why"].clone())
    };
    assert_eq!(why("alpha"), None);
    // Three equal engines: the id decides, until the person's default is set.
    assert_eq!(answer["decision"]["engine"], "alpha");
    f.core
        .set_preferences(
            None,
            &[("default_engine".to_owned(), json!("delta"))].into(),
        )
        .unwrap();
    let (answer, _) = f.route(json!({ "brief": draft(json!({})) })).await;
    assert_eq!(answer["decision"]["engine"], "delta");
    assert_eq!(answer["alternatives"].as_array().unwrap().len(), 2);

    // Turned off for this project: rejected with that reason.
    f.core
        .set_preferences(
            Some(&f.project),
            &[("disabled_engines".to_owned(), json!(["delta"]))].into(),
        )
        .unwrap();
    let (answer, _) = f.route(json!({ "brief": draft(json!({})) })).await;
    assert_eq!(answer["decision"]["engine"], "alpha");
    let off = answer["decision"]["rejected"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["engine"] == "delta")
        .unwrap();
    assert!(off["text"].as_str().unwrap().contains("turned off"));
    assert_eq!(f.starts.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn bad_input_is_refused_with_the_protocols_error_codes() {
    let f = fixture(true, three);
    let code = |answer: &Value| answer["code"].as_str().unwrap().to_owned();
    // An answer key (or any unknown field) in the draft.
    let (answer, error) = f
        .route(json!({ "brief": draft(json!({ "answer_key": { "checks": [] } })) }))
        .await;
    assert!(error);
    assert_eq!(code(&answer), "invalid_object");
    // An envelope field the core stamps.
    let (answer, error) = f
        .route(json!({ "brief": draft(json!({ "id": "sha256:x" })) }))
        .await;
    assert!(error);
    assert_eq!(code(&answer), "invalid_object");
    // A key or other argument the tool does not take.
    let (answer, _) = f
        .route(json!({ "brief": draft(json!({})), "answer_key": {} }))
        .await;
    assert_eq!(code(&answer), "invalid_object");
    // A secret anywhere in the draft is refused without echoing it.
    let secret = "sk-abcdefghijklmnopqrstuvwxyz0123";
    let (answer, error) = f
        .route(json!({ "brief": draft(json!({ "outcome": format!("Use {secret}") })) }))
        .await;
    assert!(error);
    assert_eq!(code(&answer), "secret_detected");
    assert!(!answer.to_string().contains(secret));
    // A role the router does not have.
    let (answer, _) = f
        .route(json!({ "brief": draft(json!({})), "role": "boss" }))
        .await;
    assert_eq!(code(&answer), "invalid_object");
    assert_eq!(f.starts.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn limits_are_read_from_the_cache_and_an_engine_is_never_asked() {
    let f = fixture(true, |starts| {
        let mut a = scripted("alpha", starts);
        a.limits_panic = true;
        a.used_percent = Some(100.0);
        let mut b = scripted("bravo", starts);
        b.limits_panic = true;
        vec![a, b]
    });
    // Nothing is cached, so both count as unreported: no quota filter, neutral headroom.
    let (answer, error) = f.route(json!({ "brief": draft(json!({})) })).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["decision"]["engine"], "alpha");
    assert!(
        answer["decision"]["rejected"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["why"] != "quota_exhausted")
    );
    assert!(f.core.cached_limits("alpha").is_none());
    assert_eq!(f.starts.load(Ordering::SeqCst), 0);
}

fn example_brief() -> orbyn_contracts::Brief {
    let text = include_str!(
        "../../../../../../docs/crew/protocol/schemas/examples/brief.valid.basic.json"
    );
    match CrewObject::parse(&serde_json::from_str(text).unwrap()).unwrap() {
        CrewObject::Brief(brief) => brief,
        _ => unreachable!(),
    }
}

fn example_key() -> orbyn_contracts::AnswerKey {
    let text = include_str!(
        "../../../../../../docs/crew/protocol/schemas/examples/answer-key.valid.basic.json"
    );
    match CrewObject::parse(&serde_json::from_str(text).unwrap()).unwrap() {
        CrewObject::AnswerKey(key) => key,
        _ => unreachable!(),
    }
}

/// The example brief without the engine and needs it asks for, so a fake can take it.
fn test_brief() -> orbyn_contracts::Brief {
    let mut brief = example_brief();
    brief.engine = None;
    brief.needs = None;
    brief.id = CrewObject::Brief(brief.clone()).computed_id().unwrap();
    brief
}

fn test_key(brief: &orbyn_contracts::Brief) -> orbyn_contracts::AnswerKey {
    let mut key = example_key();
    key.brief = brief.id.clone();
    key.id = CrewObject::AnswerKey(key.clone()).computed_id().unwrap();
    key
}

fn decide(brief: &orbyn_contracts::Brief, model_id: &str) -> RouteDecision {
    let mut view = crate::crew::tests::support::fake::engine("zed");
    view.models.as_mut().unwrap()[0].id = model_id.into();
    crate::crew::tests::support::fake::routed(
        brief,
        &[view],
        &crate::crew::tests::support::fake::Ask::default(),
    )
}

#[test]
fn a_decision_is_stored_with_its_task_and_shown_later() {
    let dir = TempDir::new();
    let core = Core::open(CoreConfig::new(
        dir.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap();
    let brief = test_brief();
    let task = core
        .store
        .create_crew_task(&brief, &test_key(&brief), "run-01")
        .unwrap();
    let decision = decide(&brief, "mini-1");
    assert_eq!(decision.brief, brief.id);

    core.store_route_decision(&task.id, &decision).unwrap();
    core.store_route_decision(&task.id, &decision).unwrap();
    assert_eq!(
        core.store.crew_route_decisions(&task.id).unwrap(),
        vec![decision.clone()]
    );
    // Storing does not move the lifecycle: that is the next slice's.
    assert_eq!(
        core.store.crew_task(&task.id).unwrap().unwrap().state,
        "briefed"
    );

    // A decision that would carry the key's text is refused, and nothing is stored for it.
    let leaky = decide(&brief, "cargo test -p crew-demo");
    let error = core.store_route_decision(&task.id, &leaky).unwrap_err();
    assert!(error.to_string().contains("AnswerKeyForbidden"), "{error}");
    assert_eq!(core.store.crew_route_decisions(&task.id).unwrap().len(), 1);

    // A decision for another brief is not part of this task.
    let mut other = test_brief();
    other.outcome = "Something else entirely.".into();
    other.id = CrewObject::Brief(other.clone()).computed_id().unwrap();
    let stray = decide(&other, "mini-1");
    assert!(core.store_route_decision(&task.id, &stray).is_err());
}

/// Alpha leads; the person's machine preference favors Bravo if policy permits it.
fn preferred_provider_fixture() -> Fixture {
    let f = fixture(true, |starts| {
        vec![scripted("alpha", starts), scripted("bravo", starts)]
    });
    f.core
        .set_preferences(
            None,
            &[("default_engine".to_owned(), json!("bravo"))].into(),
        )
        .unwrap();
    f
}

async fn routed_engine(f: &Fixture, extra: Value) -> String {
    let mut args = json!({ "brief": draft(json!({})) });
    for (key, value) in extra.as_object().cloned().unwrap_or_default() {
        args[key] = value;
    }
    let (answer, error) = f.route(args).await;
    assert!(!error, "{answer}");
    assert_eq!(f.starts.load(Ordering::SeqCst), 0);
    answer["decision"]["engine"].as_str().unwrap().to_owned()
}

fn set(f: &Fixture, project: &str, value: orbyn_contracts::CrewWorkerProvider) {
    f.core
        .store
        .set_crew_worker_provider(project, value, "user")
        .unwrap();
}

fn put_raw(f: &Fixture, project: &str, text: &str) {
    rusqlite::Connection::open(f._dir.path().join("data/orbyn.sqlite3"))
        .unwrap()
        .execute(
            "INSERT INTO project_preferences (project_id, key, value) VALUES (?1, 'crew_worker_provider', ?2)
             ON CONFLICT (project_id, key) DO UPDATE SET value = excluded.value",
            rusqlite::params![project, text],
        )
        .unwrap();
}

#[tokio::test]
async fn the_default_keeps_a_worker_on_the_leads_provider_despite_another_machine_preference() {
    let f = preferred_provider_fixture();
    assert_eq!(routed_engine(&f, json!({})).await, "alpha");
    let view = f.core.crew_worker_provider_view(&f.project).unwrap();
    assert_eq!(
        view.worker_provider,
        orbyn_contracts::CrewWorkerProvider::SameAsLead
    );
}

#[tokio::test]
async fn a_stored_any_lets_the_preferred_provider_win_and_saving_the_default_clears_it() {
    use orbyn_contracts::CrewWorkerProvider::{Any, SameAsLead};
    let f = preferred_provider_fixture();
    set(&f, &f.project, Any);
    assert_eq!(routed_engine(&f, json!({})).await, "bravo");
    assert_eq!(
        f.core
            .crew_worker_provider_view(&f.project)
            .unwrap()
            .worker_provider,
        Any
    );
    set(&f, &f.project, SameAsLead);
    assert_eq!(routed_engine(&f, json!({})).await, "alpha");
    let rows: i64 = f
        .core
        .store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM project_preferences WHERE key = 'crew_worker_provider'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn an_unknown_or_damaged_stored_value_reads_as_same_as_lead() {
    let f = preferred_provider_fixture();
    for text in ["everyone", "", "ANY", "\"any\"", "{\"any\":true}", "null"] {
        put_raw(&f, &f.project, text);
        assert_eq!(routed_engine(&f, json!({})).await, "alpha", "{text:?}");
        assert_eq!(
            f.core
                .crew_worker_provider_view(&f.project)
                .unwrap()
                .worker_provider,
            orbyn_contracts::CrewWorkerProvider::SameAsLead,
            "{text:?}"
        );
    }
}

#[tokio::test]
async fn the_setting_is_per_project() {
    use orbyn_contracts::CrewWorkerProvider::Any;
    let f = preferred_provider_fixture();
    let other = f
        .core
        .store
        .add_project(NewProject {
            path: "/other",
            name: "other",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    // Another project's `any` does not widen this project's lead.
    set(&f, &other.id, Any);
    assert_eq!(routed_engine(&f, json!({})).await, "alpha");
    assert_eq!(
        f.core
            .crew_worker_provider_view(&other.id)
            .unwrap()
            .worker_provider,
        Any
    );
    // And this project's `any` is its own.
    set(&f, &f.project, Any);
    assert_eq!(routed_engine(&f, json!({})).await, "bravo");
}

#[tokio::test]
async fn setting_and_reading_check_the_preview_flag_and_the_project() {
    let f = preferred_provider_fixture();
    let change = orbyn_contracts::CrewWorkerProviderSet {
        worker_provider: orbyn_contracts::CrewWorkerProvider::Any,
    };
    assert!(
        f.core
            .crew_set_worker_provider("nope", &change)
            .await
            .is_err()
    );
    assert!(f.core.crew_worker_provider_view("nope").is_err());
    let saved = f
        .core
        .crew_set_worker_provider(&f.project, &change)
        .await
        .unwrap();
    assert_eq!(saved.project, f.project);
    assert_eq!(saved.worker_provider, change.worker_provider);
    let audited: i64 = f
        .core
        .store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM audit_events WHERE action = 'crew.worker_provider.set' AND target = ?1",
            [&f.project],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(audited, 1);
    let off = fixture(false, |_| Vec::new());
    assert!(off.core.crew_worker_provider_view(&off.project).is_err());
    assert!(
        off.core
            .crew_set_worker_provider(&off.project, &change)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn ready_team_profile_hides_crew_route_and_routes_via_profile_without_tier_below_lead() {
    use orbyn_contracts::{
        BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
        ProjectCrewProfile, ProjectCrewProfileState, ThreadPostRequest,
    };

    fn opencode_fixture(installed: bool, auth: AuthState) -> Fixture {
        fixture(true, move |starts| {
            let mut opencode = scripted("opencode", starts);
            opencode.installed = installed;
            opencode.auth = auth;
            opencode.models = vec![model(
                "deepseek-v4.1-flash-free",
                "DeepSeek V4.1 Flash",
                true,
            )];
            vec![scripted("alpha", starts), opencode]
        })
    }
    fn opencode_profile(project_id: &str, mode: CrewThreadMode) -> ProjectCrewProfile {
        ProjectCrewProfile {
            project_id: project_id.to_owned(),
            state: ProjectCrewProfileState::Ready,
            stale_reasons: Vec::new(),
            default_thread_mode: Some(mode),
            chief_comms_mode: None,
            work_mode: CrewWorkMode::Isolated,
            roster: vec![
                CrewBotConfig {
                    id: "review".into(),
                    name: "Review".into(),
                    role: CrewBotRole::Reviewer,
                    face_shape: BotFaceShape::Hex,
                    face_color: "#22C55E".into(),
                    provider: "opencode".into(),
                    model: "deepseek-v4.1-flash-free".into(),
                    effort: BotEffort::Medium,
                    ..Default::default()
                },
                CrewBotConfig {
                    id: "research".into(),
                    name: "Research".into(),
                    role: CrewBotRole::Researcher,
                    face_shape: BotFaceShape::Circle,
                    face_color: "#06B6D4".into(),
                    provider: "opencode".into(),
                    model: "deepseek-v4.1-flash-free".into(),
                    effort: BotEffort::Medium,
                    ..Default::default()
                },
                CrewBotConfig {
                    id: "build".into(),
                    name: "Build".into(),
                    role: CrewBotRole::Builder,
                    face_shape: BotFaceShape::Squircle,
                    face_color: "#4F8EF7".into(),
                    provider: "opencode".into(),
                    model: "deepseek-v4.1-flash-free".into(),
                    effort: BotEffort::Medium,
                    worktree_isolated: true,
                    ..Default::default()
                },
            ],
            max_parallel_bots: 4,
            turn_budget: 20,
            chief_wake_ceiling: None,
            execution_policy: None,
            cleanup_worktrees: true,
            max_depth: 1,
            checks: Vec::new(),
            detected_stack: Vec::new(),
            ..ProjectCrewProfile::unconfigured(project_id)
        }
    }
    let f = opencode_fixture(true, AuthState::NotApplicable);

    // 1. Unconfigured profile lists crew_route.
    let unconfigured_tools = names(&f.rpc("tools/list", json!({})).await);
    assert!(
        unconfigured_tools.contains(&"crew_route".to_owned()),
        "{unconfigured_tools:?}"
    );
    assert!(
        unconfigured_tools.contains(&"crew_delegate".to_owned()),
        "{unconfigured_tools:?}"
    );

    // 2. Ready + Team profile omits crew_route while keeping crew_delegate.
    f.core
        .crew_save_project_profile(
            &f.project,
            opencode_profile(&f.project, CrewThreadMode::Team),
        )
        .await
        .unwrap();
    let team_tools = names(&f.rpc("tools/list", json!({})).await);
    assert!(
        !team_tools.contains(&"crew_route".to_owned()),
        "{team_tools:?}"
    );
    assert!(
        team_tools.contains(&"crew_delegate".to_owned()),
        "{team_tools:?}"
    );

    // 3. Direct crew_route calls route through the Ready Team profile without tier_below_lead.
    for (role, extra, expected_bot) in [
        ("code_review", json!({}), "review"),
        ("review", json!({ "lane": "review" }), "review"),
        ("scout", json!({}), "research"),
    ] {
        let mut args = json!({ "brief": draft(json!({})), "role": role });
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            args[k] = v;
        }
        let (answer, is_error) = f.route(args).await;
        assert!(!is_error, "{role}: {answer}");
        assert_eq!(answer["routed"], true, "{role}: {answer}");
        assert_eq!(answer["delegate_tool"], "crew_delegate", "{role}: {answer}");
        assert_eq!(
            answer["recommended_bot"]["bot_id"], expected_bot,
            "{role}: {answer}"
        );
        assert_eq!(answer["decision"]["engine"], "opencode", "{role}: {answer}");
        assert!(
            matches!(
                CrewObject::parse(&answer["decision"]),
                Ok(CrewObject::RouteDecision(_))
            ),
            "{role}: {answer}"
        );
        let rejected = answer["decision"]["rejected"].as_array().unwrap();
        assert!(
            rejected.iter().all(|r| r["why"] != "tier_below_lead"),
            "{role}: {answer}"
        );
    }

    // 4. Explicit brief.engine not matching any enabled bot refuses without silent swap or tier_below_lead.
    let (mismatch, is_error) = f
        .route(json!({
            "brief": draft(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            "role": "code_review"
        }))
        .await;
    assert!(!is_error, "{mismatch}");
    assert_eq!(mismatch["routed"], false, "{mismatch}");
    assert_eq!(
        mismatch["refusal"]["requested"]["engine"], "alpha",
        "{mismatch}"
    );
    let mismatch_rejected = mismatch["refusal"]["rejected"].as_array().unwrap();
    assert!(
        mismatch_rejected
            .iter()
            .all(|r| r["why"] != "tier_below_lead"),
        "{mismatch}"
    );

    // 4b. Matching provider with a different model refuses without silent swap or tier_below_lead.
    let (model_mismatch, is_error) = f
        .route(json!({
            "brief": draft(json!({ "engine": { "id": "opencode", "model": "other-model", "assigned_by": "person" } })),
            "role": "code_review"
        }))
        .await;
    assert!(!is_error, "{model_mismatch}");
    assert_eq!(model_mismatch["routed"], false, "{model_mismatch}");
    assert_eq!(
        model_mismatch["refusal"]["requested"]["engine"], "opencode",
        "{model_mismatch}"
    );
    assert_eq!(
        model_mismatch["refusal"]["requested"]["model"], "other-model",
        "{model_mismatch}"
    );
    let model_mismatch_rejected = model_mismatch["refusal"]["rejected"].as_array().unwrap();
    assert!(
        model_mismatch_rejected
            .iter()
            .all(|r| r["why"] != "tier_below_lead"),
        "{model_mismatch}"
    );

    // 4c. Matching provider and model succeeds.
    let (model_match, is_error) = f
        .route(json!({
            "brief": draft(json!({ "engine": { "id": "opencode", "model": "deepseek-v4.1-flash-free", "assigned_by": "person" } })),
            "role": "code_review"
        }))
        .await;
    assert!(!is_error, "{model_match}");
    assert_eq!(model_match["routed"], true, "{model_match}");
    assert_eq!(
        model_match["decision"]["engine"], "opencode",
        "{model_match}"
    );
    assert_eq!(
        model_match["decision"]["model"], "deepseek-v4.1-flash-free",
        "{model_match}"
    );

    // 5. Worker caller still receives NotAuthorized.
    let lead_thread_id = f
        .core
        .store
        .list_threads(Some(&f.project), false)
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
        .id;
    let worker_thread = f
        .core
        .store
        .create_thread(NewThread {
            project_id: f.project.clone(),
            title: "worker".into(),
            engine: "opencode".into(),
            model: None,
            cwd: "/project".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(lead_thread_id.clone()),
            relation: Some("crew_worker".into()),
            scratch: false,
        })
        .unwrap();
    let brief = test_brief();
    let task = f
        .core
        .store
        .create_crew_task(&brief, &test_key(&brief), "run-w")
        .unwrap();
    f.core
        .store
        .add_crew_run(&task.id, &lead_thread_id, "worker-01")
        .unwrap();
    f.core
        .store
        .set_crew_worker(&task.id, &worker_thread.id, "/project", None)
        .unwrap();
    let worker_token = f
        .core
        .mcp
        .register(McpBinding {
            scope: RunScope {
                run_id: "run-worker".into(),
                thread_id: worker_thread.id,
                project_id: f.project.clone(),
                engine: "opencode".into(),
                family: "opencode".into(),
                write_scope: None,
                mode: PermissionMode::Supervised,
            },
            permission_prompt: false,
            skills: Vec::new(),
        })
        .unwrap();
    let worker_reply = f
        .core
        .mcp
        .handle(
            &worker_token,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "crew_route", "arguments": { "brief": draft(json!({})) } }
            }),
        )
        .await
        .unwrap()
        .unwrap();
    let worker_err: Value = serde_json::from_str(
        worker_reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(worker_reply["result"]["isError"], true, "{worker_reply}");
    assert_eq!(worker_err["code"], "not_authorized", "{worker_err}");

    // 6. Solo mode restores crew_route in tools/list.
    let crew_store = crate::crew::profile::ProjectCrewStore::new(f.core.store.clone());
    let global = crew_store.global_settings().unwrap();
    let profile = crew_store.profile(&f.project).unwrap();
    f.core
        .crew
        .channels
        .post(
            &lead_thread_id,
            &ThreadPostRequest {
                project_id: f.project.clone(),
                text: "solo mode check".into(),
                mode: Some(CrewThreadMode::Solo),
                reply_to_task_id: None,
                run_solo_once: false,
                estimated_files: None,
                requires_new_test: false,
                target_bot_id: None,
            },
            &profile,
            &global,
        )
        .unwrap();
    let solo_tools = names(&f.rpc("tools/list", json!({})).await);
    assert!(
        solo_tools.contains(&"crew_route".to_owned()),
        "{solo_tools:?}"
    );

    // 7. Unavailable matched bot provider (LoggedOut / !installed) returns routed: false with not_signed_in / not_installed.
    for (installed, auth, expected_why) in [
        (true, AuthState::LoggedOut, "not_signed_in"),
        (false, AuthState::NotApplicable, "not_installed"),
    ] {
        let f_unavail = opencode_fixture(installed, auth);
        f_unavail
            .core
            .store
            .save_project_crew_profile(
                &opencode_profile(&f_unavail.project, CrewThreadMode::Team),
                "test",
            )
            .unwrap();
        let (answer, is_error) = f_unavail
            .route(json!({ "brief": draft(json!({})), "role": "code_review" }))
            .await;
        assert!(!is_error, "{expected_why}: {answer}");
        assert_eq!(answer["routed"], false, "{expected_why}: {answer}");
        assert_eq!(
            answer["refusal"]["rejected"][0]["why"], expected_why,
            "{expected_why}: {answer}"
        );
    }
}
