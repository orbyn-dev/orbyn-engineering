//! Autonomy by area (slice 4j): the circuit breaker's rule, its writes and its reads, on a real `Core` with fake
//! engines. Merge rows are written beside real tasks as the queue would write them; the two revert paths use real git in a temporary
//! repository. Nothing is pushed. What the merge gate does with an area's mode is in `autopilot_enforce`.

use std::sync::Arc;

use serde_json::json;

use crate::crew::Page;
use crate::crew::tests::autopilot::support::events;
use crate::crew::tests::autopilot::watch::{NOW, Watched};
use crate::crew::tests::support::harness::{Turn, World, brief, key, world};
use crate::store::{AreaMode, MergeRecord};
use orbyn_contracts as wire;

pub(in crate::crew::tests) const DAY: i64 = 86_400;

pub(super) fn not_found<T>(res: crate::error::Result<T>) {
    assert!(res.is_err_and(|e| e.code() == "not_found"));
}

/// The stored merge row of a task, as the fixture wrote it.
pub(super) fn stored_merge(w: &World, task: &str) -> MergeRecord {
    w.core.store.crew_merge(task).unwrap().unwrap()
}

/// The merge among the tasks recorded at a time, found by the time its row records: the fixture dates every
/// merge apart, so its day names it and the test never counts fixture order.
pub(super) fn merged_at(w: &World, tasks: &[String], at: i64) -> String {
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
pub(super) fn reverted(w: &World, tasks: &[String]) -> Vec<String> {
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
pub(super) fn tripped_merge(w: &World, tasks: &[String]) -> String {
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
pub(super) fn a_merge(tasks: &[String]) -> String {
    tasks.first().cloned().expect("the fixture made merges")
}

/// The watched history's first merge still waiting for review: the fixture wrote every row as waiting, and the
/// person's answer names the merge it reverts, not its place in the history.
pub(super) fn waiting_merge(h: &Watched) -> String {
    h.tasks
        .iter()
        .find(|task| stored_merge(&h.w, task).review_state == "waiting")
        .cloned()
        .expect("a merge waiting for review")
}

pub(in crate::crew::tests) struct Rig {
    pub(in crate::crew::tests) w: World,
    pub(in crate::crew::tests) project: String,
    next: usize,
}

pub(in crate::crew::tests) async fn rig() -> Rig {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    Rig {
        w,
        project,
        next: 0,
    }
}

pub(super) fn record_of(w: &World, task: &str, areas: &[&str], at: i64, n: usize) -> MergeRecord {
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
    pub(in crate::crew::tests) async fn merge(&mut self, areas: &[&str], at: i64) -> String {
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
    pub(in crate::crew::tests) async fn merge_recorded(
        &mut self,
        areas: &[&str],
        at: i64,
    ) -> String {
        let task = self.merge(areas, at).await;
        let stored = self.w.core.store.crew_merge(&task).unwrap().unwrap();
        self.w.core.area_breaker_after_merge(&stored, at).unwrap();
        task
    }

    /// A merge of the project's lead whose proof names the review lanes that read it, as `record_merge` writes them:
    /// `(lane, engine, role)`.
    pub(in crate::crew::tests) async fn merge_with_proof(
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
    pub(in crate::crew::tests) fn revert(&self, task: &str, at: i64) -> String {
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

    pub(in crate::crew::tests) fn mode(&self, area: &str) -> Option<AreaMode> {
        self.w.core.store.area_mode(&self.project, area).unwrap()
    }

    pub(in crate::crew::tests) fn kinds(&self, area: &str) -> Vec<String> {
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

    pub(in crate::crew::tests) fn view(&self, at: i64) -> wire::AutopilotAreas {
        self.w
            .core
            .autopilot_areas(&self.project, Page::new(Some(200), None).unwrap(), at)
            .unwrap()
    }

    pub(in crate::crew::tests) fn row(&self, area: &str, at: i64) -> wire::AutopilotAreaRow {
        self.view(at)
            .rows
            .into_iter()
            .find(|r| r.area == area)
            .unwrap_or_else(|| panic!("no row for {area}"))
    }

    /// Five merges in `src/a` a day apart before `NOW` after promoting it, the oldest reverted at `NOW`: the revert trips the breaker.
    pub(in crate::crew::tests) async fn tripped(&mut self) -> (Vec<String>, String) {
        self.tripped_in("src/a").await
    }

    /// `tripped`, in `area`: promotes `area` first, merges 5 times, and reverts the oldest at `NOW`.
    pub(in crate::crew::tests) async fn tripped_in(&mut self, area: &str) -> (Vec<String>, String) {
        crate::crew::fixtures::promote_area(&self.w.core, &self.project, area, NOW - 10 * DAY);
        let mut tasks = Vec::new();
        for age in [5, 4, 3, 2, 1] {
            tasks.push(self.merge(&[area], NOW - age * DAY).await);
        }
        let commit = self.revert(&merged_at(&self.w, &tasks, NOW - 5 * DAY), NOW);
        (tasks, commit)
    }
}
