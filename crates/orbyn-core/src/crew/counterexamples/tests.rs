use std::{path::Path, sync::Arc};

use orbyn_contracts::{
    CounterexampleFixture, CounterexampleRun, RunStatus, ScenarioCache, ScenarioDecision,
    ScenarioDraft, ScenarioItem, ScenarioRevise, ScenarioRule, ScenarioSpec, ScenarioStatus,
    ScenarioStep,
};

use crate::{Core, CoreConfig, crew::fixtures, error::CoreError, testing::TempDir};

fn open(data: &Path) -> Arc<Core> {
    let mut config = CoreConfig::new(data.to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    Arc::new(Core::open(config).unwrap())
}

fn spec() -> ScenarioSpec {
    ScenarioSpec {
        fixture: CounterexampleFixture::ReviewsSwitchIdentity,
        items: vec![
            ScenarioItem {
                key: "old".into(),
                label: "#41".into(),
                title: "First layer".into(),
            },
            ScenarioItem {
                key: "new".into(),
                label: "#42".into(),
                title: "Second layer".into(),
            },
        ],
        rule: ScenarioRule::Identity,
        steps: vec![
            ScenarioStep::Open,
            ScenarioStep::Select { item: "old".into() },
            ScenarioStep::Select { item: "new".into() },
        ],
        cache: ScenarioCache::Cold,
    }
}

fn draft(title: &str) -> ScenarioDraft {
    ScenarioDraft {
        title: title.into(),
        spec: spec(),
        thread_id: None,
        message_id: None,
        decision_id: None,
    }
}

fn setup() -> (TempDir, Arc<Core>, String) {
    let dir = TempDir::new();
    let core = open(dir.path());
    let project = fixtures::project(
        &core,
        &dir.path().to_string_lossy(),
        "Counterexamples",
        false,
    );
    core.store.trust_project(&project.id, "test").unwrap();
    (dir, core, project.id)
}

#[test]
fn fixtures_pin_their_names_versions_and_digests() {
    let cases = [
        (
            CounterexampleFixture::ReviewsSwitchIdentity,
            "reviews.switch-identity",
            "18374e65d693c93ddc12b80305a3aeaaa7b76b80e1fb0949a0cb9a169f201bb6",
        ),
        (
            CounterexampleFixture::IssuesSwitchIdentity,
            "issues.switch-identity",
            "20afcb4564fb99d156a386dab89973fa74000ad32beef061637f70b715a110f6",
        ),
        (
            CounterexampleFixture::ReviewsSwitchIdentityFixture,
            "reviews.switch-identity-fixture",
            "e09a5af287802e6207365cbae5e22db918de42a7ae9006ec3ae83d05dcae79ea",
        ),
    ];
    for (fixture, name, digest) in cases {
        assert_eq!(super::fixture_name(fixture), name);
        assert_eq!(super::fixture_version(fixture), "1");
        assert_eq!(super::fixture_digest(fixture), digest);
        // The documented derivation: sha256("orbyn-counterexample-fixture:v1:<fixture name>").
        let derived =
            crate::util::sha256_hex(format!("orbyn-counterexample-fixture:v1:{name}").as_bytes());
        assert_eq!(digest, derived);
    }
}

#[tokio::test]
async fn calibration_fixture_scenario_binds_its_name_and_digest() {
    let (_dir, core, project) = setup();
    let mut calibration = draft("Calibration: broken Reviews page");
    calibration.spec.fixture = CounterexampleFixture::ReviewsSwitchIdentityFixture;
    let created = core
        .crew_counterexample_create(&project, calibration, true)
        .unwrap();
    assert_eq!(
        created.spec.fixture,
        CounterexampleFixture::ReviewsSwitchIdentityFixture
    );
    assert_eq!(
        created.fixture_digest,
        "e09a5af287802e6207365cbae5e22db918de42a7ae9006ec3ae83d05dcae79ea"
    );
    assert_eq!(
        super::fixture_name(created.spec.fixture),
        "reviews.switch-identity-fixture"
    );
}

#[tokio::test]
async fn scenarios_version_supersede_and_evidence_binds_the_exact_version() {
    let (dir, core, project) = setup();
    let created = core
        .crew_counterexample_create(&project, draft("Switching reviews keeps the detail"), true)
        .unwrap();
    assert_eq!(created.version, 1);
    assert_eq!(created.status, ScenarioStatus::Active);
    assert_eq!(created.fixture_digest.len(), 64);

    // A revision must name the version it replaces; a wrong digest is stale.
    let mut wrong = draft("Switching reviews keeps the detail");
    wrong.spec.cache = ScenarioCache::Warm;
    let stale = ScenarioRevise {
        title: "Switching reviews keeps the detail".into(),
        spec: wrong.spec.clone(),
        digest: "not-the-digest".into(),
    };
    assert!(matches!(
        core.crew_counterexample_revise(&project, &created.id, stale),
        Err(CoreError::Stale(_))
    ));
    let revised = core
        .crew_counterexample_revise(
            &project,
            &created.id,
            ScenarioRevise {
                title: "Switching reviews keeps the detail".into(),
                spec: wrong.spec,
                digest: created.digest.clone(),
            },
        )
        .unwrap();
    assert_eq!(revised.version, 2);
    assert_eq!(revised.id, created.id);
    assert_ne!(revised.digest, created.digest);
    let old = core
        .crew_counterexample_scenario(&project, &created.id, Some(1))
        .unwrap();
    assert_eq!(old.status, ScenarioStatus::Superseded);
    assert_eq!(old.superseded_by, Some(2));
    // Accepting the old version's digest is stale now.
    assert!(matches!(
        core.crew_counterexample_accept(
            &project,
            &created.id,
            ScenarioDecision {
                digest: created.digest.clone()
            },
        ),
        Err(CoreError::Stale(_))
    ));
    // Reopening reads the same versions.
    drop(core);
    let core = open(dir.path());
    let again = core
        .crew_counterexample_scenario(&project, &created.id, None)
        .unwrap();
    assert_eq!(again, revised);
    let all = core.crew_counterexample_project(&project).await.unwrap();
    assert_eq!(all.scenarios.len(), 2);
    assert!(all.enabled);
    assert!(!all.runner.available, "no runner is configured by default");
    assert!(all.runner.reason.is_some());
}

#[tokio::test]
async fn drafts_need_a_person_to_accept_and_retired_scenarios_do_not_revise() {
    let (_dir, core, project) = setup();
    let draft_one = core
        .crew_counterexample_create(&project, draft("Proposed from a correction"), false)
        .unwrap();
    assert_eq!(draft_one.status, ScenarioStatus::Draft);
    let accepted = core
        .crew_counterexample_accept(
            &project,
            &draft_one.id,
            ScenarioDecision {
                digest: draft_one.digest.clone(),
            },
        )
        .unwrap();
    assert_eq!(accepted.status, ScenarioStatus::Active);
    // Retiring is idempotent and keeps the version readable.
    let retired = core
        .crew_counterexample_retire(
            &project,
            &draft_one.id,
            ScenarioDecision {
                digest: accepted.digest.clone(),
            },
        )
        .unwrap();
    assert_eq!(retired.status, ScenarioStatus::Retired);
    let revised = ScenarioRevise {
        title: "Proposed from a correction".into(),
        spec: {
            let mut next = spec();
            next.cache = ScenarioCache::Warm;
            next
        },
        digest: retired.digest.clone(),
    };
    assert!(matches!(
        core.crew_counterexample_revise(&project, &draft_one.id, revised),
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn scenarios_reject_secrets_hostile_shapes_and_cross_project_sources() {
    let (_dir, core, project) = setup();
    let other = fixtures::project(&core, "/tmp/other-counterexamples", "Other", false);
    core.store.trust_project(&other.id, "test").unwrap();
    let thread = fixtures::thread(
        &core,
        fixtures::ThreadSeed::new(&other.id, "Other", "codex", &other.path),
    );
    let mut cross = draft("Cross project");
    cross.thread_id = Some(thread.id.clone());
    assert!(matches!(
        core.crew_counterexample_create(&project, cross, false),
        Err(CoreError::NotFound(_))
    ));
    // A correction must name the person's message in the thread, not only the thread.
    let own = fixtures::thread(
        &core,
        fixtures::ThreadSeed::new(&project, "Reviews", "codex", &_dir.path().to_string_lossy()),
    );
    let mut thread_only = draft("Thread only");
    thread_only.thread_id = Some(own.id.clone());
    assert!(matches!(
        core.crew_counterexample_create(&project, thread_only, false),
        Err(CoreError::Invalid(_))
    ));
    let mut secret = draft("Use sk-abcdefghijklmnopqrstuvwxyz1234567890");
    secret.title = "token sk-abcdefghijklmnopqrstuvwxyz1234567890".into();
    assert!(matches!(
        core.crew_counterexample_create(&project, secret, true),
        Err(CoreError::Invalid(_))
    ));
    let mut too_many = draft("Too many items");
    while too_many.spec.items.len() < 5 {
        let at = too_many.spec.items.len();
        too_many.spec.items.push(ScenarioItem {
            key: format!("k{at}"),
            label: format!("#{at}"),
            title: "Item".into(),
        });
    }
    assert!(matches!(
        core.crew_counterexample_create(&project, too_many, true),
        Err(CoreError::Invalid(_))
    ));
    let mut unknown = draft("Unknown item");
    unknown.spec.steps.push(ScenarioStep::Select {
        item: "missing".into(),
    });
    assert!(matches!(
        core.crew_counterexample_create(&project, unknown, true),
        Err(CoreError::Invalid(_))
    ));
    let mut selector = draft("Selector injection");
    selector.spec.items[0].title = ".iss-rows > li".into();
    // A selector-looking title is harmless display text, never an instruction to the runner.
    let created = core
        .crew_counterexample_create(&project, selector, true)
        .unwrap();
    assert!(created.spec.items[0].title.contains("iss-rows"));
    // Another project cannot see the scenario and an untrusted project is refused.
    assert!(matches!(
        core.crew_counterexample_scenario(&other.id, &created.id, None),
        Err(CoreError::NotFound(_))
    ));
    core.store.untrust_project_for_test(&project);
    assert!(matches!(
        core.crew_counterexample_project(&project).await,
        Err(CoreError::FolderUntrusted)
    ));
}

#[tokio::test]
async fn a_run_left_running_is_inconclusive_after_restart() {
    let (dir, core, project) = setup();
    let scenario = core
        .crew_counterexample_create(&project, draft("Restart safety"), true)
        .unwrap();
    let created = crate::util::now();
    let run = CounterexampleRun {
        id: "run-restart".into(),
        project_id: project.clone(),
        scenario_id: scenario.id.clone(),
        scenario_version: scenario.version,
        digest: scenario.digest.clone(),
        fixture: scenario.spec.fixture,
        fixture_digest: scenario.fixture_digest.clone(),
        revision: "abc".into(),
        status: RunStatus::Running,
        report: None,
        runner: None,
        error: None,
        thread_id: None,
        started_at: Some(created.clone()),
        finished_at: None,
        created_at: created.clone(),
        updated_at: created,
    };
    core.store.counterexample_insert_run(&run).unwrap();
    drop(core);
    let core = open(dir.path());
    let after = core
        .store
        .counterexample_run(&project, "run-restart")
        .unwrap();
    assert_eq!(after.status, RunStatus::Inconclusive);
    assert!(after.error.unwrap().contains("restarted"));
    assert!(after.finished_at.is_some());
}
