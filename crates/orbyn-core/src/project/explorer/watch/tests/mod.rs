use std::sync::Arc;
use std::time::Duration;

use notify::{Config, Event, RecommendedWatcher, Watcher};
use orbyn_contracts::ShellEvent;
use tokio::sync::Semaphore;

use super::super::tests::{core, entry, main_id, project, repo, write};
use super::super::{CoreError, locked};
use super::{ExplorerWatch, MAX_TOTAL_DIRECTORIES, MAX_WATCHES, Resources};

fn unwatched(budget: &Arc<Semaphore>) -> Resources {
    let native = RecommendedWatcher::new(
        |_: notify::Result<Event>| {},
        Config::default().with_follow_symlinks(false),
    )
    .unwrap();
    Resources::new(
        native,
        Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap(),
        budget.clone(),
    )
}

fn roomy() -> Arc<Semaphore> {
    Arc::new(Semaphore::new(MAX_TOTAL_DIRECTORIES))
}

/// The revoking thread drops the handles after the stop is visible, so wait for it.
async fn released(watch: &ExplorerWatch) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while locked(&watch.state.resources).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the handles are released after the stop");
}

fn reconciles(watch: &ExplorerWatch) -> usize {
    locked(&watch.state.resources)
        .as_ref()
        .unwrap()
        .stats
        .reconciles
}

async fn changed(events: &mut crate::host::shell::ShellWatch, project: &str) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if matches!(events.events.recv().await.unwrap(), ShellEvent::DataChanged { what } if what == format!("explorer:{project}")) {
                break;
            }
        }
    }).await.expect("native edit announces before the five-second freshness limit");
}

mod lifecycle;
mod reconcile;
