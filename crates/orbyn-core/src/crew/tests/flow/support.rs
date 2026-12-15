//! The Flow reads (Crew Preview) on fake engines: the cells of a task's line follow the task through its review, a
//! reviewer's run is a lane and not a row, the reads change nothing, the flag off hides them, and a task that is not
//! final never shows check text.

use orbyn_contracts::{FlowCellState as State, FlowStage as Stage, FlowTaskList, FlowTaskRow};
use serde_json::{Value, json};

use crate::crew::Page;
use crate::crew::tests::support::harness::{World, brief, key};

/// A second finished task in the same crew. A task's id is the hash of its brief, which carries the second it was written
/// in, so two identical briefs started together are one task; this one has an outcome of its own.
pub(in crate::crew::tests) async fn built_another(
    w: &crate::crew::tests::support::harness::World,
    outcome: &str,
    key: Value,
) -> String {
    let (answer, error) = w
        .start(
            brief(
                json!({ "outcome": outcome, "engine": { "id": "alpha", "assigned_by": "person" } }),
            ),
            key,
        )
        .await;
    assert!(!error, "the second task did not start");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;
    id
}

pub(in crate::crew::tests) fn page() -> Page {
    Page::new(None, None).unwrap()
}

/// The list's row for `task`, found by id: the read owns the row order, so a test does not.
pub(super) fn task_row<'a>(list: &'a FlowTaskList, task: &str) -> &'a FlowTaskRow {
    list.tasks
        .iter()
        .find(|t| t.id == task)
        .expect("the task's row in its crew's list")
}

pub(super) fn state(list: &FlowTaskList, task: &str, stage: Stage) -> State {
    task_row(list, task)
        .cells
        .iter()
        .find(|c| c.stage == stage)
        .unwrap()
        .state
}

/// Every row of every crew table, by table, read from the store's own connection.
pub(in crate::crew::tests) fn crew_rows(
    w: &crate::crew::tests::support::harness::World,
) -> Vec<(String, i64)> {
    let conn = w.core.store.reader();
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'crew\\_%' ESCAPE '\\' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    names
        .into_iter()
        .map(|name| {
            let count = conn
                .query_row(&format!("SELECT COUNT(*) FROM {name}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            (name, count)
        })
        .collect()
}

/// Every Flow read for a task and its crew, separated into `(non_lane_text, lane_text)`, so a leak anywhere shows while
/// allowing `FlowLaneDetail` to carry `worker_thread_*` and `lane_thread_*` for `#/threads/{thread_id}` routing (#2893).
pub(super) async fn everything_parts(
    w: &crate::crew::tests::support::harness::World,
    crew_id: &str,
    task: &str,
) -> (String, String) {
    let list = w
        .core
        .crew_flow_tasks(crew_id, None, None, None, page())
        .unwrap();
    let detail = w.core.crew_flow_task(task).unwrap();
    let crews = w.core.crew_flow_crews(page()).unwrap();
    // Each lane on its own, named as the zoom shows it.
    let mut lanes: Vec<String> = Vec::new();
    for lane in &detail.lanes {
        lanes.push(
            serde_json::to_string(&w.core.crew_flow_lane(task, &lane.lane).await.unwrap()).unwrap(),
        );
    }
    (
        format!(
            "{} {} {}",
            serde_json::to_string(&list).unwrap(),
            serde_json::to_string(&detail).unwrap(),
            serde_json::to_string(&crews).unwrap(),
        ),
        lanes.join(" "),
    )
}

/// Every Flow read for a task and its crew, as one text, so a leak anywhere shows.
pub(super) async fn everything(
    w: &crate::crew::tests::support::harness::World,
    crew_id: &str,
    task: &str,
) -> String {
    let (non_lane, lane_text) = everything_parts(w, crew_id, task).await;
    format!("{non_lane} {lane_text}")
}

/// A runtime value that is unique to this run and appears in no constant.
pub(in crate::crew::tests) fn nonce(label: &str) -> String {
    format!(
        "{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

/// The You cell of a task's row: the list's and the zoom's, which must agree.
pub(super) fn you_cell(
    w: &crate::crew::tests::support::harness::World,
    crew_id: &str,
    id: &str,
) -> State {
    let list = w
        .core
        .crew_flow_tasks(crew_id, None, None, None, page())
        .unwrap();
    let row = list
        .tasks
        .iter()
        .find(|row| row.id == id)
        .expect("the task's row");
    let listed = row
        .cells
        .iter()
        .find(|cell| cell.stage == Stage::You)
        .unwrap()
        .state;
    let zoomed = w
        .core
        .crew_flow_task(id)
        .unwrap()
        .row
        .cells
        .iter()
        .find(|cell| cell.stage == Stage::You)
        .unwrap()
        .state;
    assert_eq!(listed, zoomed, "the list and the zoom agree");
    listed
}

/// Store unattempted runs in the lead's crew without scanning a checkout for every refused start.
pub(super) fn seed_refused_starts(w: &World, count: usize) {
    let store = &w.core.store;
    let mut stamper = crate::crew::tests::support::fake::stamper();
    stamper.crew_id = orbyn_contracts::CrewId::new(w.lead.clone()).unwrap();
    for n in 0..count {
        let draft = brief(json!({
            "outcome": format!("Wait number {n}."),
            "engine": { "id": "ghost", "assigned_by": "lead" }
        }));
        let brief = stamper.brief(&draft).unwrap();
        let key = stamper.answer_key(&key(), &brief.id).unwrap();
        let task = store
            .create_crew_task(&brief, &key, &format!("run-wait-{n}"))
            .unwrap();
        store
            .add_crew_run(&task.id, &w.lead, "worker-ghost")
            .unwrap();
        store
            .move_crew_task(&task.id, "needs_person", None)
            .unwrap();
    }
}
