//! Autonomy by area (slice 4j): the circuit breaker's rule, its writes and its reads, on a real `Core` with fake
//! engines. Merge rows are written beside real tasks as the queue would write them; the two revert paths use real git in a temporary
//! repository. Nothing is pushed. What the merge gate does with an area's mode is in `autopilot_enforce`.

use std::sync::Arc;

use serde_json::json;

use super::autopilot_support::events;
use super::autopilot_watch::{NOW, Watched, history};
use super::harness::{Turn, World, bind, brief, key, world};
use super::review_support::commit_all;
use crate::crew::{Mode, ModeScope, Page, ReviewAnswer, WatchOutcome};
use crate::store::{AreaMode, MergeRecord};
use crate::testing::run_git;
use orbyn_contracts as wire;

pub(super) const DAY: i64 = 86_400;

fn not_found<T>(res: crate::error::Result<T>) {
    assert!(res.is_err_and(|e| e.code() == "not_found"));
}

/// The stored merge row of a task, as the fixture wrote it.
fn stored_merge(w: &World, task: &str) -> MergeRecord {
    w.core.store.crew_merge(task).unwrap().unwrap()
}

/// The merge among the tasks recorded at a time, found by the time its row records: the fixture dates every
/// merge apart, so its day names it and the test never counts fixture order.
fn merged_at(w: &World, tasks: &[String], at: i64) -> String {
    let mut found = tasks
        .iter()
        .filter(|task| stored_merge(w, task).merged_unix == at);
    let task = found
        .next()
        .unwrap_or_else(|| panic!("the merge recorded at {at}"));
    assert!(found.next().is_none(), "one merge recorded at {at}");
    task.clone()
}

/// The merges among the tasks whose row records a revert, in merge order: the seed reverts two of its merges.
fn reverted(w: &World, tasks: &[String]) -> Vec<String> {
    let mut reverted: Vec<String> = tasks
        .iter()
        .filter(|task| stored_merge(w, task).reverted_commit.is_some())
        .cloned()
        .collect();
    reverted.sort_by_key(|task| stored_merge(w, task).id);
    reverted
}

/// The task whose revert tripped the breaker, found by the demotion event it wrote: of the seed's two reverts
/// only the second trips it, so a test names that one rather than a fixture place.
fn tripped_merge(w: &World, tasks: &[String]) -> String {
    let mut tripped = tasks
        .iter()
        .filter(|task| !events(w, task, "area_demoted").is_empty());
    let task = tripped
        .next()
        .unwrap_or_else(|| panic!("the revert that tripped the breaker"));
    assert!(tripped.next().is_none(), "one revert trips it");
    task.clone()
}

/// Any merge of the project: the restore check reads the project the task names, never the merge itself.
fn a_merge(tasks: &[String]) -> String {
    tasks.first().cloned().expect("the fixture made merges")
}

/// The watched history's first merge still waiting for review: the fixture wrote every row as waiting, and the
/// person's answer names the merge it reverts, not its place in the history.
fn waiting_merge(h: &Watched) -> String {
    h.tasks
        .iter()
        .find(|task| stored_merge(&h.w, task).review_state == "waiting")
        .cloned()
        .expect("a merge waiting for review")
}

pub(super) struct Rig {
    pub(super) w: World,
    pub(super) project: String,
    next: usize,
}

pub(super) async fn rig() -> Rig {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    Rig {
        w,
        project,
        next: 0,
    }
}

fn record_of(w: &World, task: &str, areas: &[&str], at: i64, n: usize) -> MergeRecord {
    MergeRecord {
        id: 0,
        task_id: task.to_owned(),
        crew_id: w.task(task).crew_id,
        repo: w.repo.to_string_lossy().into_owned(),
        branch: "fake-main".into(),
        before_commit: format!("{:040x}", n * 2),
        merge_commit: format!("{:040x}", n * 2 + 1),
        candidate: format!("{:040x}", n * 2 + 1),
        risk: "medium".into(),
        reasons: json!(["ordinary feature work"]),
        areas: areas.iter().map(|a| (*a).to_owned()).collect(),
        engine: "alpha".into(),
        mode: "full".into(),
        files: 1,
        lines: 1,
        proof: json!({}),
        not_verified: json!([]),
        merged_unix: at,
        due_unix: None,
        review_state: "waiting".into(),
        comment: None,
        watch: "unknown".into(),
        reverted_commit: None,
        reverted_reason: None,
        needs_person: None,
    }
}

impl Rig {
    /// A merge of the project's lead, in `areas`, made at `at`; returns its task.
    pub(super) async fn merge(&mut self, areas: &[&str], at: i64) -> String {
        self.next += 1;
        let n = self.next;
        let (answer, error) = self
            .w
            .start(
                brief(json!({ "files": [{ "path": format!("src/t{n}/**"), "mode": "write" }], "outcome": format!("Task {n}.") })),
                key(),
            )
            .await;
        assert!(!error, "{answer}");
        let task = answer["task"].as_str().unwrap().to_owned();
        self.w
            .core
            .store
            .add_crew_merge(&record_of(&self.w, &task, areas, at, n))
            .unwrap();
        task
    }

    /// A merge as `record_merge` records it: the row, then the breaker's look at its areas. Returns its task.
    pub(super) async fn merge_recorded(&mut self, areas: &[&str], at: i64) -> String {
        let task = self.merge(areas, at).await;
        let stored = self.w.core.store.crew_merge(&task).unwrap().unwrap();
        self.w.core.area_breaker_after_merge(&stored, at).unwrap();
        task
    }

    /// A merge of the project's lead whose proof names the review lanes that read it, as `record_merge` writes them:
    /// `(lane, engine, role)`.
    pub(super) async fn merge_with_proof(
        &mut self,
        areas: &[&str],
        at: i64,
        reviewers: &[(&str, &str, &str)],
    ) -> String {
        self.next += 1;
        let n = self.next;
        let (answer, error) = self
            .w
            .start(
                brief(json!({ "files": [{ "path": format!("src/p{n}/**"), "mode": "write" }], "outcome": format!("Task {n}.") })),
                key(),
            )
            .await;
        assert!(!error, "{answer}");
        let task = answer["task"].as_str().unwrap().to_owned();
        let mut record = record_of(&self.w, &task, areas, at, n);
        record.proof = json!({
            "reviewers": reviewers
                .iter()
                .map(|(lane, engine, role)| json!({ "lane": lane, "round": 1, "engine": engine, "state": "passed", "role": role }))
                .collect::<Vec<_>>(),
        });
        self.w.core.store.add_crew_merge(&record).unwrap();
        task
    }

    /// The merge is reverted at `at`, as `revert_merge` records it: the row first, then the breaker. Returns the revert commit.
    pub(super) fn revert(&self, task: &str, at: i64) -> String {
        let commit = format!(
            "{:040x}",
            0xfeed_0000_u64 + self.w.core.store.crew_merge(task).unwrap().unwrap().id as u64
        );
        self.w.core.store.set_merge_reverted(task, &commit).unwrap();
        let record = self.w.core.store.crew_merge(task).unwrap().unwrap();
        self.w
            .core
            .area_breaker_after_revert(&record, &commit, at)
            .unwrap();
        commit
    }

    pub(super) fn mode(&self, area: &str) -> Option<AreaMode> {
        self.w.core.store.area_mode(&self.project, area).unwrap()
    }

    pub(super) fn kinds(&self, area: &str) -> Vec<String> {
        let mut kinds: Vec<String> = self
            .w
            .core
            .store
            .area_events(&self.project, area, 50)
            .unwrap()
            .into_iter()
            .map(|e| e.kind)
            .collect();
        kinds.reverse();
        kinds
    }

    pub(super) fn view(&self, at: i64) -> wire::AutopilotAreas {
        self.w
            .core
            .autopilot_areas(&self.project, Page::new(Some(200), None).unwrap(), at)
            .unwrap()
    }

    pub(super) fn row(&self, area: &str, at: i64) -> wire::AutopilotAreaRow {
        self.view(at)
            .rows
            .into_iter()
            .find(|r| r.area == area)
            .unwrap_or_else(|| panic!("no row for {area}"))
    }

    /// Five merges in `src/a` a day apart before `NOW` after promoting it, the oldest reverted at `NOW`: the revert trips the breaker.
    pub(super) async fn tripped(&mut self) -> (Vec<String>, String) {
        self.tripped_in("src/a").await
    }

    /// `tripped`, in `area`: promotes `area` first, merges 5 times, and reverts the oldest at `NOW`.
    pub(super) async fn tripped_in(&mut self, area: &str) -> (Vec<String>, String) {
        crate::crew::fixtures::promote_area(&self.w.core, &self.project, area, NOW - 10 * DAY);
        let mut tasks = Vec::new();
        for age in [5, 4, 3, 2, 1] {
            tasks.push(self.merge(&[area], NOW - age * DAY).await);
        }
        let commit = self.revert(&merged_at(&self.w, &tasks, NOW - 5 * DAY), NOW);
        (tasks, commit)
    }
}

#[tokio::test]
async fn unpromoted_area_starts_on_earning_and_promoted_area_trips_on_one_revert() {
    // src/b has 4 merges and 2 reverts without promotion: it stays Earning (no mode row, no demotion).
    let mut four = rig().await;
    let tasks = [
        four.merge(&["src/b"], NOW - 4 * DAY).await,
        four.merge(&["src/b"], NOW - 3 * DAY).await,
        four.merge(&["src/b"], NOW - 2 * DAY).await,
        four.merge(&["src/b"], NOW - DAY).await,
    ];
    four.revert(&merged_at(&four.w, &tasks, NOW - 4 * DAY), NOW);
    four.revert(&merged_at(&four.w, &tasks, NOW - 3 * DAY), NOW);
    assert!(
        four.mode("src/b").is_none(),
        "unpromoted area has no mode row"
    );
    assert!(four.kinds("src/b").is_empty());
    let row = four.row("src/b", NOW);
    assert_eq!(row.state, wire::AutopilotAreaState::Earning);
    assert_eq!(row.now, wire::AutopilotMode::On);
    assert_eq!(
        (row.record.merges, row.record.reverts, row.record.escapes),
        (4, 2, Some(0))
    );
    assert_eq!(
        row.promotion,
        Some(wire::AutopilotAreaPromotion {
            clean_merges: 2,
            merges_needed: 10,
            window_days: 30,
            total_merges: 4,
        })
    );
    assert!(
        row.line
            .starts_with("Earning Full: 2 of 10 clean merges in 30 days"),
        "{}",
        row.line
    );

    // src/a is promoted, then 5 merges and 1 revert at NOW demotes it.
    let mut five = four;
    let (tasks, commit) = five.tripped().await;
    let mode = five.mode("src/a").expect("the area is lowered");
    assert_eq!(mode.state, "demoted");
    assert_eq!(
        (mode.tripped_at, mode.recovery_since),
        (Some(NOW), Some(NOW))
    );
    assert_eq!(mode.trip_reason.as_ref().unwrap()["reverts"], 1);
    let trail = five
        .w
        .core
        .store
        .area_events(&five.project, "src/a", 10)
        .unwrap();
    let event = trail
        .iter()
        .find(|e| e.kind == "demoted")
        .expect("the demoted event");
    assert_eq!(
        (
            event.kind.as_str(),
            event.decided_by.as_str(),
            event.cause.as_str()
        ),
        ("demoted", "breaker", commit.as_str())
    );
    assert_eq!(
        (event.from_mode.as_deref(), event.to_mode.as_deref()),
        (Some("full"), Some("on"))
    );
    assert_eq!(
        event.record,
        json!({ "merges": 5, "reverts": 1, "escapes": 0, "requested_changes": 0, "window_days": 30 })
    );
    // Flow shows it on the task whose revert tripped it.
    let reverts = reverted(&five.w, &tasks);
    assert_eq!(reverts.len(), 1);
    let tripper = tripped_merge(&five.w, &reverts);
    assert_eq!(events(&five.w, &tripper, "area_demoted").len(), 1);
    let crew = five.w.task(&tripper).crew_id;
    assert_eq!(
        five.w.core.crew_autopilot_mode(&five.project, &crew),
        Mode::Full
    );
    let view = five.view(NOW);
    assert!(view.enforced);
    assert_eq!(view.ceiling, wire::AutopilotMode::Full);
    let row = five.row("src/a", NOW);
    assert_eq!(row.state, wire::AutopilotAreaState::Demoted);
    assert_eq!(row.now, wire::AutopilotMode::On);
    assert_eq!(row.since, Some(NOW));
    assert_eq!(row.record.escapes, Some(0));
    assert_eq!(row.recovery.as_ref().unwrap().merges_needed, 10);
}

#[tokio::test]
async fn a_ceiling_of_on_or_off_never_trips_and_the_record_is_still_shown() {
    for ceiling in [Mode::On, Mode::Off] {
        let mut r = rig().await;
        r.w.core
            .set_crew_autopilot_mode(&ModeScope::Repo(r.project.clone()), ceiling)
            .unwrap();
        for age in [5, 4, 3, 2, 1] {
            r.merge(&["src/a"], NOW - age * DAY).await;
        }
        let first = r.merge(&["src/a"], NOW - 6 * DAY).await;
        r.revert(&first, NOW);
        assert!(r.mode("src/a").is_none(), "{ceiling:?} is never changed");
        assert!(r.kinds("src/a").is_empty());
        let row = r.row("src/a", NOW);
        assert_eq!(row.state, wire::AutopilotAreaState::CeilingLower);
        assert_eq!((row.record.merges, row.record.reverts), (6, 1));
        assert_eq!(
            row.now.to_owned(),
            if ceiling == Mode::On {
                wire::AutopilotMode::On
            } else {
                wire::AutopilotMode::Off
            }
        );
    }
}

#[tokio::test]
async fn the_way_back_needs_10_clean_merges_and_a_new_revert_starts_it_again() {
    let mut r = rig().await;
    let (tasks, _) = r.tripped().await;
    let any = a_merge(&tasks);
    // 9 merges since: not enough clean merges.
    let mut since = Vec::new();
    for d in 1..=9 {
        since.push(r.merge(&["src/a"], NOW + d * DAY).await);
    }
    r.w.core.area_restore_check(&any, NOW + 10 * DAY).unwrap();
    assert_eq!(r.mode("src/a").unwrap().state, "demoted", "9 merges since");
    // 10th clean merge within 30 days meets criteria; read never writes, restore check restores.
    since.push(r.merge(&["src/a"], NOW + 10 * DAY).await);
    let row = r.row("src/a", NOW + 10 * DAY);
    assert_eq!(row.state, wire::AutopilotAreaState::CriteriaMet);
    assert_eq!(row.line, "Criteria met; returns at the next merge.");
    assert_eq!(
        r.mode("src/a").unwrap().state,
        "demoted",
        "a read never writes"
    );
    r.w.core.area_restore_check(&any, NOW + 10 * DAY).unwrap();
    let back = r.mode("src/a").unwrap();
    assert_eq!(
        (back.state.as_str(), back.recovery_since, back.tripped_at),
        ("follows", None, None)
    );
    assert_eq!(r.kinds("src/a"), ["promoted", "demoted", "restored"]);
    let trail = r.w.core.store.area_events(&r.project, "src/a", 10).unwrap();
    let restored = trail
        .iter()
        .find(|event| event.kind == "restored")
        .expect("the restore event");
    assert_eq!(restored.cause, format!("restore:{NOW}"));
    r.w.core.area_restore_check(&any, NOW + 15 * DAY).unwrap();
    assert_eq!(
        r.kinds("src/a"),
        ["promoted", "demoted", "restored"],
        "it returns once"
    );

    // A revert while lowered starts the clock again, in a second area of the same world so its counts start fresh.
    let (tasks, _) = r.tripped_in("src/b").await;
    let any = a_merge(&tasks);
    let mut since = Vec::new();
    for d in 1..=5 {
        since.push(r.merge(&["src/b"], NOW + d * DAY).await);
    }
    // The merge five days on carries the revert while the area is lowered.
    r.revert(&merged_at(&r.w, &since, NOW + 5 * DAY), NOW + 6 * DAY);
    assert_eq!(r.kinds("src/b"), ["promoted", "demoted", "recovery_reset"]);
    assert_eq!(r.mode("src/b").unwrap().recovery_since, Some(NOW + 6 * DAY));
    for d in 7..=15 {
        r.merge(&["src/b"], NOW + d * DAY).await;
    }
    r.w.core.area_restore_check(&any, NOW + 15 * DAY).unwrap();
    assert_eq!(
        r.mode("src/b").unwrap().state,
        "demoted",
        "9 clean merges since reset is not 10"
    );
    r.merge(&["src/b"], NOW + 16 * DAY).await;
    r.w.core.area_restore_check(&any, NOW + 16 * DAY).unwrap();
    assert_eq!(r.mode("src/b").unwrap().state, "follows");
    assert_eq!(
        r.kinds("src/b"),
        ["promoted", "demoted", "recovery_reset", "restored"]
    );
}

#[tokio::test]
async fn the_same_revert_twice_records_one_event() {
    let mut r = rig().await;
    let (tasks, commit) = r.tripped().await;
    let tripper = tripped_merge(&r.w, &tasks);
    let again = r.w.core.store.crew_merge(&tripper).unwrap().unwrap();
    let before = r.mode("src/a").unwrap();
    r.w.core
        .area_breaker_after_revert(&again, &commit, NOW + 100)
        .unwrap();
    assert_eq!(r.kinds("src/a"), ["promoted", "demoted"]);
    assert_eq!(r.mode("src/a").unwrap(), before, "nothing moved");
    assert_eq!(events(&r.w, &tripper, "area_demoted").len(), 1);
    // A reset is recorded once too.
    let later = r.merge(&["src/a"], NOW + DAY).await;
    let reset = r.revert(&later, NOW + 2 * DAY);
    let record = r.w.core.store.crew_merge(&later).unwrap().unwrap();
    r.w.core
        .area_breaker_after_revert(&record, &reset, NOW + 3 * DAY)
        .unwrap();
    assert_eq!(r.kinds("src/a"), ["promoted", "demoted", "recovery_reset"]);
    assert_eq!(r.mode("src/a").unwrap().recovery_since, Some(NOW + 2 * DAY));
}

#[tokio::test]
async fn the_window_keeps_29_and_30_days_and_drops_31() {
    let mut r = rig().await;
    for age in [29, 30, 30, 30, 31] {
        r.merge(&["src/a"], NOW - age * DAY).await;
    }
    for age in [29, 29, 30, 30, 30] {
        r.merge(&["src/b"], NOW - age * DAY).await;
    }
    let a = r.row("src/a", NOW);
    assert_eq!(a.state, wire::AutopilotAreaState::Earning);
    assert_eq!(a.record.merges, 4, "the 31-day-old merge is out");
    let b = r.row("src/b", NOW);
    assert_eq!(b.state, wire::AutopilotAreaState::Earning);
    assert_eq!(b.record.merges, 5, "30 days is still in");
    assert_eq!(
        r.row("src/b", NOW + 1).record.merges,
        2,
        "a second later the 30-day-old merges are out"
    );
}

#[tokio::test]
async fn areas_are_counted_per_project_and_by_repository() {
    let mut a = rig().await;
    // A second project with its own lead and the same area name.
    let other = a.w.core.new_project("other", false, None).await.unwrap();
    a.w.core.store.trust_project(&other.id, "test").unwrap();
    let repo = std::path::PathBuf::from(&other.path);
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/base.txt"), "base\n").unwrap();
    run_git(&repo, &["add", "."]);
    commit_all(&repo, "base");
    let lead =
        a.w.core
            .create_thread(wire::CreateThread {
                project_id: Some(other.id.clone()),
                engine: "alpha".into(),
                model: None,
                title: Some("lead two".into()),
                worktree: None,
                skill_profile: None,
                base_branch: None,
                effort: None,
                options: Default::default(),
                branch_name_seed: None,
            })
            .await
            .unwrap();
    let token = bind(&a.w.core, &lead.id, "run-lead-two");
    let mut theirs = Vec::new();
    for n in 1..=5 {
        let (answer, error) = a
            .w
            .call(
                &token,
                "crew_start",
                json!({ "brief": brief(json!({ "files": [{ "path": format!("src/u{n}/**"), "mode": "write" }], "outcome": format!("Other {n}.") })), "answer_key": key() }),
            )
            .await;
        assert!(!error, "{answer}");
        let task = answer["task"].as_str().unwrap().to_owned();
        a.w.core
            .store
            .add_crew_merge(&record_of(
                &a.w,
                &task,
                &["src/a"],
                NOW - n * DAY,
                100 + usize::try_from(n).unwrap(),
            ))
            .unwrap();
        theirs.push(task);
    }
    let (_, _) = a.tripped().await;
    assert_eq!(a.mode("src/a").unwrap().state, "demoted");
    assert!(
        a.w.core
            .store
            .area_mode(&other.id, "src/a")
            .unwrap()
            .is_none(),
        "the other project is untouched"
    );
    let page = Page::new(Some(200), None).unwrap();
    let there = a.w.core.autopilot_areas(&other.id, page, NOW).unwrap();
    assert_eq!(there.rows.len(), 1, "the other project made one area");
    let row = there
        .rows
        .iter()
        .find(|row| row.area == "src/a")
        .expect("the other project's area row");
    assert_eq!(row.state, wire::AutopilotAreaState::Earning);
    assert_eq!((row.record.merges, row.record.reverts), (5, 0));
    // The trust record reads one repository, or the whole device when none is named.
    let count = |trust: &wire::AutopilotTrust| {
        let area = trust.areas.iter().find(|r| r.name == "src/a").unwrap();
        (area.rate.merges, area.rate.reverts)
    };
    assert!(
        a.w.core
            .autopilot_trust(NOW, Some(&a.project))
            .map(|t| t.autonomy_by_area)
            .unwrap()
    );
    assert_eq!(
        count(&a.w.core.autopilot_trust(NOW, Some(&a.project)).unwrap()),
        (5, 1)
    );
    assert_eq!(
        count(&a.w.core.autopilot_trust(NOW, Some(&other.id)).unwrap()),
        (5, 0)
    );
    assert_eq!(
        count(&a.w.core.autopilot_trust(NOW, None).unwrap()),
        (10, 1)
    );
    not_found(a.w.core.autopilot_trust(NOW, Some("no-such-project")));
    // A revert in the other project counts there.
    let revert = |task: &str, at: i64| {
        let commit = format!("{:040x}", 0xbeef_u64);
        a.w.core.store.set_merge_reverted(task, &commit).unwrap();
        let record = a.w.core.store.crew_merge(task).unwrap().unwrap();
        a.w.core
            .area_breaker_after_revert(&record, &commit, at)
            .unwrap();
    };
    // A revert of the other project's newest merge counts there.
    revert(&merged_at(&a.w, &theirs, NOW - DAY), NOW);
    assert!(
        a.w.core
            .store
            .area_mode(&other.id, "src/a")
            .unwrap()
            .is_none(),
        "one revert there"
    );
}

#[tokio::test]
async fn the_trust_record_gives_revert_numbers_for_each_reviewer() {
    let mut r = rig().await;
    // Two lanes read one merge: alpha and beta each reviewed it once.
    let both = r
        .merge_with_proof(
            &["src/r"],
            NOW - 3 * DAY,
            &[("logic", "alpha", "review"), ("security", "beta", "review")],
        )
        .await;
    // One engine on two lanes of the same merge is one reviewer, counted once for it.
    r.merge_with_proof(
        &["src/q"],
        NOW - 2 * DAY,
        &[("logic", "alpha", "review"), ("checks", "alpha", "review")],
    )
    .await;
    // A lane that checks one finding is not review work, so it makes nobody a reviewer.
    r.merge_with_proof(
        &["src/s"],
        NOW - DAY,
        &[("check", "gamma", "finding_check")],
    )
    .await;
    // A merge with no proof names no reviewer.
    r.merge(&["src/t"], NOW).await;
    // One of the two merges alpha read was reverted.
    r.w.core
        .store
        .set_merge_reverted(&both, &format!("{:040x}", 0xfeed_u64))
        .unwrap();
    let named = |trust: &wire::AutopilotTrust| {
        trust
            .reviewers
            .iter()
            .map(|row| (row.name.clone(), row.rate.merges, row.rate.reverts))
            .collect::<Vec<_>>()
    };
    let trust = r.w.core.autopilot_trust(NOW, Some(&r.project)).unwrap();
    assert_eq!(
        named(&trust),
        vec![("alpha".to_owned(), 2, 1), ("beta".to_owned(), 1, 1),],
        "most reviewed first, and only a review lane makes a reviewer"
    );
    // The numbers carry their sample: two merges is below the minimum the risk score reads from.
    assert!(!trust.reviewers[0].rate.counts);
    assert_eq!(trust.reviewers[0].rate.revert_permille, 500);
    // The whole device counts the same merges when no repository is named.
    assert_eq!(
        named(&r.w.core.autopilot_trust(NOW, None).unwrap()),
        named(&trust)
    );
}

#[tokio::test]
async fn the_trust_record_tracks_rework_rates_and_reviewer_precision() {
    let mut r = rig().await;
    let subject = r
        .merge_with_proof(&["src/r"], NOW - 3 * DAY, &[("security", "beta", "review")])
        .await;
    r.w.core
        .store
        .set_merge_review(&subject, "commented", Some("Please tighten the check."))
        .unwrap();
    let clean = r
        .merge_with_proof(&["src/r"], NOW - 2 * DAY, &[("security", "beta", "review")])
        .await;
    let _ = clean;

    let trust = r.w.core.autopilot_trust(NOW, Some(&r.project)).unwrap();
    let area = trust.areas.iter().find(|row| row.name == "src/r").unwrap();
    assert_eq!(area.rate.merges, 2);
    assert_eq!(area.reworked, 1);
    assert_eq!(area.rework_permille, 500);
    assert!(!area.rate.counts, "below min_sample 10");

    // Add a review run with 10 checked findings (7 confirmed, 3 unconfirmed) on `subject` so precision crosses `min_sample`.
    let subject_row = r.w.core.store.crew_task(&subject).unwrap().unwrap();
    let run_id = wire::CrewId::new("run-rev-prec".to_owned()).unwrap();
    let stamper = crate::crew::Stamper {
        crew_id: wire::CrewId::new(subject_row.crew_id.clone()).unwrap(),
        engine: wire::CrewToken::new("beta".to_owned()).unwrap(),
        member: wire::CrewMember::new("rev-beta".to_owned()).unwrap(),
        now: wire::CrewTimestamp::new("2026-11-01T00:01:00Z").unwrap(),
    };
    let review_brief = stamper
        .brief(&brief(
            json!({ "outcome": "Review findings for precision check." }),
        ))
        .unwrap();
    let review_key = stamper.answer_key(&key(), &review_brief.id).unwrap();
    let review_task =
        r.w.core
            .store
            .create_crew_task(&review_brief, &review_key, run_id.as_str())
            .unwrap()
            .id;
    let commit = wire::CrewCommit::new("a".repeat(40)).unwrap();
    r.w.core
        .store
        .add_crew_review(&crate::store::CrewReview {
            task_id: review_task.clone(),
            subject_id: subject.clone(),
            lane: "security".to_owned(),
            role: "review".to_owned(),
            round: 1,
            commit: commit.as_str().to_owned(),
            check_of: None,
        })
        .unwrap();
    let lane = wire::CrewToken::new("security".to_owned()).unwrap();
    for i in 0..10u32 {
        let f = stamper
            .finding(
                &json!({
                    "severity": "medium",
                    "path": "src/r/mod.rs",
                    "line": i + 1,
                    "claim": format!("Issue {i}"),
                    "evidence": "Read file",
                }),
                &run_id,
                &lane,
                commit.as_str(),
            )
            .unwrap();
        r.w.core
            .store
            .add_crew_finding(&review_task, &f, &format!("fp-{i}"), 20)
            .unwrap();
        let mut gate = wire::Gate {
            v: 0,
            id: wire::CrewHash::new(format!("sha256:{}", "0".repeat(64))).unwrap(),
            crew_id: wire::CrewId::new(subject_row.crew_id.clone()).unwrap(),
            author: wire::CrewAuthor {
                role: wire::CrewRole::Core,
                engine: wire::CrewToken::new("orbyn-core".to_owned()).unwrap(),
                member: None,
            },
            created_at: wire::CrewTimestamp::new("2026-11-01T00:02:00Z").unwrap(),
            run_id: wire::CrewId::new(subject_row.run_id.clone()).unwrap(),
            stage: wire::GateStage::FindingCheck,
            subject: f.id.clone(),
            decision: if i < 7 {
                wire::GateDecision::Confirmed
            } else {
                wire::GateDecision::Unconfirmed
            },
            decided_by: wire::GateDecider::Code,
            evidence: vec![wire::CrewHash::new(format!("sha256:{:064x}", i + 10)).unwrap()],
            reason: wire::CrewShortText::new("checked").unwrap(),
            lane: None,
        };
        gate.id = wire::CrewObject::Gate(gate.clone()).computed_id().unwrap();
        r.w.core
            .store
            .add_finding_gate_once(&subject, &gate)
            .unwrap();
    }

    let trust = r.w.core.autopilot_trust(NOW, Some(&r.project)).unwrap();
    assert_eq!(trust.reviewer_precision.len(), 1);
    let row = &trust.reviewer_precision[0];
    assert_eq!(row.name, "security · beta");
    assert_eq!(row.findings, 10);
    assert_eq!(row.confirmed, 7);
    assert_eq!(row.unconfirmed, 3);
    assert_eq!(row.precision_permille, 700);
    assert!(row.counts);
}

#[tokio::test]
async fn the_trust_record_requires_ten_solo_merges_and_scans_real_local_non_crew_merges() {
    let mut r = rig().await;
    for i in 0..10 {
        r.merge(&["src/a"], NOW - (i + 1) * 3600).await;
    }

    // At 0 recorded solo merges: not ready, no invented baseline rows.
    let empty = r.w.core.autopilot_trust(NOW, Some(&r.project)).unwrap();
    let baseline = empty
        .solo_baseline
        .expect("solo baseline status is always served");
    assert_eq!(baseline.recorded_merges, 0);
    assert_eq!(baseline.min_sample, 10);
    assert!(!baseline.ready);
    assert!(baseline.rows.is_empty());

    // Record 9 solo merges: still below 10 -> not ready.
    for i in 0..9u8 {
        r.w.core
            .store
            .record_solo_merge(&crate::store::NewSoloMerge {
                project_id: r.project.clone(),
                commit_id: format!("{:040x}", 0xaa00_u64 + u64::from(i)),
                thread_id: None,
                engine: Some("claude".to_owned()),
                areas: vec!["src/a".to_owned()],
                reverted: i == 0,
                reworked: i < 2,
                duration_secs: Some(1200),
                tokens: Some(45_000),
                source: "recorded".to_owned(),
                merged_unix: NOW - i64::from(i + 1) * 3600,
            })
            .unwrap();
    }
    let nine = r.w.core.autopilot_trust(NOW, Some(&r.project)).unwrap();
    let b9 = nine.solo_baseline.unwrap();
    assert_eq!(b9.recorded_merges, 9);
    assert!(!b9.ready);
    assert!(b9.rows.is_empty());

    // 10th solo merge unlocks the baseline comparison.
    r.w.core
        .store
        .record_solo_merge(&crate::store::NewSoloMerge {
            project_id: r.project.clone(),
            commit_id: format!("{:040x}", 0xaa09_u64),
            thread_id: None,
            engine: Some("claude".to_owned()),
            areas: vec!["src/a".to_owned()],
            reverted: false,
            reworked: false,
            duration_secs: Some(1800),
            tokens: Some(55_000),
            source: "recorded".to_owned(),
            merged_unix: NOW - 36_000,
        })
        .unwrap();
    let ten = r.w.core.autopilot_trust(NOW, Some(&r.project)).unwrap();
    let b10 = ten.solo_baseline.unwrap();
    assert_eq!(b10.recorded_merges, 10);
    assert!(b10.ready);
    assert_eq!(b10.solo_total.merges, 10);
    assert_eq!(b10.solo_total.reverts, 1);
    assert_eq!(b10.solo_total.reworked, 2);
    assert_eq!(b10.rows.len(), 1);
    assert_eq!(b10.rows[0].task_class, "src/a");
    assert_eq!(b10.rows[0].crew.merges, 10);
    assert_eq!(b10.rows[0].solo.merges, 10);
    assert!(b10.rows[0].summary.starts_with("Crew: "));

    // Real git scan: create a non-crew `--no-ff` merge on `main` and a revert of it; verify scan records it
    // and excludes commits authored by `crew@orbyn.invalid`.
    let repo = &r.w.repo;
    std::fs::create_dir_all(repo.join("docs/guide")).unwrap();
    run_git(repo, &["checkout", "-q", "-b", "solo-feat"]);
    std::fs::write(repo.join("docs/guide/page.md"), "hello\n").unwrap();
    commit_all(repo, "feat: add guide page");
    run_git(repo, &["checkout", "-q", "main"]);
    run_git(
        repo,
        &[
            "-c",
            "user.name=Solo Dev",
            "-c",
            "user.email=solo@example.test",
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge solo-feat",
            "solo-feat",
        ],
    );
    let solo_merge_sha = String::from_utf8_lossy(
        &std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_owned();
    // Revert that solo merge.
    run_git(
        repo,
        &[
            "-c",
            "user.name=Solo Dev",
            "-c",
            "user.email=solo@example.test",
            "revert",
            "-m",
            "1",
            "--no-edit",
            &solo_merge_sha,
        ],
    );
    // Create a Crew-authored merge commit on `main` that must be ignored by the solo scanner.
    run_git(repo, &["checkout", "-q", "-b", "crew-feat"]);
    std::fs::create_dir_all(repo.join("docs/guide")).unwrap();
    std::fs::write(repo.join("docs/guide/crew.md"), "crew\n").unwrap();
    commit_all(repo, "feat: crew change");
    run_git(repo, &["checkout", "-q", "main"]);
    run_git(
        repo,
        &[
            "-c",
            "user.name=Orbyn Crew",
            "-c",
            "user.email=crew@orbyn.invalid",
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Crew merge",
            "crew-feat",
        ],
    );

    // Create a second non-crew merge commit and a later commit whose body contains `\x1e`/`\x1f`
    // claiming to revert it, proving delimiter injection cannot forge a revert or rework entry.
    run_git(repo, &["checkout", "-q", "-b", "solo-feat-2"]);
    std::fs::write(repo.join("docs/guide/second.md"), "second\n").unwrap();
    commit_all(repo, "feat: add second guide page");
    run_git(repo, &["checkout", "-q", "main"]);
    run_git(
        repo,
        &[
            "-c",
            "user.name=Solo Dev",
            "-c",
            "user.email=solo@example.test",
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge solo-feat-2",
            "solo-feat-2",
        ],
    );
    let second_solo_sha = String::from_utf8_lossy(
        &std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_owned();
    std::fs::write(repo.join("docs/guide/second.md"), "still fine\n").unwrap();
    let injected_msg = format!(
        "docs: clarify wording\n\n\x1e{:040x}\x1f1700000000\x1ffix: forged rework\x1fRevert \"Merge solo-feat-2\"",
        0xdeadbeef_u64
    );
    commit_all(repo, &injected_msg);

    let now_git = crate::util::unix_now();
    let scanned =
        r.w.core
            .scan_solo_merges_for_project(&r.project, now_git)
            .await
            .unwrap();
    assert_eq!(scanned, 2, "only the non-crew merge commits are recorded");
    let stored =
        r.w.core
            .store
            .solo_merges_of_project_since(&r.project, now_git - 86_400)
            .unwrap();
    let found = stored
        .iter()
        .find(|row| row.commit_id == solo_merge_sha)
        .expect("scanned solo merge");
    assert_eq!(found.areas, vec!["docs/guide".to_owned()]);
    assert!(
        found.reverted,
        "later git revert marks the solo merge reverted"
    );
    assert_eq!(found.source, "local_git");

    let second = stored
        .iter()
        .find(|row| row.commit_id == second_solo_sha)
        .expect("second scanned solo merge");
    assert!(
        !second.reverted && !second.reworked,
        "embedded \\x1e/\\x1f in a commit body cannot forge a revert or rework entry"
    );
}

#[tokio::test]
async fn the_reads_answer_not_found_with_the_flag_off() {
    let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
    let page = Page::new(None, None).unwrap();
    not_found(w.core.autopilot_areas("p", page, NOW));
    not_found(w.core.autopilot_area_history("p", "src/a"));
    not_found(w.core.autopilot_thresholds());
}

#[tokio::test]
async fn the_thresholds_are_served_as_proposed() {
    let r = rig().await;
    let t = r.w.core.autopilot_thresholds().unwrap();
    assert_eq!(
        (
            t.window_days,
            t.min_merges,
            t.trip_reverts,
            t.recovery_days,
            t.recovery_merges,
            t.promote_window_days,
            t.promote_merges,
            t.proposed
        ),
        (30, 10, 1, 30, 10, 30, 10, true)
    );
    let hist = |p, a| r.w.core.autopilot_area_history(p, a);
    let history = hist(&r.project, "src/a").unwrap();
    assert!(history.events.is_empty() && !history.truncated);
    assert!(hist(&r.project, "").unwrap_err().code() == "invalid_input");
    assert!(hist("../x", "src/a").unwrap_err().code() == "invalid_input");
}

/// Two more merges in the project's area `src/x` on another branch, so the window holds 6: one already reverted.
async fn crowd(h: &super::autopilot_watch::Watched) {
    for (n, reverted) in [(5, false), (6, true)] {
        let (answer, error) = h
            .w
            .start(
                brief(json!({ "files": [{ "path": format!("src/t{n}/**"), "mode": "write" }], "outcome": format!("Task {n}.") })),
                key(),
            )
            .await;
        assert!(!error, "{answer}");
        let task = answer["task"].as_str().unwrap().to_owned();
        let mut record = record_of(
            &h.w,
            &task,
            &["src/x"],
            NOW - 10 - n,
            200 + usize::try_from(n).unwrap(),
        );
        record.branch = "other".into();
        h.w.core.store.add_crew_merge(&record).unwrap();
        if reverted {
            h.w.core
                .store
                .set_merge_reverted(&task, &format!("{:040x}", 0xaaaa_u64))
                .unwrap();
        }
    }
}

#[tokio::test]
async fn a_revert_found_by_the_watch_reaches_the_breaker() {
    let h = history([
        &[("src/a.txt", "a\n")],
        &[("src/b.txt", "b\n")],
        &[("src/state.txt", "BAD\n")],
        &[("src/c.txt", "c\n")],
    ])
    .await;
    crowd(&h).await;
    let project = h.w.core.store.thread(&h.w.lead).unwrap().project_id;
    crate::crew::fixtures::promote_area(&h.w.core, &project, "src/x", NOW - 10 * DAY);
    let outcome =
        h.w.core
            .crew_watch_main(&h.target, NOW + 100)
            .await
            .unwrap();
    let WatchOutcome::Reverted {
        task_id,
        revert_commit,
    } = outcome
    else {
        panic!("{outcome:?}")
    };
    // The third merge, the one that wrote BAD, is the merge the watch reverted.
    let broken = merged_at(&h.w, &h.tasks, NOW + 2);
    assert_eq!(task_id, broken);
    assert_eq!(
        stored_merge(&h.w, &task_id).reverted_commit.as_deref(),
        Some(revert_commit.as_str()),
        "the row records the watch's revert"
    );
    let mode =
        h.w.core
            .store
            .area_mode(&project, "src/x")
            .unwrap()
            .expect("the bisect revert tripped the area");
    assert_eq!(
        (mode.state.as_str(), mode.tripped_at),
        ("demoted", Some(NOW + 100))
    );
    let trail = h.w.core.store.area_events(&project, "src/x", 5).unwrap();
    let event = trail
        .iter()
        .find(|e| e.kind == "demoted")
        .expect("the demoted event");
    assert_eq!(event.cause, revert_commit);
    assert_eq!(events(&h.w, &task_id, "area_demoted").len(), 1);
}

#[tokio::test]
async fn a_revert_the_person_asks_for_reaches_the_breaker() {
    let h = history([
        &[("src/a.txt", "a\n")],
        &[("src/b.txt", "b\n")],
        &[("src/c.txt", "c\n")],
        &[("src/d.txt", "d\n")],
    ])
    .await;
    crowd(&h).await;
    let project = h.w.core.store.thread(&h.w.lead).unwrap().project_id;
    crate::crew::fixtures::promote_area(&h.w.core, &project, "src/x", NOW - 10 * DAY);
    // The branch is not checked out anywhere, as the queue leaves it.
    // The person's answer names a merge waiting for review, not its place in the fixture.
    let commit =
        h.w.core
            .crew_answer_review(
                &waiting_merge(&h),
                ReviewAnswer::Revert(None),
                &h.target,
                NOW + 100,
            )
            .await
            .unwrap()
            .expect("the revert commit");
    let mode =
        h.w.core
            .store
            .area_mode(&project, "src/x")
            .unwrap()
            .expect("the person's revert tripped the area");
    assert_eq!(mode.state, "demoted");
    let trail = h.w.core.store.area_events(&project, "src/x", 5).unwrap();
    let event = trail
        .iter()
        .find(|e| e.kind == "demoted")
        .expect("the demoted event");
    assert_eq!(
        (event.cause.as_str(), event.decided_by.as_str()),
        (commit.as_str(), "breaker")
    );
    assert_eq!(
        h.w.core
            .store
            .area_mode(&project, "src/x")
            .unwrap()
            .unwrap()
            .state,
        "demoted"
    );
}

#[tokio::test]
async fn a_trip_is_evaluated_when_a_merge_is_recorded() {
    let mut r = rig().await;
    crate::crew::fixtures::promote_area(&r.w.core, &r.project, "src/a", NOW - 10 * DAY);
    let task = r.merge(&["src/a"], NOW - 6 * DAY).await;
    r.w.core
        .store
        .set_merge_reverted(&task, &format!("{:040x}", 0xaaaa_u64))
        .unwrap();
    let next = r.merge_recorded(&["src/a"], NOW - 2 * DAY).await;
    let mode = r.mode("src/a").expect("the merge evaluates the revert");
    assert_eq!(mode.state, "demoted");
    let trail = r.w.core.store.area_events(&r.project, "src/a", 5).unwrap();
    let event = trail
        .iter()
        .find(|e| e.kind == "demoted")
        .expect("the demoted event");
    assert!(event.cause.starts_with("merge:"), "{}", event.cause);
    assert_eq!(event.from_mode.as_deref(), Some("full"));
    assert_eq!(events(&r.w, &next, "area_demoted").len(), 1);
    // Looking again records nothing more.
    let stored = r.w.core.store.crew_merge(&next).unwrap().unwrap();
    r.w.core
        .area_breaker_after_merge(&stored, NOW - DAY)
        .unwrap();
    assert_eq!(r.kinds("src/a"), ["promoted", "demoted"]);
    // A ceiling of On is never lowered this way either.
    let mut on = rig().await;
    on.w.core
        .set_crew_autopilot_mode(&ModeScope::Repo(on.project.clone()), Mode::On)
        .unwrap();
    let older = on.merge(&["src/a"], NOW - 6 * DAY).await;
    on.revert(&older, NOW - 4 * DAY);
    for d in [3, 2, 1] {
        on.merge_recorded(&["src/a"], NOW - d * DAY).await;
    }
    assert!(on.mode("src/a").is_none());
}

#[tokio::test]
async fn the_way_back_is_shown_in_progress_then_met_and_queuing_never_waits_for_the_lock() {
    let mut r = rig().await;
    let (tasks, _) = r.tripped().await;
    let any = a_merge(&tasks);
    assert_eq!(r.row("src/a", NOW).state, wire::AutopilotAreaState::Demoted);
    r.merge(&["src/a"], NOW + DAY).await;
    r.merge(&["src/a"], NOW + 2 * DAY).await;
    let row = r.row("src/a", NOW + 3 * DAY);
    assert_eq!(row.state, wire::AutopilotAreaState::Recovering);
    let progress = row.recovery.unwrap();
    assert_eq!(
        (
            progress.clean_days,
            progress.days_needed,
            progress.merges,
            progress.merges_needed
        ),
        (3, 30, 2, 10)
    );
    for d in 3..=10 {
        r.merge(&["src/a"], NOW + d * DAY).await;
    }
    // The lock is held (a long check or a bisect): queuing skips the check instead of waiting.
    let guard = r.w.core.crew_merges.lock().await;
    assert!(!r.w.core.area_restore_if_free(&any, NOW + 10 * DAY).unwrap());
    assert_eq!(r.mode("src/a").unwrap().state, "demoted");
    drop(guard);
    assert!(r.w.core.area_restore_if_free(&any, NOW + 10 * DAY).unwrap());
    assert_eq!(r.mode("src/a").unwrap().state, "follows");
}

#[tokio::test]
async fn the_listed_key_finds_the_history() {
    let mut r = rig().await;
    r.tripped().await;
    let row = r.row("src/a", NOW);
    let history =
        r.w.core
            .autopilot_area_history(&r.project, &row.area_key)
            .unwrap();
    let kinds: Vec<&str> = history.events.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["demoted", "promoted"]);
    assert_eq!(
        history.events[0].reason.as_deref(),
        Some("Revert in 30 days")
    );
    assert_eq!(
        history.events[1].reason.as_deref(),
        Some("10 clean merges in 30 days")
    );
}

#[tokio::test]
async fn earning_full_promotes_on_tenth_clean_merge_and_demotes_on_escape_revert_or_comment() {
    let mut r = rig().await;
    // 0 merges: no row yet, shown as Earning with 0 clean merges if stored, or once merges start.
    for n in 1..=9 {
        let task = r.merge_recorded(&["src/earn"], NOW - (20 - n) * DAY).await;
        assert!(r.mode("src/earn").is_none(), "merge {n} keeps Earning");
        let row = r.row("src/earn", NOW);
        assert_eq!(row.state, wire::AutopilotAreaState::Earning);
        assert_eq!(row.now, wire::AutopilotMode::On);
        assert_eq!(
            row.promotion,
            Some(wire::AutopilotAreaPromotion {
                clean_merges: u32::try_from(n).unwrap(),
                merges_needed: 10,
                window_days: 30,
                total_merges: u32::try_from(n).unwrap(),
            })
        );
        assert!(events(&r.w, &task, "area_promoted").is_empty());
    }
    // 10th clean merge auto-promotes On -> Full.
    let tenth = r.merge_recorded(&["src/earn"], NOW - 10 * DAY).await;
    let mode = r.mode("src/earn").expect("promoted at 10th clean merge");
    assert_eq!(mode.state, "follows");
    assert_eq!(r.kinds("src/earn"), ["promoted"]);
    assert_eq!(events(&r.w, &tenth, "area_promoted").len(), 1);
    let row = r.row("src/earn", NOW);
    assert_eq!(row.state, wire::AutopilotAreaState::Follows);
    assert_eq!(row.now, wire::AutopilotMode::Full);
    assert_eq!(row.promotion, None);

    // Confirmed escape demotes Full -> On.
    let esc_row =
        r.w.core
            .crew_escape_mark(&wire::EscapeMark {
                project: r.project.clone(),
                merge_task_id: tenth.clone(),
                seen: None,
                note: Some("missed bug".into()),
            })
            .unwrap();
    assert_eq!(esc_row.state, wire::EscapeState::Confirmed);
    let mode = r.mode("src/earn").unwrap();
    assert_eq!(mode.state, "demoted");
    assert_eq!(r.kinds("src/earn"), ["promoted", "demoted"]);
    let hist =
        r.w.core
            .autopilot_area_history(&r.project, "src/earn")
            .unwrap();
    assert_eq!(
        hist.events[0].reason.as_deref(),
        Some("Confirmed escape in 30 days")
    );
    assert_eq!(hist.events[0].record.escapes, Some(1));

    // Re-earning Full after demotion takes 10 clean merges after recovery_since.
    for d in 1..=9 {
        r.merge_recorded(&["src/earn"], NOW + d * DAY).await;
        assert_eq!(r.mode("src/earn").unwrap().state, "demoted");
    }
    r.merge_recorded(&["src/earn"], NOW + 10 * DAY).await;
    assert_eq!(r.mode("src/earn").unwrap().state, "follows");
    assert_eq!(r.kinds("src/earn"), ["promoted", "demoted", "restored"]);

    // Requested change ("commented") also demotes Full -> On via area_breaker_after_comment.
    let commented = r.merge_recorded(&["src/earn"], NOW + 11 * DAY).await;
    r.w.core
        .store
        .set_merge_review(&commented, "commented", Some("please fix"))
        .unwrap();
    let rec = r.w.core.store.crew_merge(&commented).unwrap().unwrap();
    r.w.core
        .area_breaker_after_comment(&rec, NOW + 11 * DAY)
        .unwrap();
    assert_eq!(r.mode("src/earn").unwrap().state, "demoted");
    let hist =
        r.w.core
            .autopilot_area_history(&r.project, "src/earn")
            .unwrap();
    assert_eq!(
        hist.events[0].reason.as_deref(),
        Some("Requested changes in 30 days")
    );
}

#[tokio::test]
async fn window_expiry_and_streak_resets_keep_earning_area_on_on() {
    let mut r = rig().await;
    // 1 merge older than 30 days (strictly > 30d before NOW - 1*DAY) + 9 merges within 30 days -> stays Earning.
    r.merge_recorded(&["src/win"], NOW - 32 * DAY).await;
    for d in 1..=9 {
        r.merge_recorded(&["src/win"], NOW - (10 - d) * DAY).await;
    }
    assert!(r.mode("src/win").is_none());
    let row = r.row("src/win", NOW);
    assert_eq!(row.state, wire::AutopilotAreaState::Earning);
    assert_eq!(row.promotion.unwrap().clean_merges, 9);

    // A revert on the latest merge in an Earning area resets its clean streak to 0.
    for d in 1..=8 {
        r.merge_recorded(&["src/streak"], NOW - (15 - d) * DAY)
            .await;
    }
    let ninth = r.merge_recorded(&["src/streak"], NOW - 6 * DAY).await;
    r.revert(&ninth, NOW - 5 * DAY);
    // 9th and 10th total merges do NOT promote because the revert broke the streak.
    r.merge_recorded(&["src/streak"], NOW - 4 * DAY).await;
    r.merge_recorded(&["src/streak"], NOW - 3 * DAY).await;
    assert!(r.mode("src/streak").is_none());
    let row = r.row("src/streak", NOW);
    assert_eq!(row.state, wire::AutopilotAreaState::Earning);
    assert_eq!(row.promotion.unwrap().clean_merges, 2);
}

#[tokio::test]
async fn review_queue_lists_promoted_areas_and_clears_on_demotion_override_or_lower_ceiling() {
    let mut r = rig().await;
    let mut earn_tasks = Vec::new();
    for n in 1..=10 {
        earn_tasks.push(r.merge_recorded(&["src/earn"], NOW - (20 - n) * DAY).await);
    }
    let tenth = earn_tasks.last().unwrap().clone();
    let other_task = r.merge_recorded(&["src/other"], NOW - 5 * DAY).await;

    let queue =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert_eq!(queue.promoted_areas.len(), 1);
    let promoted = &queue.promoted_areas[0];
    assert_eq!(promoted.project_id, r.project);
    assert_eq!(promoted.area, "src/earn");
    assert_eq!(promoted.area_key, "src/earn");
    assert_eq!(promoted.promoted_at, NOW - 10 * DAY);
    assert_eq!(
        promoted.record,
        wire::AutopilotAreaRecord {
            merges: 10,
            reverts: 0,
            escapes: Some(0),
            window_days: 30,
        }
    );
    let tenth_item = queue
        .items
        .iter()
        .find(|item| item.task_id == tenth)
        .expect("promoted merge in review queue");
    assert_eq!(tenth_item.promoted_areas, vec!["src/earn".to_owned()]);
    assert!(
        tenth_item.area_modes.is_empty(),
        "promoted areas must not populate lowered area_modes"
    );
    let other_item = queue
        .items
        .iter()
        .find(|item| item.task_id == other_task)
        .expect("non-promoted merge in review queue");
    assert!(other_item.promoted_areas.is_empty());

    // Lowering the repo ceiling below Full suppresses both banner and card marker.
    r.w.core
        .set_crew_autopilot_mode(&ModeScope::Repo(r.project.clone()), Mode::On)
        .unwrap();
    let under_on =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert!(under_on.promoted_areas.is_empty());
    assert!(
        under_on
            .items
            .iter()
            .all(|item| item.promoted_areas.is_empty())
    );
    r.w.core
        .set_crew_autopilot_mode(&ModeScope::Repo(r.project.clone()), Mode::Full)
        .unwrap();
    let restored_ceiling =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert_eq!(restored_ceiling.promoted_areas.len(), 1);

    // Subsequent demotion clears both banner and card marker, and a later `restored` keeps it suppressed.
    r.revert(&tenth, NOW - 2 * DAY);
    let after_demote =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert!(after_demote.promoted_areas.is_empty());
    assert!(
        after_demote
            .items
            .iter()
            .all(|item| item.promoted_areas.is_empty())
    );
    for d in 1..=10 {
        r.merge_recorded(&["src/earn"], NOW - DAY + d).await;
    }
    assert_eq!(r.mode("src/earn").unwrap().state, "follows");
    assert_eq!(r.kinds("src/earn"), ["promoted", "demoted", "restored"]);
    let after_restored =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert!(after_restored.promoted_areas.is_empty());
    assert!(
        after_restored
            .items
            .iter()
            .all(|item| item.promoted_areas.is_empty())
    );

    // Manual `off` override suppresses both banner and card marker; clearing it back to follow restores them.
    let mut manual = rig().await;
    let mut manual_tasks = Vec::new();
    for n in 1..=10 {
        manual_tasks.push(
            manual
                .merge_recorded(&["src/manual"], NOW - (20 - n) * DAY)
                .await,
        );
    }
    let manual_tenth = manual_tasks.last().unwrap().clone();
    let before_off = manual
        .w
        .core
        .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
        .unwrap();
    assert_eq!(before_off.promoted_areas.len(), 1);
    manual
        .w
        .core
        .autopilot_area_override(
            &wire::AutopilotAreaOverrideBody {
                project: manual.project.clone(),
                area: "src/manual".into(),
                choice: "off".into(),
                acknowledged: true,
                seen: wire::AutopilotAreaSeen {
                    merges: 10,
                    reverts: 0,
                    tripped_at: None,
                },
                reason: Some("hold manually".into()),
            },
            NOW - DAY,
        )
        .await
        .unwrap();
    let after_off = manual
        .w
        .core
        .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
        .unwrap();
    assert!(after_off.promoted_areas.is_empty());
    let manual_item = after_off
        .items
        .iter()
        .find(|item| item.task_id == manual_tenth)
        .expect("manual area merge in review queue");
    assert!(manual_item.promoted_areas.is_empty());

    manual
        .w
        .core
        .autopilot_area_follow(
            &wire::AutopilotAreaFollowBody {
                project: manual.project.clone(),
                area: "src/manual".into(),
                seen: None,
            },
            NOW - DAY / 2,
        )
        .await
        .unwrap();
    let after_follow = manual
        .w
        .core
        .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
        .unwrap();
    assert_eq!(after_follow.promoted_areas.len(), 1);
    assert_eq!(after_follow.promoted_areas[0].area_key, "src/manual");
    let manual_item_after = after_follow
        .items
        .iter()
        .find(|item| item.task_id == manual_tenth)
        .expect("manual area merge in review queue after follow");
    assert_eq!(
        manual_item_after.promoted_areas,
        vec!["src/manual".to_owned()]
    );
}

#[tokio::test]
async fn review_queue_scrubs_promoted_areas_and_degrades_on_store_error() {
    use orbyn_contracts::{PatternKind, PatternScope, RedactionPatternInput};
    let mut r = rig().await;
    let canary = format!("{}-{}", "zebra", "keys");
    let area = format!("src/{canary}");
    r.w.core
        .save_redaction_pattern(
            "local",
            None,
            &RedactionPatternInput {
                name: "Canary key".into(),
                pattern: canary.clone(),
                kind: PatternKind::Text,
                applies_to: PatternScope::Anywhere,
                accept_broad: None,
            },
        )
        .unwrap();
    let mut tasks = Vec::new();
    for n in 1..=10 {
        tasks.push(r.merge_recorded(&[&area], NOW - (20 - n) * DAY).await);
    }
    let last = tasks.last().unwrap();

    let queue =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert_eq!(queue.promoted_areas.len(), 1);
    assert_eq!(queue.promoted_areas[0].area_key, area);
    assert!(
        !queue.promoted_areas[0].area.contains(&canary)
            && queue.promoted_areas[0]
                .area
                .contains("[hidden: Canary key]"),
        "{}",
        queue.promoted_areas[0].area
    );
    let item = queue
        .items
        .iter()
        .find(|item| item.task_id == *last)
        .expect("scrubbed merge in review queue");
    assert_eq!(item.promoted_areas.len(), 1);
    assert!(
        !item.promoted_areas[0].contains(&canary)
            && item.promoted_areas[0].contains("[hidden: Canary key]"),
        "{}",
        item.promoted_areas[0]
    );

    // Store read error degrades gracefully to empty promoted_areas without failing the Review queue.
    r.w.core.store.break_area_modes_for_test();
    let degraded =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert!(degraded.promoted_areas.is_empty());
    assert!(!degraded.items.is_empty());
    r.w.core.store.fix_area_modes_for_test();
}
