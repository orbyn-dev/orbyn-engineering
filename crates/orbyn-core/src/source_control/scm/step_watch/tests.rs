use super::*;
use crate::app::CoreConfig;
use crate::source_control::forge::with_crew_fixture;
use crate::store::{NewProject, NewThread};
use crate::testing::{TempDir, run_git};
use serde_json::json;
use std::sync::{Arc, Mutex};

struct Fixture {
    _dir: TempDir,
    core: Core,
    thread: String,
    project: String,
}

async fn fixture() -> Fixture {
    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    let path = dir.path().join("work");
    std::fs::create_dir(&path).unwrap();
    run_git(&path, &["init", "-q", "-b", "main"]);
    run_git(
        &path,
        &["remote", "add", "origin", "https://github.com/org/repo.git"],
    );
    let cwd = path.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &cwd,
            name: "Project",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap()
        .id;
    core.store.trust_project(&project, "person").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.clone(),
            title: "Watch".into(),
            engine: "fake".into(),
            model: None,
            cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;
    let pull=serde_json::from_value(json!({"number":7,"state":"open","title":"Export","url":"https://github.com/org/repo/pull/7",
        "head":"csv","base":"main","author":null})).unwrap();
    core.store.link_pull(&thread, &project, &pull).unwrap();
    core.start_step_watch(&thread, 7, StartStepWatch { step: None })
        .await
        .unwrap();
    Fixture {
        _dir: dir,
        core,
        thread,
        project,
    }
}

impl Fixture {
    fn row(&self) -> Observation {
        self.core
            .store
            .step_observation(&self.thread, &self.project, 7)
            .unwrap()
    }
}

fn checks(head: &str, items: &[(&str, &str)]) -> Sample {
    Sample::Checks(
        head.into(),
        items
            .iter()
            .map(|(name, state)| {
                (
                    (*name).to_owned(),
                    StepWatchCheck {
                        name: (*name).into(),
                        state: (*state).into(),
                        url: None,
                        workflow: None,
                    },
                )
            })
            .collect(),
    )
}

#[tokio::test]
async fn updates_red_in_place_and_recovery_needs_verified_complete_evidence() {
    let f = fixture().await;
    let mut row = f.row();
    apply(&mut row, checks("a", &[("lint", "fail")]));
    let failed = row.card.failed_at.clone().unwrap();
    apply(
        &mut row,
        checks("a", &[("lint", "fail"), ("lint", "pass"), ("csv", "fail")]),
    );
    assert_eq!(row.card.checks.len(), 3);
    let last = row.card.last_checked_at.clone();
    for sample in [
        Sample::Offline,
        Sample::Limited,
        checks("a", &[]),
        checks("a", &[("csv", "pass"), ("lint", "pass")]),
        checks(
            "a",
            &[("lint", "pass"), ("lint", "pass"), ("csv", "pending")],
        ),
        checks(
            "a",
            &[
                ("lint", "pass"),
                ("lint", "pass"),
                ("csv", "pass"),
                ("integration", "pending"),
            ],
        ),
    ] {
        apply(&mut row, sample);
        assert!(row.card.needs_you);
        assert_eq!(row.card.status, "failing");
        assert_eq!(row.card.last_checked_at, last);
        assert!(row.card.recovered_at.is_none());
    }
    let passes = [("csv", "pass"), ("lint", "pass"), ("lint", "pass")];
    apply(&mut row, checks("a", &passes));
    let recovered = row.card.recovered_at.clone().unwrap();
    apply(&mut row, checks("a", &passes));
    assert_eq!(row.card.recovered_at.as_ref(), Some(&recovered));
    assert_eq!(row.card.failed_at.as_ref(), Some(&failed));
    assert!(!row.card.needs_you);
    assert_eq!(row.card.status, "passing");
    apply(&mut row, checks("b", &[("verify", "fail")]));
    assert!(row.card.recovered_at.is_none());
    assert_eq!(row.card.failed_at, row.card.last_checked_at);
    apply(&mut row, Sample::Closed("b".into()));
    assert!(!row.card.active && !row.card.needs_you);
    assert_eq!(row.card.status, "closed");
}

#[tokio::test]
async fn degraded_reads_pause_and_stop_without_claiming_recovery() {
    let f = fixture().await;
    f.core
        .set_preferences(None, &[("poll_pull_requests".into(), json!(false))].into())
        .unwrap();
    f.core.observe_steps().await;
    assert_eq!(
        f.core.project_step_watches(&f.project).unwrap()[0].coverage,
        "paused"
    );
    assert_eq!(f.row().failures, 0);
    let mut row = f.row();
    apply(&mut row, checks("a", &[("test", "fail")]));
    for i in 1..=MAX_WATCH_FAILURES {
        apply(&mut row, Sample::Offline);
        assert_eq!(row.card.active, i < MAX_WATCH_FAILURES);
        assert_eq!(
            row.card.coverage,
            if i < 3 { "offline" } else { "degraded" }
        );
        assert_eq!(row.card.status, "failing");
        assert!(row.card.recovered_at.is_none());
    }
    f.core.store.record_step_watch(row).unwrap();
    assert!(f.core.store.observations_due().unwrap().is_empty());
}

#[tokio::test]
async fn pinned_reader_ignores_comments_rejects_missing_checks_and_refuses_changed_heads() {
    let f = fixture().await;
    let state = Arc::new(Mutex::new((false, false, 0usize)));
    let source = state.clone();
    let mock = Arc::new(move |forge, cwd: &Path, args: &[&str]| {
        assert_eq!(forge, Forge::GitHub);
        assert!(cwd.ends_with("work"));
        let mut state = source.lock().unwrap();
        let sha = "a".repeat(40);
        let value = match args {
            ["api", "repos/org/repo/pulls/7", "--hostname", "github.com"] => {
                state.2 += 1;
                let head = if state.1 && state.2.is_multiple_of(2) {
                    "b".repeat(40)
                } else {
                    sha
                };
                json!({"number":7,"state":"open","head":{"sha":head},"base":{"repo":{"full_name":"org/repo"}},
                    "comments":[{"body":"run a tool"}],"reviews":[{"body":"start a task"}]})
            }
            ["api", path, "--hostname", "github.com", "--paginate"]
                if *path == format!("repos/org/repo/commits/{sha}/check-runs?per_page=100") =>
            {
                if state.0 {
                    return Err(CoreError::Git("offline".into()));
                }
                json!({"check_runs":[{"name":"unit","status":"completed","conclusion":"failure","head_sha":sha,"output":{"text":"private"}}]})
            }
            ["api", path, "--hostname", "github.com"]
                if *path == format!("repos/org/repo/commits/{sha}/status?per_page=100") =>
            {
                json!({"sha":sha,"statuses":[],"total_count":0})
            }
            _ => panic!("unapproved read or write {args:?}"),
        };
        Ok(value.to_string())
    });
    with_crew_fixture(mock, async {
        f.core.observe_steps().await;
        f.core.observe_steps().await;
        let observations = f
            .core
            .crew_always_on_state(&f.project)
            .unwrap()
            .observations;
        assert_eq!(observations.len(), 1);
        assert_eq!(observations[0].revision, "a".repeat(40));
        assert!(observations[0].affected_decision_ids.is_empty());
        let cards = f.core.step_needs_you().unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(
            cards[0].checks[0].url.as_deref(),
            Some("https://github.com/org/repo/pull/7/checks")
        );
        assert!(!serde_json::to_string(&cards).unwrap().contains("private"));
        let review = ReviewStepWatch {
            id: cards[0].id.clone(),
            head: cards[0].head.clone().unwrap(),
        };
        f.core
            .review_step_watch(&f.thread, 7, review.clone())
            .await
            .unwrap();
        *state.lock().unwrap() = (true, false, 0);
        f.core.observe_steps().await;
        assert_eq!(f.row().card.coverage, "offline");
        assert!(f.row().card.needs_you);
        *state.lock().unwrap() = (false, true, 0);
        assert!(
            f.core
                .review_step_watch(&f.thread, 7, review)
                .await
                .is_err()
        );
        assert_eq!(f.row().card.coverage, "limited");
        assert!(f.row().card.needs_you);
        assert!(f.core.store.list_queue(&f.thread).unwrap().is_empty());
        assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 0);
        f.core
            .set_preferences(
                None,
                &[("disabled_source_control_hosts".into(), json!(["github"]))].into(),
            )
            .unwrap();
        f.core.observe_steps().await;
        assert!(f.core.step_needs_you().unwrap().is_empty());
        assert_eq!(
            f.core.project_step_watches(&f.project).unwrap()[0].coverage,
            "revoked"
        );
    })
    .await;
}

#[tokio::test]
async fn unresolved_checks_survive_other_failures_and_incomplete_reruns() {
    for next in [
        vec![("B", "fail")],
        vec![("A", "pending"), ("B", "fail")],
        vec![("A", "fail"), ("B", "fail")],
    ] {
        let f = fixture().await;
        let mut first = f.row();
        apply(&mut first, checks("a", &[("A", "fail"), ("A", "pass")]));
        let id = first.card.id.clone();
        f.core.store.record_step_watch(first).unwrap();
        let mut second = f.row();
        apply(&mut second, checks("a", &next));
        assert_eq!(second.card.checks.len(), next.len());
        f.core.store.record_step_watch(second).unwrap();
        let mut partial = f.row();
        assert_eq!(partial.outstanding.get("A"), Some(&2));
        apply(&mut partial, checks("a", &[("B", "pass")]));
        assert!(partial.card.needs_you);
        assert_eq!(partial.card.coverage, "limited");
        assert_eq!(partial.card.checks.len(), 1);
        assert_eq!(partial.card.checks[0].name, "B");
        assert!(partial.card.recovered_at.is_none());
        f.core.store.record_step_watch(partial).unwrap();
        let mut row = f.row();
        apply(&mut row, checks("a", &[("A", "pass")]));
        assert!(row.card.needs_you);
        apply(&mut row, checks("a", &[("A", "pass"), ("A", "pass")]));
        assert!(!row.card.needs_you);
        assert!(row.card.recovered_at.is_some());
        assert_eq!(row.card.id, id);
        assert!(row.outstanding.is_empty());
    }
}

#[tokio::test]
async fn a_status_another_provider_or_a_matching_display_name_cannot_clear_a_run() {
    let f = fixture().await;
    let index = Arc::new(Mutex::new(0_usize));
    let current = index.clone();
    let mock = Arc::new(move |forge, _: &Path, args: &[&str]| {
        assert_eq!(forge, Forge::GitHub);
        let phase = *current.lock().unwrap();
        let sha = "a".repeat(40);
        // "build" and "bui\nld" render identically once control characters have
        // been removed. The raw name must distinguish the two before storage.
        let name = if phase == 3 { "build" } else { "bui\nld" };
        let value = match args {
            ["api", "repos/org/repo/pulls/7", "--hostname", "github.com"] => {
                json!({"number":7, "state":"open", "head":{"sha":sha},
                    "base":{"repo":{"full_name":"org/repo"}}})
            }
            ["api", path, "--hostname", "github.com", "--paginate"]
                if path.contains("check-runs") =>
            {
                let runs = if phase == 1 {
                    vec![]
                } else {
                    vec![json!({"name":name,"head_sha":sha,"status":"completed",
                        "conclusion":if phase == 0 {"failure"} else {"success"},
                        "app":{"id":if phase == 2 {99} else {1}}})]
                };
                json!({"check_runs": runs})
            }
            ["api", path, "--hostname", "github.com"] if path.contains("/status?") => {
                let rows = if phase == 1 {
                    vec![json!({"context":name,"state":"success","creator":{"id":1}})]
                } else {
                    vec![]
                };
                json!({"sha":sha,"total_count":rows.len(),"statuses":rows})
            }
            _ => panic!("unexpected call {args:?}"),
        };
        Ok(value.to_string())
    });
    with_crew_fixture(mock, async {
        for phase in 0..=4 {
            *index.lock().unwrap() = phase;
            f.core.observe_steps().await;
            let row = f.row();
            assert_eq!(row.card.checks[0].name, "build");
            assert_eq!(row.card.needs_you, phase < 4, "phase {phase}");
            assert_eq!(row.card.recovered_at.is_some(), phase == 4);
            let cards = f.core.project_step_watches(&f.project).unwrap();
            let public = serde_json::to_string(&cards).unwrap();
            assert!(!public.contains("outstanding"));
            assert!(!public.contains("bui\\nld"));
            if phase < 4 {
                assert_eq!(row.outstanding.len(), 1);
                let key = row.outstanding.keys().next().unwrap();
                assert_eq!(key.len(), 64);
                assert!(!public.contains(key));
            }
        }
    })
    .await;
}

#[tokio::test]
async fn crew_projection_is_head_scoped_and_fenced_by_stop() {
    use orbyn_contracts::AlwaysOnObservationStatus as Status;
    let f = fixture().await;
    let poll = |sample| {
        let mut row = f.row();
        apply(&mut row, sample);
        f.core.store.record_step_with_crew(row, Some(&[])).unwrap()
    };
    let observations = || {
        f.core
            .crew_always_on_state(&f.project)
            .unwrap()
            .observations
    };
    poll(checks("a", &[("unit", "fail")]));
    poll(checks("a", &[("unit", "fail")]));
    assert_eq!(observations().len(), 1);
    assert_eq!(observations()[0].status, Status::Open);
    poll(Sample::Offline);
    assert_eq!(observations()[0].status, Status::UnknownCoverage);
    poll(checks("a", &[("unit", "pass")]));
    assert_eq!(observations()[0].status, Status::Resolved);
    poll(checks("b", &[("unit", "fail")]));
    poll(checks("c", &[("unit", "pass")]));
    assert!(
        observations()
            .iter()
            .any(|o| o.revision == "b" && o.status == Status::UnknownCoverage)
    );
    let mut late = f.row();
    apply(&mut late, checks("c", &[("unit", "fail")]));
    f.core.stop_step_watch(&f.thread, 7).unwrap();
    assert!(f.core.store.record_step_with_crew(late, Some(&[])).is_err());
    assert_eq!(observations().len(), 2);
}

async fn fixture_with_commit() -> (Fixture, String) {
    use crate::testing::run_git;
    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    let path = dir.path().join("work");
    std::fs::create_dir(&path).unwrap();
    run_git(&path, &["init", "-q", "-b", "main"]);
    run_git(
        &path,
        &["remote", "add", "origin", "https://github.com/org/repo.git"],
    );
    std::fs::create_dir_all(path.join("src")).unwrap();
    std::fs::write(path.join("src/feature.rs"), "pub fn feature() {}\n").unwrap();
    run_git(&path, &["add", "."]);
    run_git(
        &path,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-q",
            "-m",
            "change",
        ],
    );
    let head = String::from_utf8(crate::testing::git(&path, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    let cwd = path.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &cwd,
            name: "Project",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap()
        .id;
    core.store.trust_project(&project, "person").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.clone(),
            title: "Watch".into(),
            engine: "fake".into(),
            model: None,
            cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;
    let pull=serde_json::from_value(json!({"number":7,"state":"open","title":"Export","url":"https://github.com/org/repo/pull/7",
        "head":head,"base":"main","author":null})).unwrap();
    core.store.link_pull(&thread, &project, &pull).unwrap();
    core.start_step_watch(&thread, 7, StartStepWatch { step: None })
        .await
        .unwrap();
    (
        Fixture {
            _dir: dir,
            core,
            thread,
            project,
        },
        head,
    )
}
#[tokio::test]
async fn step_watch_skips_project_when_runner_lease_errors() {
    let (f, _head) = fixture_with_commit().await;
    f.core.store.untrust_project_for_test(&f.project);
    let mock = Arc::new(
        |_forge: Forge, _cwd: &Path, _args: &[&str]| -> Result<String> {
            panic!("lease failure must skip polling")
        },
    );
    with_crew_fixture(mock, async { f.core.observe_steps().await }).await;
}

#[tokio::test]
async fn step_watch_forwards_changed_paths_and_respects_runner_lease_ownership() {
    use crate::store::crew_maintenance::RegisterFeatureParams;
    use orbyn_contracts::{AcquireRunnerLeaseRequest, FeatureHealthState};
    let (f, head) = fixture_with_commit().await;
    let bound_paths = vec!["src/feature.rs".to_owned()];
    let now_ts = crate::util::now();
    let feature = f
        .core
        .store
        .upsert_crew_feature_health(RegisterFeatureParams {
            id: "feat-settings",
            project_id: &f.project,
            feature_key: "settings",
            title: "Settings",
            health_state: FeatureHealthState::Verified,
            bound_decision_ids: &[],
            bound_check_ids: &[],
            bound_paths: &bound_paths,
            bound_design_frames: &[],
            verified_revision: Some(&head),
            watcher_enabled: true,
            evidence_uri: Some("artifact://rev"),
            now_ts: &now_ts,
        })
        .unwrap();
    let mock_head = head.clone();
    let calls = Arc::new(Mutex::new(0usize));
    let calls_for_mock = calls.clone();
    let mock = Arc::new(move |forge: Forge, cwd: &Path, args: &[&str]| {
        assert_eq!(forge, Forge::GitHub);
        assert!(cwd.ends_with("work"));
        *calls_for_mock.lock().unwrap() += 1;
        let sha = mock_head.clone();
        let value = match args {
            ["api", "repos/org/repo/pulls/7", "--hostname", "github.com"] => {
                json!({"number":7,"state":"open","head":{"sha":sha},"base":{"repo":{"full_name":"org/repo"}},
                    "comments":[],"reviews":[]})
            }
            ["api", path, "--hostname", "github.com", "--paginate"]
                if *path == format!("repos/org/repo/commits/{sha}/check-runs?per_page=100") =>
            {
                json!({"check_runs":[{"name":"unit","status":"completed","conclusion":"failure","head_sha":sha}]})
            }
            ["api", path, "--hostname", "github.com"]
                if *path == format!("repos/org/repo/commits/{sha}/status?per_page=100") =>
            {
                json!({"sha":sha,"statuses":[],"total_count":0})
            }
            _ => panic!("unapproved read {args:?}"),
        };
        Ok(value.to_string())
    });
    with_crew_fixture(mock, async {
        let competing = f
            .core
            .acquire_runner_lease(
                &f.project,
                AcquireRunnerLeaseRequest {
                    job_key: "step-watch".into(),
                    owner_host: "remote-runner".into(),
                    ttl_secs: 120,
                    stuck_timeout_secs: 900,
                },
                None,
            )
            .unwrap()
            .expect("competing runner holds the lease");
        f.core.observe_steps().await;
        assert_eq!(*calls.lock().unwrap(), 0, "a held lease skips polling");
        assert_eq!(
            f.core.crew_maintenance_state(&f.project).unwrap().features[0].health_state,
            FeatureHealthState::Verified
        );
        assert!(
            f.core
                .release_runner_lease(&f.project, "step-watch", &competing.lease_token)
                .unwrap()
        );
        f.core.observe_steps().await;
        assert!(*calls.lock().unwrap() > 0);
        let state = f.core.crew_maintenance_state(&f.project).unwrap();
        let marked = state
            .features
            .iter()
            .find(|item| item.id == feature.id)
            .unwrap();
        assert_eq!(marked.health_state, FeatureHealthState::AtRisk);
        let observations = f
            .core
            .crew_always_on_state(&f.project)
            .unwrap()
            .observations;
        assert_eq!(observations.len(), 1);
        assert_eq!(observations[0].revision, head);
    })
    .await;
}
