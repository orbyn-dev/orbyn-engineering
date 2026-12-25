//! Two fake engines with a worker each, for the bus tests. `alpha` takes input mid-turn (as
//! Claude and Codex do); `beta` does not, so a message to it waits for its next turn. Both
//! workers hang in their first turn, so every call below happens in the middle of a turn.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::crew::tests::support::harness::{Turn, World, bind, brief, key, world_with};

pub struct Duo {
    pub w: World,
    /// Task ids and member ids of the worker on `alpha` and the worker on `beta`.
    pub a: String,
    pub b: String,
    pub ma: String,
    pub mb: String,
    /// Their MCP tokens, as the engines would hold them.
    pub ta: String,
    pub tb: String,
}

fn is_running(w: &World, thread: &str) -> bool {
    w.core
        .store
        .thread(thread)
        .unwrap()
        .active_run
        .is_some_and(|run| run.state == orbyn_contracts::RunState::Running)
}

fn engine(id: &str) -> Value {
    json!({ "id": id, "assigned_by": "person" })
}

/// Two writers on different files, each on its own engine, both in a running turn.
pub async fn duo() -> Duo {
    let w = world_with(
        true,
        Arc::new(|_, _| Turn::Hang),
        &[("alpha", true), ("beta", false)],
    )
    .await;
    let (first, error) = w
        .start(brief(json!({ "engine": engine("alpha") })), key())
        .await;
    assert!(!error, "{first}");
    let (second, error) = w
        .start(
            brief(json!({
                "engine": engine("beta"),
                "outcome": "Document it.",
                "files": [{ "path": "docs/**", "mode": "write" }],
            })),
            key(),
        )
        .await;
    assert!(!error, "{second}");
    let a = first["task"].as_str().unwrap().to_owned();
    let b = second["task"].as_str().unwrap().to_owned();
    let (wa, wb) = (w.worker(&a), w.worker(&b));
    w.until("both turns run", |w| {
        is_running(w, &wa) && is_running(w, &wb)
    })
    .await;
    let ma = w.core.store.crew_run(&a).unwrap().unwrap().member;
    let mb = w.core.store.crew_run(&b).unwrap().unwrap().member;
    let (ta, tb) = (bind(&w.core, &wa, "run-a"), bind(&w.core, &wb, "run-b"));
    Duo {
        w,
        a,
        b,
        ma,
        mb,
        ta,
        tb,
    }
}

impl Duo {
    pub async fn call(&self, token: &str, tool: &str, args: Value) -> (Value, bool) {
        self.w.call(token, tool, args).await
    }

    /// The code of a refusal; panics when the call was not refused.
    pub async fn refused(&self, token: &str, tool: &str, args: Value) -> String {
        let (answer, error) = self.call(token, tool, args).await;
        assert!(error, "expected a refusal, got {answer}");
        answer["code"].as_str().unwrap_or("?").to_owned()
    }

    /// A fact message of this body from `token` to `to`.
    pub fn fact(to: &str, body: &str) -> Value {
        json!({ "to": to, "kind": "fact", "body": body })
    }

    pub fn queued(&self, thread: &str) -> Vec<String> {
        self.w
            .core
            .store
            .list_queue(thread)
            .unwrap()
            .into_iter()
            .map(|m| m.prompt)
            .collect()
    }

    /// What the core told the lead and the lead has not read: held, since the bus starts no turn.
    pub fn lead_notices(&self) -> Vec<String> {
        let crew = self.w.task(&self.a).crew_id;
        self.w
            .core
            .store
            .held_crew_messages(&crew, "lead")
            .unwrap()
            .into_iter()
            .map(|m| m.body.to_string())
            .collect()
    }

    /// The text of what is held for a worker, as its next prompt would carry it (and sent).
    pub fn held_text(&self, task: &str) -> String {
        let (task, run) = (
            self.w.task(task),
            self.w.core.store.crew_run(task).unwrap().unwrap(),
        );
        let held = self.w.core.held_for_worker(&task, &run);
        self.w.core.commit_held(&held);
        held.text()
    }

    pub fn steered_to(&self, thread: &str) -> Vec<String> {
        self.w
            .steered
            .lock()
            .unwrap()
            .iter()
            .filter(|(to, _)| to == thread)
            .map(|(_, text)| text.clone())
            .collect()
    }
}

/// The one row a read returned, unpacked by pattern so a test never reads a place in the list.
pub(super) fn one<'a, T: std::fmt::Debug>(rows: &'a [T], what: &str) -> &'a T {
    match rows {
        [row] => row,
        [] => panic!("no {what}: {rows:?}"),
        _ => panic!("{} {what}s where one is expected: {rows:?}", rows.len()),
    }
}

/// The delivery row a post to one member answers with, found by the recipient it names.
pub(super) fn delivered_to<'a>(sent: &'a Value, to: &str) -> &'a Value {
    let delivered = sent["delivered"]
        .as_array()
        .expect("a post answers with its delivery rows");
    assert_eq!(
        delivered.len(),
        1,
        "one post to one member answers one delivery row: {sent}"
    );
    delivered
        .iter()
        .find(|row| row["to"].as_str() == Some(to))
        .unwrap_or_else(|| panic!("no delivery to {to}: {sent}"))
}
