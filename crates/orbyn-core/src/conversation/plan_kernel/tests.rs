//! Registered thread session-plan read through the Kernel: parity with the original, fallback on
//! internal/blocked/disabled/disposed failures, refusal never retried, moved-thread and missing
//! thread behaviour, history, thread switching, trust behaviour, restart recovery and independence
//! from the briefing plugins.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use orbyn_contracts::{SessionPlan, SessionPlanState, SessionPlanStep, UpdateSessionPlan};

use super::*;
use crate::app::{Core, CoreConfig};
use crate::crew::briefing::kernel::BriefingQuery;
use crate::crew::fixtures;
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    AvailabilityState, Call, KernelError, Outcome, QueryHandler, Registry, RegistryBuilder,
    RequestScope, ScopeKind,
};

fn open_with(reads: &[&str]) -> (Core, crate::testing::TempDir) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    cfg.kernel_reads = reads.iter().map(|key| (*key).to_owned()).collect();
    (Core::open(cfg).unwrap(), dir)
}

fn seed_project(core: &Core, dir: &crate::testing::TempDir, name: &str) -> String {
    let path = dir.path().join(name);
    let project = fixtures::project(core, &path.to_string_lossy(), name, false);
    core.store.trust_project(&project.id, "test").unwrap();
    project.id
}

fn seed_thread(
    core: &Core,
    project_id: &str,
    dir: &crate::testing::TempDir,
    title: &str,
) -> String {
    let path = dir.path().to_string_lossy().to_string();
    fixtures::thread(
        core,
        fixtures::ThreadSeed::new(project_id, title, "codex", &path),
    )
    .id
}

fn attach_plan(
    core: &Core,
    thread_id: &str,
    title: &str,
    steps: &[(&str, bool)],
) -> SessionPlanState {
    let current = core.session_plan_original(thread_id).unwrap();
    let id = current.plan.map(|plan| plan.id).unwrap_or_default();
    core.update_session_plan(
        thread_id,
        &UpdateSessionPlan {
            expected_revision: current.revision,
            plan: Some(SessionPlan {
                id,
                title: title.to_owned(),
                markdown: format!("{title} details"),
                constraints: "Read only".into(),
                steps: steps
                    .iter()
                    .enumerate()
                    .map(|(index, (text, completed))| SessionPlanStep {
                        id: format!("s{}", index + 1),
                        title: (*text).to_owned(),
                        completed: *completed,
                        ..Default::default()
                    })
                    .collect(),
            }),
        },
    )
    .unwrap()
}

fn plan_fixture(core: &Core, dir: &crate::testing::TempDir) -> (String, String, SessionPlanState) {
    let project_id = seed_project(core, dir, "PlanKernel");
    let thread_id = seed_thread(core, &project_id, dir, "Chief");
    let state = attach_plan(
        core,
        &thread_id,
        "Exports",
        &[("Check dates", true), ("Send invoice", false)],
    );
    (project_id, thread_id, state)
}

fn installed(install: impl FnOnce(&mut RegistryBuilder)) -> Registry {
    let mut builder = RegistryBuilder::new();
    install(&mut builder);
    builder.build().unwrap()
}

struct ScriptedPlanHandler {
    calls: Arc<AtomicUsize>,
}

impl QueryHandler<PlanQuery> for ScriptedPlanHandler {
    fn read(&self, _call: Call<'_, PlanQuery>) -> Result<SessionPlanState> {
        match self.calls.fetch_add(1, Ordering::SeqCst) {
            0 => Err(CoreError::NotFound("session plan".into())),
            1 => Err(CoreError::FolderUntrusted),
            _ => Ok(SessionPlanState {
                revision: 99,
                plan: None,
            }),
        }
    }
}

struct FailingPlanHandler;

impl QueryHandler<PlanQuery> for FailingPlanHandler {
    fn read(&self, _call: Call<'_, PlanQuery>) -> Result<SessionPlanState> {
        Err(CoreError::Internal("injected plan failure".into()))
    }
}

#[test]
fn the_shipped_plan_registration_builds_and_reports_availability() {
    let mut builder = RegistryBuilder::new();
    register_kernel(&mut builder).unwrap();
    let registry = builder.build().unwrap();
    let plugins = registry.plugins();
    assert_eq!(plugins.len(), 1);
    let plugin = &plugins[0];
    assert_eq!(plugin.descriptor.id, "orbyn.thread.session-plan");
    assert_eq!(plugin.descriptor.provides, "thread.plan.read.v1");
    assert_eq!(plugin.descriptor.scope, ScopeKind::Thread);
    assert_eq!(plugin.descriptor.client_view, Some("thread.chief-plan.v1"));
    assert_eq!(plugin.availability.state, AvailabilityState::Eligible);
    assert_eq!(
        registry.read_availability::<PlanQuery>().state,
        AvailabilityState::Eligible
    );
}

#[test]
fn registered_selection_matches_the_original_and_is_observed() {
    let (core, dir) = open_with(&["thread.plan.read.v1"]);
    let (project_id, thread_id, saved) = plan_fixture(&core, &dir);
    assert_eq!(saved.revision, 1);
    let original = core.session_plan_original(&thread_id).unwrap();
    let actual = core.session_plan(&thread_id).unwrap();
    assert_eq!(actual, original);
    assert_eq!(actual.plan.as_ref().unwrap().title, "Exports");

    let observations = core.kernel.observations();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].plugin_id, "orbyn.thread.session-plan");
    assert_eq!(observations[0].plugin_version, "1.0.0");
    assert_eq!(observations[0].query_key, "thread.plan.read.v1");
    assert_eq!(observations[0].scope, ScopeKind::Thread);
    assert_eq!(observations[0].outcome, Outcome::Ok);
    assert_eq!(
        core.kernel.read_availability::<PlanQuery>().state,
        AvailabilityState::Ready
    );
    // The briefing read is registered in the same registry but was not activated by this call.
    assert_eq!(
        core.kernel.read_availability::<BriefingQuery>().state,
        AvailabilityState::Eligible
    );
    assert!(!project_id.is_empty());
}

#[test]
fn legacy_and_other_key_selection_keep_the_original_path() {
    for reads in [&[][..], &["crew.briefing.read.v1"][..]] {
        let (core, dir) = open_with(reads);
        let (_project_id, thread_id, _saved) = plan_fixture(&core, &dir);
        let expected = core.session_plan_original(&thread_id).unwrap();
        assert_eq!(core.session_plan(&thread_id).unwrap(), expected);
        assert!(core.kernel.observations().is_empty());
    }
}

#[test]
fn wildcard_selection_routes_the_plan_read() {
    let (core, dir) = open_with(&["*"]);
    let (_project_id, thread_id, _saved) = plan_fixture(&core, &dir);
    core.session_plan(&thread_id).unwrap();
    assert_eq!(core.kernel.observations().len(), 1);
    assert_eq!(core.kernel.observations()[0].outcome, Outcome::Ok);
}

#[test]
fn historical_state_is_preserved_and_the_read_returns_the_latest_revision() {
    let (core, dir) = open_with(&["thread.plan.read.v1"]);
    let (_project_id, thread_id, first) = plan_fixture(&core, &dir);
    let second = attach_plan(&core, &thread_id, "Exports v2", &[("Check dates", true)]);
    assert_eq!(first.revision, 1);
    assert_eq!(second.revision, 2);
    let actual = core.session_plan(&thread_id).unwrap();
    assert_eq!(actual, core.session_plan_original(&thread_id).unwrap());
    assert_eq!(actual.revision, 2);
    assert_eq!(actual.plan.as_ref().unwrap().title, "Exports v2");
    let history = core.session_plan_history(&thread_id).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].revision, 2);
    assert_eq!(history[1].revision, 1);
    assert_eq!(history[1].plan.as_ref().unwrap().title, "Exports");
    assert_eq!(core.kernel.observations().len(), 1);
}

#[test]
fn thread_switching_reads_each_threads_own_plan() {
    let (core, dir) = open_with(&["thread.plan.read.v1"]);
    let project_id = seed_project(&core, &dir, "PlanSwitch");
    let alpha = seed_thread(&core, &project_id, &dir, "Alpha chief");
    let beta = seed_thread(&core, &project_id, &dir, "Beta chief");
    attach_plan(&core, &alpha, "Alpha plan", &[("Alpha step", false)]);
    attach_plan(&core, &beta, "Beta plan", &[("Beta step", false)]);
    let first = core.session_plan(&alpha).unwrap();
    let second = core.session_plan(&beta).unwrap();
    let third = core.session_plan(&alpha).unwrap();
    assert_eq!(first.plan.as_ref().unwrap().title, "Alpha plan");
    assert_eq!(second.plan.as_ref().unwrap().title, "Beta plan");
    assert_eq!(third.plan.as_ref().unwrap().title, "Alpha plan");
    assert_eq!(core.kernel.observations().len(), 3);
}

#[test]
fn a_moved_thread_exposes_no_old_plan_after_the_move() {
    let (core, dir) = open_with(&["thread.plan.read.v1"]);
    let (_project_id, thread_id, _saved) = plan_fixture(&core, &dir);
    let other_project = seed_project(&core, &dir, "PlanOther");
    core.move_thread(&thread_id, Some(&other_project)).unwrap();
    // Moving closes the old binding with an empty tombstone revision under the new project;
    // neither path may expose the old plan, and both return the same latest state.
    let expected = core.session_plan_original(&thread_id).unwrap();
    let actual = core.session_plan(&thread_id).unwrap();
    assert_eq!(actual, expected);
    assert_eq!(actual.revision, 2);
    assert!(actual.plan.is_none());
    assert!(!format!("{actual:?}").contains("Exports"));
    let observations = core.kernel.observations();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].outcome, Outcome::Ok);
    // History returns only the new tombstone revision: the old project's revisions are not
    // returned, so the old plan cannot be stitched back through history either.
    let history = core.session_plan_history(&thread_id).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0], actual);
    assert!(!format!("{history:?}").contains("Exports"));
}

#[test]
fn a_missing_thread_and_a_malformed_id_keep_the_original_not_found_behaviour() {
    let (core, dir) = open_with(&["thread.plan.read.v1"]);
    let (_project_id, _thread_id, _saved) = plan_fixture(&core, &dir);
    assert!(matches!(
        core.session_plan("missing-thread-id"),
        Err(CoreError::NotFound(_))
    ));
    let observation = core.kernel.observations().pop().unwrap();
    assert_eq!(observation.outcome, Outcome::Refused);
    assert_eq!(observation.cause.as_deref(), Some("not_found"));
    // An id the scope validator rejects keeps the original path and its NotFound answer; the
    // earlier missing-thread refusal is the only observation recorded (observations() is a copy).
    assert!(matches!(core.session_plan(""), Err(CoreError::NotFound(_))));
    assert_eq!(core.kernel.observations().len(), 1);
}

#[test]
fn trust_revocation_does_not_change_the_plan_read() {
    // The original session-plan read has no project-trust gate; the registered path must preserve
    // that behaviour and introduce no new permission requirement.
    let (core, dir) = open_with(&["thread.plan.read.v1"]);
    let (project_id, thread_id, _saved) = plan_fixture(&core, &dir);
    let expected = core.session_plan(&thread_id).unwrap();
    core.store.untrust_project_for_test(&project_id);
    let actual = core.session_plan(&thread_id).unwrap();
    assert_eq!(actual, expected);
    assert_eq!(actual, core.session_plan_original(&thread_id).unwrap());
    assert_eq!(
        core.kernel.observations().last().unwrap().outcome,
        Outcome::Ok
    );
}

#[test]
fn an_empty_or_disposed_registry_falls_back_for_the_plan_read() {
    let (mut core, dir) = open_with(&["thread.plan.read.v1"]);
    let (_project_id, thread_id, _saved) = plan_fixture(&core, &dir);
    let original = core.session_plan_original(&thread_id).unwrap();
    core.kernel = Registry::empty();
    assert_eq!(core.session_plan(&thread_id).unwrap(), original);
    assert!(core.kernel.observations().is_empty());

    // Shutdown/disposal after a successful read: in-flight/disposed calls fall back to the
    // original (the kernel reports Unavailable before observing), so the read still works.
    let (core, dir) = open_with(&["thread.plan.read.v1"]);
    let (_project_id, thread_id, _saved) = plan_fixture(&core, &dir);
    let original = core.session_plan_original(&thread_id).unwrap();
    core.session_plan(&thread_id).unwrap();
    assert_eq!(core.kernel.observations().len(), 1);
    core.kernel.shutdown();
    assert_eq!(core.session_plan(&thread_id).unwrap(), original);
    assert_eq!(core.kernel.observations().len(), 1);
    assert_eq!(
        core.kernel.read_availability::<PlanQuery>().state,
        AvailabilityState::Stopped
    );
}

#[test]
fn refusals_never_fall_back_but_a_registered_result_is_used() {
    let (mut core, dir) = open_with(&["thread.plan.read.v1"]);
    let (_project_id, thread_id, saved) = plan_fixture(&core, &dir);
    let calls = Arc::new(AtomicUsize::new(0));
    let scripted = Arc::clone(&calls);
    core.kernel = installed(|builder| {
        builder
            .register_query::<PlanQuery>(PLAN_PLUGIN, move |_deps| {
                Ok(Box::new(ScriptedPlanHandler {
                    calls: Arc::clone(&scripted),
                }) as Box<dyn QueryHandler<PlanQuery>>)
            })
            .unwrap();
    });
    // The thread has a plan, so the original would succeed; these refusals must surface instead.
    assert!(matches!(
        core.session_plan(&thread_id),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        core.session_plan(&thread_id),
        Err(CoreError::FolderUntrusted)
    ));
    // A later real result is used rather than the original.
    let actual = core.session_plan(&thread_id).unwrap();
    assert_eq!(actual.revision, 99);
    assert_eq!(saved.revision, 1);
    let observations = core.kernel.observations();
    assert_eq!(observations.len(), 3);
    assert_eq!(observations[0].outcome, Outcome::Refused);
    assert_eq!(observations[0].cause.as_deref(), Some("not_found"));
    assert_eq!(observations[1].outcome, Outcome::Refused);
    assert_eq!(observations[1].cause.as_deref(), Some("untrusted"));
    assert_eq!(observations[2].outcome, Outcome::Ok);
}

#[test]
fn plan_and_briefing_reads_are_independently_disableable_and_failable() {
    let (mut core, dir) = open_with(&["*"]);
    let (project_id, thread_id, _saved) = plan_fixture(&core, &dir);
    let expected_plan = core.session_plan_original(&thread_id).unwrap();
    let expected_briefing = core.crew_return_briefing_original(&project_id).unwrap();

    // Plan disabled: plan falls back, briefing still runs registered.
    core.kernel = installed(|builder| {
        crate::crew::briefing::kernel::register_kernel(builder).unwrap();
        register_kernel(builder).unwrap();
        builder.disable("orbyn.thread.session-plan");
    });
    assert_eq!(core.session_plan(&thread_id).unwrap(), expected_plan);
    assert_eq!(
        core.crew_return_briefing(&project_id).unwrap().project_id,
        expected_briefing.project_id
    );
    let outcomes: Vec<_> = core
        .kernel
        .observations()
        .iter()
        .map(|o| o.outcome)
        .collect();
    assert_eq!(outcomes, vec![Outcome::Unavailable, Outcome::Ok]);

    // Briefing query disabled: briefing falls back, plan still runs registered.
    core.kernel = installed(|builder| {
        crate::crew::briefing::kernel::register_kernel(builder).unwrap();
        register_kernel(builder).unwrap();
        builder.disable("orbyn.crew.return-briefing");
    });
    assert_eq!(
        core.crew_return_briefing(&project_id).unwrap().project_id,
        expected_briefing.project_id
    );
    assert_eq!(core.session_plan(&thread_id).unwrap(), expected_plan);
    let outcomes: Vec<_> = core
        .kernel
        .observations()
        .iter()
        .map(|o| o.outcome)
        .collect();
    assert_eq!(outcomes, vec![Outcome::Unavailable, Outcome::Ok]);

    // A failing briefing factory falls back and is recorded as Failed; the independent plan read
    // stays available.
    core.kernel = installed(|builder| {
        builder
            .register_query::<crate::crew::briefing::kernel::BriefingQuery>(
                crate::crew::briefing::kernel::BRIEFING_PLUGIN,
                |_deps| Err("briefing factory failed".into()),
            )
            .unwrap();
        register_kernel(builder).unwrap();
    });
    assert_eq!(
        core.crew_return_briefing(&project_id).unwrap().project_id,
        expected_briefing.project_id
    );
    assert_eq!(core.session_plan(&thread_id).unwrap(), expected_plan);
    let outcomes: Vec<_> = core
        .kernel
        .observations()
        .iter()
        .map(|o| o.outcome)
        .collect();
    assert_eq!(outcomes, vec![Outcome::Failed, Outcome::Ok]);

    // A failing plan handler falls back and is recorded as Failed; briefing is unaffected.
    core.kernel = installed(|builder| {
        crate::crew::briefing::kernel::register_kernel(builder).unwrap();
        builder
            .register_query::<PlanQuery>(PLAN_PLUGIN, |_deps| {
                Ok(Box::new(FailingPlanHandler) as Box<dyn QueryHandler<PlanQuery>>)
            })
            .unwrap();
    });
    assert_eq!(core.session_plan(&thread_id).unwrap(), expected_plan);
    assert_eq!(
        core.crew_return_briefing(&project_id).unwrap().project_id,
        expected_briefing.project_id
    );
    let observations = core.kernel.observations();
    assert_eq!(observations.len(), 2);
    assert_eq!(observations[0].outcome, Outcome::Failed);
    assert_eq!(observations[0].cause.as_deref(), Some("internal"));
    assert_eq!(observations[1].outcome, Outcome::Ok);
}

#[test]
fn a_reader_for_another_thread_is_refused_as_an_internal_failure() {
    let (core, dir) = open_with(&["thread.plan.read.v1"]);
    let (_project_id, thread_id, _saved) = plan_fixture(&core, &dir);
    let reader = PlanReader::for_thread(core.store.clone(), thread_id.clone());
    let other = RequestScope::thread("another-thread").unwrap();
    let error = core
        .kernel
        .invoke::<PlanQuery>(&other, &reader, ())
        .unwrap_err();
    match error {
        KernelError::Failed { plugin, cause } => {
            assert_eq!(plugin, "orbyn.thread.session-plan");
            assert_eq!(cause, "internal");
        }
        other => panic!("expected an internal failure, got {other:?}"),
    }
    let observation = core.kernel.observations().pop().unwrap();
    assert_eq!(observation.outcome, Outcome::Failed);
    start_normal_read(&core, &thread_id);
}

fn start_normal_read(core: &Core, thread_id: &str) {
    let state = core.session_plan(thread_id).unwrap();
    assert_eq!(state.revision, 1);
}

#[test]
fn restart_recovers_a_fresh_registered_plan_read() {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    cfg.kernel_reads = vec!["thread.plan.read.v1".into()];
    let thread_id = {
        let core = Core::open(cfg.clone()).unwrap();
        let (_project_id, thread_id, _saved) = plan_fixture(&core, &dir);
        let actual = core.session_plan(&thread_id).unwrap();
        assert_eq!(actual, core.session_plan_original(&thread_id).unwrap());
        assert_eq!(core.kernel.observations().len(), 1);
        thread_id
    };
    let reopened = Core::open(cfg).unwrap();
    let actual = reopened.session_plan(&thread_id).unwrap();
    assert_eq!(actual, reopened.session_plan_original(&thread_id).unwrap());
    assert_eq!(actual.plan.as_ref().unwrap().title, "Exports");
    let observations = reopened.kernel.observations();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].outcome, Outcome::Ok);
    assert_eq!(
        reopened.kernel.read_availability::<PlanQuery>().state,
        AvailabilityState::Ready
    );
}

struct BlockingPlanHandler {
    entered: Arc<Mutex<mpsc::Sender<()>>>,
    release: Arc<Mutex<mpsc::Receiver<()>>>,
}

impl QueryHandler<PlanQuery> for BlockingPlanHandler {
    fn read(&self, _call: Call<'_, PlanQuery>) -> Result<SessionPlanState> {
        let _ = self
            .entered
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .send(());
        let _ = self
            .release
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .recv_timeout(Duration::from_secs(10));
        Ok(SessionPlanState {
            revision: 77,
            plan: None,
        })
    }
}

#[test]
fn a_call_cancelled_by_disposal_falls_back_and_is_observed_as_cancelled() {
    let (mut core, dir) = open_with(&["thread.plan.read.v1"]);
    let (_project_id, thread_id, _saved) = plan_fixture(&core, &dir);
    let expected = core.session_plan_original(&thread_id).unwrap();
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let entered = Arc::new(Mutex::new(entered_tx));
    let release = Arc::new(Mutex::new(release_rx));
    core.kernel = installed(|builder| {
        builder
            .register_query::<PlanQuery>(PLAN_PLUGIN, move |_deps| {
                Ok(Box::new(BlockingPlanHandler {
                    entered: Arc::clone(&entered),
                    release: Arc::clone(&release),
                }) as Box<dyn QueryHandler<PlanQuery>>)
            })
            .unwrap();
    });
    let core = Arc::new(core);
    let worker = {
        let core = Arc::clone(&core);
        let thread_id = thread_id.clone();
        thread::spawn(move || core.session_plan(&thread_id))
    };
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the registered handler started");
    core.kernel.shutdown();
    release_tx.send(()).unwrap();
    let actual = worker.join().unwrap().unwrap();
    // The cancelled registered result is discarded and the original serves the read.
    assert_eq!(actual, expected);
    let observations = core.kernel.observations();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].outcome, Outcome::Cancelled);
    assert_eq!(observations[0].cause, None);
}
