//! Persisted Crew thread bots read as a compiled Kernel query (`crew.thread_bots.read.v1`).
//!
//! Narrow read-only [`ThreadBotsReader`] scoped to one thread; never reads `ThreadChannelService`
//! live locks, enqueues wakes, or exposes write handles.

use std::collections::HashMap;

use orbyn_contracts::{
    BotFaceStyle, BotSessionState, CrewGlobalSettings, DelegatedBotSummary, ProjectCrewProfile,
    Run, RunState, Thread,
};

use super::{
    is_newer_worker_candidate, parse_crew_subagent_bot_id, resolve_persisted_bot_identity,
};
use crate::crew::guard::redact;
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, CallCancel, HOST_API, KernelPluginDescriptor, QueryHandler, ReadQuery,
    RegistryBuilder, RequestScope, ScopeKind, ScopedReader,
};
use crate::store::Store;

pub(crate) const QUERY_KEY: &str = "crew.thread_bots.read.v1";

pub(crate) struct ThreadBotsReader<'a> {
    store: &'a Store,
    scope: RequestScope<'a>,
}

impl<'a> ThreadBotsReader<'a> {
    pub(crate) fn for_thread(store: &'a Store, thread_id: &'a str) -> Result<Self> {
        let scope = RequestScope::thread(thread_id)?;
        Ok(Self { store, scope })
    }
    pub(crate) fn thread_id(&self) -> &'a str {
        self.scope.id()
    }
    pub(super) fn child_threads(&self) -> Result<Vec<String>> {
        self.store.child_threads(self.scope.id())
    }
    pub(super) fn thread(&self, id: &str) -> Result<Thread> {
        self.store.thread(id)
    }
    pub(super) fn latest_run(&self, thread_id: &str) -> Result<Option<Run>> {
        self.store.latest_run(thread_id)
    }
    pub(super) fn profile(&self, project_id: &str) -> Result<Option<ProjectCrewProfile>> {
        self.store.project_crew_profile(project_id)
    }
    pub(super) fn global_settings(&self) -> Result<CrewGlobalSettings> {
        self.store.crew_global_settings()
    }
}

impl<'a> ScopedReader<'a> for ThreadBotsReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}

pub(crate) struct ThreadBotsReadQuery;

impl ReadQuery for ThreadBotsReadQuery {
    const KEY: &'static str = QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Thread;
    type Input = ();
    type Output = Vec<DelegatedBotSummary>;
    type Reader<'a> = ThreadBotsReader<'a>;
}

pub(crate) const THREAD_BOTS_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.crew.thread-bots",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Thread,
    provides: QUERY_KEY,
    requires: &[],
    client_view: None,
};

#[cfg(test)]
pub(super) type ThreadBotsLoader =
    fn(&ThreadBotsReader<'_>, CallCancel<'_>) -> Result<Vec<DelegatedBotSummary>>;

struct ThreadBotsHandler {
    #[cfg(test)]
    load: ThreadBotsLoader,
}

impl QueryHandler<ThreadBotsReadQuery> for ThreadBotsHandler {
    fn read(&self, call: Call<'_, ThreadBotsReadQuery>) -> Result<Vec<DelegatedBotSummary>> {
        #[cfg(test)]
        return (self.load)(&call.reader, call.cancel);
        #[cfg(not(test))]
        load_persisted_channel_bots(&call.reader, call.cancel)
    }
}

fn check_cancelled(cancel: CallCancel<'_>) -> Result<()> {
    if cancel.is_cancelled() {
        return Err(CoreError::Internal("thread bots read cancelled".into()));
    }
    Ok(())
}

fn bot_status(
    child: &Thread,
    latest: Option<&Run>,
) -> (BotSessionState, &'static str, Option<String>) {
    let err = latest
        .and_then(|r| r.error.as_deref())
        .map(redact)
        .filter(|s| !s.trim().is_empty());
    if let Some(run) = child.active_run.as_ref() {
        return match run.state {
            RunState::AwaitingApproval => (BotSessionState::Paused, "Waiting on approval", None),
            RunState::Admitted => (BotSessionState::Queued, "Queued", None),
            RunState::Starting => (BotSessionState::Acquiring, "Starting", None),
            _ => (BotSessionState::Executing, "Working", None),
        };
    }
    match child.last_run_state.or_else(|| latest.map(|r| r.state)) {
        Some(RunState::Completed) => (BotSessionState::Dormant, "Done", None),
        Some(RunState::Failed) => (BotSessionState::Dormant, "Failed", err),
        Some(RunState::Cancelled | RunState::Interrupted) => {
            (BotSessionState::Dormant, "Stopped", err)
        }
        _ => (BotSessionState::Dormant, "Idle", None),
    }
}

pub(super) fn load_persisted_channel_bots(
    reader: &ThreadBotsReader<'_>,
    cancel: CallCancel<'_>,
) -> Result<Vec<DelegatedBotSummary>> {
    check_cancelled(cancel)?;
    let child_ids = reader.child_threads()?;
    if child_ids.is_empty() {
        return Ok(Vec::new());
    }
    check_cancelled(cancel)?;
    let parent_pid = reader.thread(reader.thread_id()).ok().map(|t| t.project_id);
    check_cancelled(cancel)?;
    let proj_roster = parent_pid
        .filter(|pid| !pid.trim().is_empty())
        .and_then(|pid| reader.profile(&pid).ok().flatten())
        .map_or_else(Vec::new, |p| p.roster);
    check_cancelled(cancel)?;
    let (default_style, global_roster) = reader
        .global_settings()
        .map_or((BotFaceStyle::Mochi, Vec::new()), |g| {
            (g.default_face_style, g.default_roster)
        });
    let mut best_by_key: HashMap<String, (String, Thread)> = HashMap::new();
    for child_id in child_ids {
        check_cancelled(cancel)?;
        let Ok(child) = reader.thread(&child_id) else {
            continue;
        };
        if let Some(l) = &child.lifecycle
            && l.archived_at.is_some()
        {
            continue;
        }
        let Some(raw_id) = parse_crew_subagent_bot_id(&child.title) else {
            continue;
        };
        let key = raw_id.to_ascii_lowercase();
        if best_by_key
            .get(&key)
            .is_none_or(|(_, cur)| is_newer_worker_candidate(&child, cur))
        {
            best_by_key.insert(key, (raw_id, child));
        }
    }
    let mut summaries = Vec::with_capacity(best_by_key.len());
    for (_, (raw_id, child)) in best_by_key {
        check_cancelled(cancel)?;
        let (bot_id, bot_name, role, face_shape, face_style, face_color) =
            resolve_persisted_bot_identity(&raw_id, &proj_roster, &global_roster, default_style);
        let latest_run = reader.latest_run(&child.id).ok().flatten();
        let (state, status_label, last_error) = bot_status(&child, latest_run.as_ref());
        summaries.push(DelegatedBotSummary {
            thread_id: reader.thread_id().to_owned(),
            bot_id,
            bot_name,
            role,
            face_shape,
            face_style,
            face_color,
            state,
            status_label: status_label.to_owned(),
            active_task_id: None,
            queue_depth: 0,
            worker_thread_id: Some(child.id),
            worktree: child.worktree.map(|w| w.branch),
            owned_paths: Vec::new(),
            context_percent: None,
            active_tool_calls: Vec::new(),
            last_error,
            last_summary: None,
            subagents: None,
            helpers: Vec::new(),
        });
    }
    Ok(summaries)
}

pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<ThreadBotsReadQuery>(THREAD_BOTS_PLUGIN, |_deps| {
        Ok(Box::new(ThreadBotsHandler {
            #[cfg(test)]
            load: load_persisted_channel_bots,
        }) as Box<dyn QueryHandler<ThreadBotsReadQuery>>)
    })
}

#[cfg(test)]
pub(super) fn register_kernel_with_loader(
    builder: &mut RegistryBuilder,
    load: ThreadBotsLoader,
) -> BuildResult<()> {
    builder.register_query::<ThreadBotsReadQuery>(THREAD_BOTS_PLUGIN, move |_deps| {
        Ok(Box::new(ThreadBotsHandler { load }) as Box<dyn QueryHandler<ThreadBotsReadQuery>>)
    })
}
