//! Keep one projected all-project list beyond the UI cache's display window.
use super::{Core, Item, PullFilter, pull_item};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::{task::JoinHandle, time::Instant};

#[derive(Default)]
pub(in crate::source_control::scm) struct Retained(Mutex<State>);

#[derive(Default)]
struct State {
    rows: Vec<Item>,
    attempt: Option<(String, Instant)>,
    running: Option<JoinHandle<()>>,
}

impl Core {
    pub(crate) fn clear_planner_pulls(&self) {
        let mut state = self.scm_reads.planner.0.lock().unwrap();
        state.rows.clear();
        // Keep tracking the read across grant changes. Until it exits no new
        // attempt can start, so clearing this also invalidates its result.
        state.attempt = None;
    }

    pub(super) fn retained_pulls(
        self: &Arc<Self>,
        key: &str,
        filter: &PullFilter,
        allowed: impl Fn(&Item) -> bool,
    ) -> Vec<Item> {
        let mut state = self.scm_reads.planner.0.lock().unwrap();
        state.rows.retain(allowed);
        let due = state
            .attempt
            .as_ref()
            .is_none_or(|(last, at)| last != key || at.elapsed() >= Duration::from_secs(300));
        // A finished handle also covers errors and panics.
        if due && state.running.as_ref().is_none_or(JoinHandle::is_finished) {
            state.attempt = Some((key.to_owned(), Instant::now()));
            let core = Arc::clone(self);
            let filter = filter.clone();
            state.running = Some(tokio::spawn(async move {
                let Ok(list) = core.all_pulls(&filter, false).await else {
                    return;
                };
                let rows: Vec<_> = list
                    .pulls
                    .into_iter()
                    .filter_map(|row| pull_item(row.project_id, row.pull))
                    .collect();
                let mut state = core.scm_reads.planner.0.lock().unwrap();
                if state.attempt.is_some() {
                    state
                        .rows
                        .retain(|row| list.failed.iter().any(|f| f.project_id == row.project_id));
                    state.rows.extend(rows);
                }
            }));
        }
        state.rows.clone()
    }
}
