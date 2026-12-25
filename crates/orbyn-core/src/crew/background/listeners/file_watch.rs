use std::path::Path;
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::every_hours;
use crate::app::Core;
use crate::crew::triggers::{self, TriggerDef, TriggerKind};
use crate::crew::watch::{CouldNotRun, WatchCheck};
use crate::source_control::git::git_hardened;
use crate::store::BackgroundRow;

/// The most watch checks one pass runs. Each check may take five minutes, so a store full of watches must not turn one
/// pass into unbounded command time; the pass starts with the watches whose newest claim is oldest, so the ones it does
/// not reach come first on the next pass.
#[cfg(not(test))]
pub(in crate::crew) const WATCH_CHECKS_PER_PASS: usize = 64;
/// The watch-check cap in tests, small enough that a test needs only a few real crews.
#[cfg(test)]
pub(in crate::crew) const WATCH_CHECKS_PER_PASS: usize = 3;

impl Core {
    /// The file triggers that have no crew (decision 5): nothing starts, nothing is adopted, and the most one earns is
    /// one diagnostic line that no screen shows. Only projects that already hold an enabled background crew are read: a project
    /// with no enabled crew is never observed, so its file starts nothing on its own. The file is read from the project's
    /// committed HEAD, its names are parser-checked data, and they never leave this diagnostic.
    pub(super) async fn crew_background_file_tick(self: &Arc<Self>) {
        let projects = self.store.list_projects().unwrap_or_else(|error| {
            tracing::warn!(%error, "the projects could not be read for the background file pass");
            Vec::new()
        });
        for project in projects {
            let (crews, _) = match self.store.background_crews_page(
                Some(&project.id),
                crate::store::BACKGROUND_PER_PROJECT_MAX,
                0,
            ) {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(%error, project = %project.id, "could not read background crews for file pass");
                    continue;
                }
            };
            if !crews.iter().any(|crew| crew.enabled) {
                continue;
            }
            let root = Path::new(&project.path);
            let Ok(policy) = git_hardened(root, &["show", "HEAD:.orbyn/crew.json"]).await else {
                continue;
            };
            let policy = String::from_utf8_lossy(&policy).trim().to_owned();
            let defs = match triggers::parse_and_validate(&policy) {
                Ok(defs) => defs,
                // A file with problems is not policy: nothing starts from it either way, and its problems are the
                // parser's to report, not this listener's.
                Err(_) => continue,
            };
            for def in defs {
                if !crews.iter().any(|crew| matches(&def, crew)) {
                    tracing::debug!(
                        project = %project.name,
                        trigger = %def.name,
                        "found in .orbyn/crew.json, no matching crew"
                    );
                }
            }
        }
    }

    /// The watch timer: each enabled `watch` crew's stored command runs once per `every_hours` bucket, in the project's
    /// checkout, for at most five minutes (`crew::watch`). The bucket is claimed before the command runs, so a repeat of the
    /// same bucket checks nothing again and a crash mid-check does not repeat it; a bucket at or before the newest claimed one
    /// never runs, so a clock that moves back checks nothing. A crew that is off is never looked at and spends no claim. A check
    /// writes its own state and history and only starts a run (through `crew_background_start`, with the event in the held
    /// row's key) when a result turns failing with `on_failing` = `template`; a start that is refused is audited like the other
    /// listeners' refusals and leaves the Needs you row raised. Nothing here calls a model. This tick runs last in a pass,
    /// after the other listeners and the file triggers; its checks run one after another, bounded per check by the five-minute
    /// cap and per pass by `WATCH_CHECKS_PER_PASS` (64). The crews run oldest claim first, so a pass that reaches the cap stops
    /// without claiming the rest and the next pass starts with those watches; a crew skipped before its bucket is claimed
    /// (off, not due, unreadable) costs no check.
    pub(super) async fn crew_background_watch_tick(
        self: &Arc<Self>,
        now: i64,
        stop: &CancellationToken,
    ) {
        let crews = self
            .store
            .background_crews_of_kind("watch")
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "the watch crews could not be read");
                Vec::new()
            });
        // The newest claimed bucket orders the pass: oldest first, and a watch never claimed before any claimed one. A
        // pass that stops at the cap therefore leaves the watches it did not reach at the front of the next pass. This read
        // is only for that order; the bucket is read again just before the claim.
        let mut crews: Vec<(Option<i64>, BackgroundRow)> = crews
            .into_iter()
            .filter(|crew| crew.enabled)
            .map(|crew| {
                let newest = self.store.latest_watch_bucket(&crew.id).unwrap_or_default();
                (newest, crew)
            })
            .collect();
        crews.sort_by_key(|(newest, _)| *newest);
        let mut checks = 0usize;
        for (_, listed) in crews {
            if stop.is_cancelled() {
                return;
            }
            if checks >= WATCH_CHECKS_PER_PASS {
                tracing::debug!(
                    checks,
                    "the watch checks for this pass are done; the rest come first on the next pass"
                );
                break;
            }
            // The list was read before earlier checks of this pass, which may have taken minutes: read the crew again, so a watch
            // the person turned off, changed or deleted in the meantime is not claimed or run on the old row.
            let crew = match self.background_row(&listed.id) {
                Ok(crew) if crew.enabled && crew.trigger_kind == "watch" => crew,
                Ok(_) => continue,
                Err(error) => {
                    tracing::warn!(%error, crew = %listed.id, "a watch crew could not be read again; nothing checked");
                    continue;
                }
            };
            let Some(hours) = every_hours(&crew) else {
                tracing::warn!(crew = %crew.id, "a watch crew has no usable every_hours; nothing checked");
                continue;
            };
            let Some(command) = crew.trigger_settings["command"].as_str() else {
                tracing::warn!(crew = %crew.id, "a watch crew has no command; nothing checked");
                continue;
            };
            let project = match self.store.project(&crew.project_id) {
                Ok(project) => project,
                Err(error) => {
                    tracing::warn!(%error, crew = %crew.id, "the watch crew's project is gone; nothing checked");
                    continue;
                }
            };
            let bucket = self.watch_window_start(now, hours);
            match self.store.latest_watch_bucket(&crew.id) {
                Ok(Some(newest)) if bucket <= newest => continue,
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, crew = %crew.id, "a watch's newest bucket could not be read");
                    continue;
                }
            }
            let identity = format!("watch:{}:{bucket}", crew.id);
            match self.store.claim_background_event(&identity) {
                Ok(true) => checks += 1,
                Ok(false) => continue,
                Err(error) => {
                    tracing::warn!(%error, crew = %crew.id, "a watch check could not be claimed");
                    continue;
                }
            }
            let check = if project.trusted {
                // A stop before the check begins skips it; a stop while it runs cancels the run, and its claimed bucket then has
                // no state row (the next bucket checks again). There is no partial write: the row is written once the check ends.
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => return,
                    check = self.watch_check(
                        Path::new(&project.path),
                        command,
                        crate::crew::watch::CHECK_LIMIT,
                    ) => check,
                }
            } else {
                WatchCheck::could_not_run(CouldNotRun::Untrusted)
            };
            let at = now;
            if let Err(error) = self
                .record_watch_check(&crew, &crate::crew::watch::event_key(bucket), check, at)
                .await
            {
                tracing::warn!(%error, crew = %crew.id, "a watch check could not be recorded");
            }
        }
    }
}

/// Whether a file trigger and a stored crew are the same crew: the names read equal once case and spacing are
/// ignored, and the crew's kind is one the trigger can start (a `manual` trigger matches any kind Run now can start).
fn matches(def: &TriggerDef, crew: &BackgroundRow) -> bool {
    triggers::normalized(&def.name) == triggers::normalized(&crew.name)
        && match def.kind {
            TriggerKind::CiFailed => crew.trigger_kind == "ci_failure",
            TriggerKind::Schedule => crew.trigger_kind == "schedule",
            TriggerKind::Manual => matches!(crew.trigger_kind.as_str(), "ci_failure" | "schedule"),
        }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use orbyn_contracts as wire;
    use serde_json::json;

    use crate::crew::tests::support::harness::{Turn, world};

    #[tokio::test]
    async fn fresh_ci_crew_skips_disabled_retargeted_or_deleted_rows() {
        let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
        let project_id = w.core.store.thread(&w.lead).unwrap().project_id;
        let body: wire::BackgroundCrewCreate = serde_json::from_value(json!({
            "project_id": project_id,
            "name": "ci-watch",
            "template": "fix_failing_ci",
            "trigger": { "kind": "ci_failure", "branch": "main" },
            "budget": { "turns": 10, "minutes": 30 },
            "daily": { "runs": 100, "turns": 1000 },
            "utc_offset_minutes": 0
        }))
        .unwrap();
        let created = w.core.background_create(&body).await.unwrap();
        w.core.background_set_enabled(&created.id, true).unwrap();

        assert!(w.core.fresh_ci_crew(&created.id, "main").is_some());
        assert!(w.core.fresh_ci_crew(&created.id, "release").is_none());

        w.core.background_set_enabled(&created.id, false).unwrap();
        assert!(w.core.fresh_ci_crew(&created.id, "main").is_none());

        w.core.background_set_enabled(&created.id, true).unwrap();
        w.core.background_delete(&created.id).unwrap();
        assert!(w.core.fresh_ci_crew(&created.id, "main").is_none());
    }
}
