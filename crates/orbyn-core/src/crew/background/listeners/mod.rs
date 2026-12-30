//! The background events that start a run without a person pressing anything (docs/crew/background-engine-start.md,
//! PR 3: the `schedule` timer and the `ci_failed` watch; KC6's `watch` timer; KC7: the `issue_label` listener and the
//! `dependency_update` tick). One owned future, like `run_crew_merge_watch`: the service opts in behind the Crew Preview
//! flag and awaits it on shutdown; there is no spawned child and no OS schedule. Every firing goes through the same start
//! as Run now (`crew_background_start`), with the event in the start's `PausedTrigger` key instead of `:manual`, and is
//! deduplicated by an event key that is kept in the store, so a repeat of the same firing starts nothing new and
//! nothing is retried on a timer. At most one start is attempted per crew per pass, only enabled crews are read from
//! the forge or the tracker or claimed, and a pass runs only when the service sets an interval. Each pass reads at
//! most 64 issue-label crews and separately 64 dependency-update crews from its rotation, like the 64 CI crews, so a
//! store full of crews cannot turn one pass into unbounded tracker traffic.
//!
//! **What is watched.** A stored crew is the authority: the schedule timer reads each `schedule` crew's `every_hours`,
//! the CI watch reads each `ci_failure` crew's branch (its setting, else the project's default) and its optional
//! workflow filter, the watch timer reads each `watch` crew's `every_hours` and runs its stored command (`crew::watch`),
//! and the issue-label listener reads the open issues in the project's tracker scope that carry the
//! crew's stored `label`. GitHub answers a label event feed, so a label removed and added again fires once: an
//! issue-label crew starts with a baseline there too, claiming every event on its first pass and starting nothing.
//! Every other tracker keeps the label-set proxy: its first pass claims the matching issues (every page, up to ten
//! pages of 100) and starts nothing; a baseline that could not read every page is not kept and starts again on the next
//! pass. Only a later label-set change (while the crew's label is present) is a new event there, and a removal and
//! re-add that returns the issue to a label set already claimed is not (those readers give no per-label event time).
//! Re-enabling a crew does not baseline again, so labels added
//! while it was off fire once per pass, unless the issue's label set was already claimed. A project is read only through the one tracker reader that can answer for it (the connected
//! tracker its origin remote names; Linear names no project and answers none), so a project with no reader, an
//! untrusted folder and a crew that is off spend no event and start nothing. A `dependency_update` crew reads its
//! project's tracker for dependency or advisory updates: GitHub answers from its open Dependabot alerts (up to 10 pages of
//! 100) and every other tracker answers [`DependencyFeed::Cannot`], so those spend no event and start nothing. A crew
//! baselines on its first pass that gets a feed: every update it selects is claimed and nothing starts, so alerts that
//! were already open are never replayed; only a later unclaimed update starts a run. The start seam still refuses what
//! Run now cannot start with a plain reason. A trigger declared in a project's
//! `.orbyn/crew.json` that has no stored crew is ignored: nothing starts, nothing is adopted, and the most it earns is
//! a diagnostic line ("found in .orbyn/crew.json, no matching crew") that no screen shows.
//!
//! **Event text never reaches a prompt (decision 6).** The only fields read from outside are: a check's name and state
//! at a head commit, the head commit's sha, a tracker issue's scope and key, its labels, a label event's id, the key of
//! a dependency update, and a `.orbyn/crew.json` trigger's name and kind. Each of them only *selects* what to
//! start: a name is compared with the crew's stored workflow filter, a sha decides which head is watched, a label
//! decides which issue a crew watches, a file trigger's name decides only whether a diagnostic line is worth writing.
//! They appear in the claim identity (the issue's raw scope and key, and hashes of its label, label set or event id), the
//! `PausedTrigger` key (hashes only, one event per issue, label and label set, or per head and failing check) and a
//! diagnostic log, and never in the brief, the worker's
//! prompt or any other text a model reads, which `crew_background_start` keeps code-owned. A check's output, an
//! issue's title and body and a tracker's update text are never read.

use std::collections::BTreeMap;

mod file_watch;
mod issues;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::app::Core;
use crate::crew::background::{EVERY_HOURS_MAX, window_start};
use crate::crew::background_start::RUN_IN_PROGRESS;
use crate::error::{CoreError, Result};
use crate::source_control::forge::crew::{
    CrewCheckState, CrewRepository, crew_base, crew_head_checks,
};
use crate::source_control::git::{git, git_hardened, text};
use crate::store::BackgroundRow;
#[cfg(test)]
pub(in crate::crew) use file_watch::WATCH_CHECKS_PER_PASS;
pub(in crate::crew) use issues::event_tag;
#[cfg(test)]
pub(in crate::crew) use issues::label_set_tag;

/// The most CI crews one tick observes, so a store full of crews cannot turn a tick into unbounded forge traffic.
/// Each pass watches this many enabled crews from a rotating start, so every crew is reached over a few passes.
const CI_CREWS_MAX: usize = 64;

/// The most minutes a schedule may be told apart, as hours: the same bound the stored crew already has.
const HOURS_MAX: u32 = EVERY_HOURS_MAX;

fn resolve_background_watch_interval(config: &crate::app::CoreConfig) -> Result<Option<Duration>> {
    #[cfg(any(test, debug_assertions))]
    if let Some(dev) = config.dev_background_watch_interval {
        if !(Duration::from_millis(50)..=Duration::from_secs(86400)).contains(&dev) {
            return Err(CoreError::Invalid(
                "Dev background watch interval must be 50ms to 24 hours".into(),
            ));
        }
        return Ok(Some(dev));
    }
    let Some(every) = config.crew_background_watch_interval else {
        return Ok(None);
    };
    if !(Duration::from_secs(60)..=Duration::from_secs(86400)).contains(&every) {
        return Err(CoreError::Invalid(
            "Background watch interval must be 60 seconds to 24 hours".into(),
        ));
    }
    Ok(Some(every))
}

impl Core {
    /// One owned future, with no spawned children or OS schedule: the schedule timer, the CI-failure watch and the
    /// issue-reader listeners together. The service opts in with an interval (the Crew Preview flag and an interval of
    /// 60s to 24h) and awaits it on shutdown. With no interval there is no pass at all, not even at startup: the future
    /// returns at once. With one, a pass runs at startup so a schedule that is already due is not missed, then once per
    /// interval.
    ///
    /// A stop is only looked at between firings, never inside one: a firing is a claim followed by a start, and a start
    /// that was cut short could leave a run with no task. A run a crash leaves like that is settled by the recovery that
    /// runs when the core opens (`recover_background_starts`).
    pub async fn run_crew_background_listeners(
        self: &Arc<Self>,
        stop: CancellationToken,
    ) -> Result<()> {
        if !self.crew_enabled() {
            return Ok(());
        }
        let Some(every) = resolve_background_watch_interval(&self.config)? else {
            return Ok(());
        };
        if stop.is_cancelled() {
            return Ok(());
        }
        let stagger = if cfg!(test) {
            Duration::ZERO
        } else {
            (every / 2).min(Duration::from_secs(20))
        };
        if !stagger.is_zero() {
            tokio::select! {
                biased;
                _ = stop.cancelled() => return Ok(()),
                () = tokio::time::sleep(stagger) => {}
            }
        }
        let mut rotation = 0usize;
        self.crew_background_listeners_pass(crate::util::unix_now(), rotation, &stop)
            .await?;
        let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = stop.cancelled() => return Ok(()),
                _ = timer.tick() => {}
            }
            rotation = rotation.wrapping_add(CI_CREWS_MAX);
            self.crew_background_listeners_pass(crate::util::unix_now(), rotation, &stop)
                .await?;
        }
    }

    /// One pass of every listener with nothing to stop it and no rotation: the schedules that are due, the CI failures
    /// at the heads the crews watch, the labelled issues and dependency updates the readers report, and the file
    /// triggers that have no crew.
    #[cfg(test)]
    pub(crate) async fn crew_background_listeners_tick(self: &Arc<Self>, now: i64) -> Result<()> {
        self.crew_background_listeners_pass(now, 0, &CancellationToken::new())
            .await
    }

    /// One pass of the listeners: the schedule timer, the CI-failure watch, the issue-label and dependency-update ticks, the
    /// file triggers and the watch timer, in that order. A pass never fails on one crew's trouble: each item is logged and the
    /// pass goes on, so one unreadable forge, tracker or project cannot stop the other events. The ticks run one after another,
    /// so a slow watch command can hold the pass: each check is bounded by its five-minute cap, and the watch timer runs only
    /// `WATCH_CHECKS_PER_PASS` checks per pass. `rotation` moves which crews are watched or read when there are more than
    /// `CI_CREWS_MAX` CI crews or `ISSUE_CREWS_MAX` issue-reader crews. `stop` is checked between firings only, and the tracker
    /// reads are raced against it too.
    pub(crate) async fn crew_background_listeners_pass(
        self: &Arc<Self>,
        now: i64,
        rotation: usize,
        stop: &CancellationToken,
    ) -> Result<()> {
        self.crew_background_schedule_tick(now, stop).await;
        if stop.is_cancelled() {
            return Ok(());
        }
        self.crew_background_ci_tick(rotation, stop).await;
        if stop.is_cancelled() {
            return Ok(());
        }
        self.crew_background_issue_label_tick(rotation, stop).await;
        if stop.is_cancelled() {
            return Ok(());
        }
        self.crew_background_dependency_update_tick(rotation, stop)
            .await;
        if stop.is_cancelled() {
            return Ok(());
        }
        // The file pass reads committed files of projects that already hold a crew and starts nothing; it runs before the watch
        // tick, which may take minutes.
        self.crew_background_file_tick().await;
        if stop.is_cancelled() {
            return Ok(());
        }
        // Last: a watch's command runs in the project and may take minutes, so it must not delay the other events in this
        // pass. Its own bucket claim keeps the next pass from repeating it.
        self.crew_background_watch_tick(now, stop).await;
        if stop.is_cancelled() {
            return Ok(());
        }
        self.crew_background_autonomous_maintenance_tick(now, stop)
            .await;
        Ok(())
    }

    /// The schedule timer: each enabled `schedule` crew fires once per `every_hours` window of `now`. A window is named by
    /// its start in unix seconds, counted from the epoch, so it is stable across a restart and comparable across intervals,
    /// and the claims say which windows have fired: a start at or before the newest one claimed for the crew never fires, so a
    /// clock that moves back starts nothing and a person who changes `every_hours` is never held back by the old interval's
    /// claims. A crew that is off is not looked at, so a window is not spent on it.
    async fn crew_background_schedule_tick(self: &Arc<Self>, now: i64, stop: &CancellationToken) {
        let crews = self
            .store
            .background_crews_of_kind("schedule")
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "the schedule crews could not be read");
                Vec::new()
            });
        for crew in crews.into_iter().filter(|crew| crew.enabled) {
            if stop.is_cancelled() {
                return;
            }
            let Some(hours) = every_hours(&crew) else {
                tracing::warn!(crew = %crew.id, "a schedule crew has no usable every_hours; nothing fired");
                continue;
            };
            let start = window_start(now, hours);
            match self.store.latest_schedule_bucket(&crew.id) {
                Ok(Some(newest)) if start <= newest => continue,
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, crew = %crew.id, "a schedule's newest window start could not be read");
                    continue;
                }
            }
            let identity = format!("schedule:{}:{start}", crew.id);
            match self.store.claim_background_event(&identity) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    tracing::warn!(%error, crew = %crew.id, "a schedule firing could not be claimed");
                    continue;
                }
            }
            self.fire_background_event(&crew.id, "schedule", &format!("schedule:{start}"))
                .await;
        }
    }

    /// The CI watch: a failed check run at the head of the branch each enabled `ci_failure` crew watches, narrowed by
    /// the crew's optional workflow filter. One read per project and branch, however many crews watch it. A crew that
    /// is off is dropped before any forge read or claim. At most one start is attempted per crew per pass, so a head
    /// with many failing checks does not fire many starts at once (the others stay unclaimed for a later pass). The
    /// check's name only selects: it is compared with the stored filter and a short hash of it goes into the claim
    /// and the firing's key; the name itself never reaches the brief, a prompt, a held row or the audit.
    async fn crew_background_ci_tick(self: &Arc<Self>, rotation: usize, stop: &CancellationToken) {
        let crews = self
            .store
            .background_crews_of_kind("ci_failure")
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "the CI crews could not be read");
                Vec::new()
            });
        let crews: Vec<BackgroundRow> = crews.into_iter().filter(|crew| crew.enabled).collect();
        if crews.len() > CI_CREWS_MAX {
            tracing::warn!(
                crews = crews.len(),
                watched = CI_CREWS_MAX,
                "more CI crews than one pass watches; this pass watches {CI_CREWS_MAX} and the rest come around on the next passes"
            );
        }
        let mut branches: BTreeMap<(String, String), Vec<BackgroundRow>> = BTreeMap::new();
        for crew in window(crews, rotation, CI_CREWS_MAX) {
            let Ok(project) = self.store.project(&crew.project_id) else {
                tracing::warn!(crew = %crew.id, "the CI crew's project is gone; nothing fired");
                continue;
            };
            if !project.trusted {
                tracing::debug!(crew = %crew.id, "the CI crew's project is not trusted; nothing fired");
                continue;
            }
            let branch = match crew.trigger_settings["branch"].as_str().map(str::to_owned) {
                Some(branch) => branch,
                None => match default_branch(Path::new(&project.path)).await {
                    Some(branch) => branch,
                    None => {
                        tracing::debug!(crew = %crew.id, "the CI crew's branch could not be told; nothing fired");
                        continue;
                    }
                },
            };
            branches
                .entry((crew.project_id.clone(), branch))
                .or_default()
                .push(crew);
        }
        for ((project_id, branch), watching) in branches {
            if stop.is_cancelled() {
                return;
            }
            let Ok(project) = self.store.project(&project_id) else {
                continue;
            };
            let root = Path::new(&project.path);
            let remote = match git(root, &["remote", "get-url", "origin"]).await {
                Ok(remote) => text(&remote),
                Err(error) => {
                    tracing::debug!(%error, project = %project.name, "no origin remote to watch CI on");
                    continue;
                }
            };
            let Ok(context) = CrewRepository::for_checkout(root, &remote).await else {
                tracing::debug!(project = %project.name, "the origin remote is not a forge Orbyn can read CI from");
                continue;
            };
            // The forge reads come before any claim, so a stop that cuts one short leaves nothing claimed.
            let head = tokio::select! {
                biased;
                _ = stop.cancelled() => return,
                head = crew_base(&context, root, &branch) => match head {
                    Ok(head) => head,
                    Err(error) => {
                        tracing::debug!(%error, project = %project.name, branch = %branch, "the watched branch could not be read");
                        continue;
                    }
                },
            };
            let checks = tokio::select! {
                biased;
                _ = stop.cancelled() => return,
                checks = crew_head_checks(&context, root, &head) => match checks {
                    Ok(checks) => checks,
                    Err(error) => {
                        tracing::debug!(%error, project = %project.name, "the head's checks could not be read");
                        continue;
                    }
                },
            };
            for listed in watching {
                // Re-read the crew after git/forge I/O so a crew disabled, deleted, or
                // reconfigured meanwhile is not claimed on a stale row.
                let Some(crew) = self.fresh_ci_crew(&listed.id, &branch) else {
                    continue;
                };
                let Some(failed) = failed_for(&crew, &checks, &head) else {
                    continue;
                };
                for name in failed {
                    // Between firings only: nothing is claimed that is not then started.
                    if stop.is_cancelled() {
                        return;
                    }
                    // One event per head and failing check (docs/crew/background-engine-start.md, section 2), so two
                    // different failed checks at one head are two events, and the same one twice is one. The check's
                    // name is outside text: only a short hash of it is kept, in the claim and the key.
                    let tag = event_tag(&name);
                    let identity = format!("ci:{}:{head}:{tag}", crew.id);
                    match self.store.claim_background_event(&identity) {
                        Ok(true) => {}
                        Ok(false) => continue,
                        Err(error) => {
                            tracing::warn!(%error, crew = %crew.id, "a CI firing could not be claimed");
                            continue;
                        }
                    }
                    self.fire_background_event(&crew.id, "ci", &format!("ci:{head}:{tag}"))
                        .await;
                    // One start attempt per crew per pass.
                    break;
                }
            }
        }
    }
}

impl Core {
    pub(in crate::crew) fn fresh_ci_crew(
        &self,
        id: &str,
        watched_branch: &str,
    ) -> Option<BackgroundRow> {
        let crew = match self.background_row(id) {
            Ok(crew) if crew.enabled && crew.trigger_kind == "ci_failure" => crew,
            Ok(_) => return None,
            Err(error) => {
                tracing::debug!(%error, crew = %id, "a CI crew could not be read again; nothing fired");
                return None;
            }
        };
        if crew
            .trigger_settings
            .get("branch")
            .and_then(|v| v.as_str())
            .is_some_and(|configured| configured != watched_branch)
        {
            return None;
        }
        Some(crew)
    }

    /// Starts one run for a firing whose claim is already kept, and says in one line how it went. A refusal is the
    /// start seam's plain reason (a crew that is off, a run already running, no engine, an untrusted folder, review
    /// capacity, the daily budget) and is never retried by this listener: the claim stays, and the next firing is a
    /// new event. A refusal also writes one code-owned audit row (`crew.background.listener.refused`, the crew, the
    /// listener and a fixed category), so it reads beside the crew rather than only in a log. The start's actor is
    /// the constant `LISTENER_ACTOR`, never event text, and the start is never cancelled once it has begun. Answers
    /// whether a run started, or the fixed code of the refusal, which the watch timer records on the change it fired for.
    pub(in crate::crew) async fn fire_background_event(
        self: &Arc<Self>,
        crew: &str,
        listener: &str,
        event: &str,
    ) -> Fired {
        match self
            .crew_background_start(crew, event, LISTENER_ACTOR)
            .await
        {
            Ok(run) => {
                tracing::info!(crew = %crew, run = %run.id, "a background event started a run");
                Fired::Started(run.id)
            }
            Err(error) => {
                let message = error.public_message();
                if message.starts_with("daily budget spent:") {
                    tracing::info!(crew = %crew, "a background event stopped cleanly: {message}");
                } else {
                    tracing::warn!(crew = %crew, "a background event was refused: {message}");
                }
                let reason = refusal_reason(&error);
                if let Err(audit) = self
                    .store
                    .audit_background_listener_refusal(crew, listener, reason)
                {
                    tracing::warn!(%audit, crew = %crew, "a refused background firing could not be audited");
                }
                Fired::Refused(reason)
            }
        }
    }

    /// The start of the window `now` falls in for a watch of `hours`. A debug build started with
    /// `ORBYN_CREW_WATCH_WINDOW_SECS` uses that many seconds instead; a release build always uses `hours`.
    pub(crate) fn watch_window_start(&self, now: i64, hours: u32) -> i64 {
        #[cfg(debug_assertions)]
        if let Some(secs) = self.config.crew_watch_window_secs {
            return crate::crew::background::window_start_secs(now, secs);
        }
        window_start(now, hours)
    }
}

/// The audit actor of every listener start: code-owned, never event text.
const LISTENER_ACTOR: &str = "crew";

/// How a listener's firing ended: a run started, or the fixed code of the refusal. One of the seven codes
/// [`crate::crew::watch::refusal_sentence`] writes a sentence for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::crew) enum Fired {
    /// A run started, with its id.
    Started(String),
    Refused(&'static str),
}

impl Fired {
    /// Whether a run started. A caller that only cares about that, like every listener but the watch timer, reads this.
    pub(in crate::crew) fn is_started(&self) -> bool {
        matches!(self, Self::Started(_))
    }

    /// The id of the run that started, when one did.
    pub(in crate::crew) fn run_id(&self) -> Option<&str> {
        match self {
            Self::Started(id) => Some(id),
            Self::Refused(_) => None,
        }
    }

    /// The fixed refusal code, when nothing started.
    pub(in crate::crew) fn refusal_code(&self) -> Option<&'static str> {
        match self {
            Self::Started(_) => None,
            Self::Refused(code) => Some(code),
        }
    }
}

/// A fixed word for why a start was refused. Never the refusal's own text, which may name a crew or a path.
pub(super) fn refusal_reason(error: &CoreError) -> &'static str {
    match error {
        CoreError::DiskLow(_) => "disk_low",
        CoreError::FolderUntrusted
        | CoreError::FolderUntrustedInit
        | CoreError::FolderUntrustedFiles => "folder_untrusted",
        CoreError::EngineUnavailable(_) => "no_engine",
        CoreError::RunsActive => "run_in_progress",
        CoreError::PolicyDenied(why) if why == RUN_IN_PROGRESS => "run_in_progress",
        CoreError::PolicyDenied(_) => "not_allowed",
        CoreError::NotFound(_) => "crew_gone",
        _ => "refused",
    }
}

pub(super) fn window<T>(mut items: Vec<T>, rotation: usize, max: usize) -> Vec<T> {
    let len = items.len();
    if len <= max {
        return items;
    }
    items.rotate_left(rotation % len);
    items.truncate(max);
    items
}

/// The window, for the crew tests.
#[cfg(test)]
pub(in crate::crew) fn window_for_test<T>(items: Vec<T>, rotation: usize, max: usize) -> Vec<T> {
    window(items, rotation, max)
}

/// A schedule crew's `every_hours`, within the bounds the stored crew already promises.
pub(super) fn every_hours(crew: &BackgroundRow) -> Option<u32> {
    crew.trigger_settings["every_hours"]
        .as_u64()
        .and_then(|hours| u32::try_from(hours).ok())
        .filter(|hours| (1..=HOURS_MAX).contains(hours))
}

/// The names of the failed checks at `head` this crew fires on: every failure when its settings name no workflow,
/// only the named one when they do. The names are outside data and are returned only to be claimed, never to be said.
fn failed_for(
    crew: &BackgroundRow,
    checks: &[crate::source_control::forge::crew::CrewCheckReceipt],
    head: &str,
) -> Option<Vec<String>> {
    let watch = crew.trigger_settings["workflow"].as_str();
    let failed: Vec<String> = checks
        .iter()
        .filter(|check| {
            check.head == head
                && check.state == CrewCheckState::Failed
                && watch.is_none_or(|named| named == check.name)
        })
        .map(|check| check.name.clone())
        .collect();
    let mut failed = failed;
    failed.sort();
    failed.dedup();
    (!failed.is_empty()).then_some(failed)
}

/// The branch a CI crew watches when its settings name none: what the checkout's `origin` points at first
/// (`origin/HEAD`, else `origin/main`, `origin/master` or `origin/trunk`), else the checkout's own branch. `None`
/// when none can be told.
async fn default_branch(root: &Path) -> Option<String> {
    if let Ok(head) = git_hardened(
        root,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    )
    .await
    {
        let named = String::from_utf8_lossy(&head).trim().to_owned();
        if let Some(branch) = named.strip_prefix("origin/")
            && !branch.is_empty()
            && branch != "HEAD"
        {
            return Some(branch.to_owned());
        }
    }
    for guess in ["main", "master", "trunk"] {
        let remote = format!("origin/{guess}");
        if git_hardened(root, &["rev-parse", "--verify", "--quiet", &remote])
            .await
            .is_ok()
        {
            return Some(guess.to_owned());
        }
    }
    if let Ok(head) = git_hardened(root, &["symbolic-ref", "--short", "HEAD"]).await {
        let named = String::from_utf8_lossy(&head).trim().to_owned();
        if !named.is_empty() {
            return Some(named);
        }
    }
    None
}
