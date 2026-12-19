//! Crew "needs you" device-wide inbox as a compiled Kernel query (`crew.needs_you.read.v1`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use orbyn_contracts as wire;

use super::{CAP, QUESTION_MAX, REASON_MAX, Scope, line};
use crate::crew::{autopilot::HeldWaiting, flow::scrub::Scrub, settle::UNDECIDED_CHECKS};
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, CallCancel, HOST_API, KernelPluginDescriptor, QueryHandler, ReadQuery,
    RegistryBuilder, RequestScope, ScopeKind, ScopedReader,
};
use crate::{redaction::Redactor, store as st};

pub(crate) const QUERY_KEY: &str = "crew.needs_you.read.v1";
type Opt<'a> = Option<&'a str>;

macro_rules! fwd_read {
    ($(fn $n:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => {$(
        pub(super) fn $n(&self, $($a: $t),*) -> Result<$r> { self.0.$n($($a),*) }
    )*};
}

/// Read-only store facade exposing only the queries needed by `crew_needs_you`.
pub(super) struct NeedsYouStore<'a>(&'a st::Store);
impl NeedsYouStore<'_> {
    fwd_read! {
        fn crew_could_not_stop(c: Opt<'_>, p: Opt<'_>) -> Vec<st::CouldNotStopTask>;
        fn crew_brief(id: &str) -> Option<wire::Brief>;
        fn crew_route_decisions(id: &str) -> Vec<wire::RouteDecision>;
        fn crew_worker_questions(c: Opt<'_>, p: Opt<'_>) -> Vec<st::WorkerQuestionWait>;
        fn crew_tasks_in_states(s: &[&str], c: Opt<'_>, p: Opt<'_>) -> Vec<st::NeedsYouTask>;
        fn crew_manual_checks_waiting(id: &str) -> Vec<String>;
        fn crew_waiting_merges(c: Opt<'_>, p: Opt<'_>) -> Vec<st::MergeRecord>;
        fn crew_projects_of_tasks(ids: &[String]) -> BTreeMap<String, String>;
        fn crew_waiting_merge_entries(c: Opt<'_>, p: Opt<'_>) -> Vec<st::MergeEntry>;
        fn crew_bus_questions(c: Opt<'_>, p: Opt<'_>) -> Vec<st::BusQuestionWait>;
        fn background_reviews(c: Opt<'_>, p: Opt<'_>) -> Vec<st::BackgroundReviewRow>;
        fn watch_raised(c: Opt<'_>, p: Opt<'_>) -> Vec<st::WatchRaisedRow>;
        fn crew_tasks_with_autopilot_event(k: &str, c: Opt<'_>, p: Opt<'_>) -> BTreeSet<String>;
        fn crew_needs_you_dismissals() -> Vec<st::NeedsYouDismissal>;
        fn open_crew_feature_repair_proposals(p: Opt<'_>) -> Vec<st::crew_maintenance::FeatureRepairProposal>;
    }

    pub(super) fn counterexample_escalated_findings(
        &self,
    ) -> Result<Vec<wire::CounterexampleFinding>> {
        self.0.counterexample_escalated_findings()
    }

    pub(super) fn crew_task(&self, id: &str) -> Result<Option<st::CrewTask>> {
        self.0.crew_task(id)
    }
}

/// Narrow read-only reader for device-wide `crew_needs_you` (zero `&Core`, zero write handles).
pub(crate) struct NeedsYouReader<'a> {
    pub(super) store: NeedsYouStore<'a>,
    pub(super) person: Arc<Redactor>,
    scope: RequestScope<'a>,
    held: Vec<HeldWaiting>,
    floor_gb: u64,
    library_root: Option<String>,
    now: i64,
}

impl<'a> NeedsYouReader<'a> {
    pub(crate) fn for_device(
        store: &'a st::Store,
        person: Arc<Redactor>,
        held: Vec<HeldWaiting>,
        floor_gb: u64,
        library_root: Option<String>,
        now: i64,
    ) -> Self {
        Self {
            store: NeedsYouStore(store),
            person,
            scope: RequestScope::device(),
            held,
            floor_gb,
            library_root,
            now,
        }
    }
    pub(super) fn scrub(&self, crew_id: &str) -> Result<Scrub> {
        Scrub::of_crew(self.store.0, &self.person, crew_id)
    }
    pub(super) fn held_waiting(&self, _now: i64) -> Vec<HeldWaiting> {
        self.held.clone()
    }
    pub(super) fn crew_min_free_gb(&self) -> u64 {
        self.floor_gb
    }
    pub(super) fn now(&self) -> i64 {
        self.now
    }
    pub(super) fn task_could_not_start(&self, t: &st::CrewTask) -> Result<bool> {
        let s = self.store.0;
        let idle = |r: st::CrewRun| r.last_report_run.is_none() && r.attempts == 0;
        Ok(t.state == "needs_person"
            && s.crew_run(&t.id)?.is_some_and(idle)
            && s.crew_fixes_of(&t.id)?.is_empty()
            && s.crew_evidence(&t.id)?.is_empty()
            && s.crew_gates(&t.id)?.is_empty())
    }
    pub(super) fn projects(&self) -> Result<Vec<wire::Project>> {
        let mut projects = self.store.0.list_projects()?;
        if let Some(root) = self.library_root.as_deref() {
            projects.iter_mut().for_each(|p| p.library = p.path == root);
        }
        Ok(projects)
    }
    pub(super) fn needs_you_reason(
        &self,
        task_id: &str,
        sc: &Scrub,
    ) -> Result<(Option<String>, Option<String>, bool, bool)> {
        let rows = self.store.0.crew_results(task_id)?;
        let Some(r) = rows
            .into_iter()
            .rev()
            .find(|r| r.state == wire::ResultState::NeedsPerson)
        else {
            return Ok((None, None, false, false));
        };
        let (q, hidden) = sc.marked(&r.summary, QUESTION_MAX);
        if hidden {
            return Ok((None, None, true, false));
        }
        let reason = line(sc.text(&r.summary, REASON_MAX));
        Ok((reason, line(q), false, r.summary == UNDECIDED_CHECKS))
    }
}

impl<'a> ScopedReader<'a> for NeedsYouReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}
pub(crate) struct NeedsYouReadQuery;
impl ReadQuery for NeedsYouReadQuery {
    const KEY: &'static str = QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Device;
    type Input = ();
    type Output = wire::NeedsYouList;
    type Reader<'a> = NeedsYouReader<'a>;
}
pub(crate) const NEEDS_YOU_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.crew.needs-you",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Device,
    provides: QUERY_KEY,
    requires: &[],
    client_view: None,
};
#[cfg(test)]
pub(super) type NeedsYouLoader =
    fn(&NeedsYouReader<'_>, CallCancel<'_>) -> Result<wire::NeedsYouList>;
struct NeedsYouHandler {
    #[cfg(test)]
    load: NeedsYouLoader,
}
impl QueryHandler<NeedsYouReadQuery> for NeedsYouHandler {
    fn read(&self, call: Call<'_, NeedsYouReadQuery>) -> Result<wire::NeedsYouList> {
        #[cfg(test)]
        return (self.load)(&call.reader, call.cancel);
        #[cfg(not(test))]
        load_needs_you(&call.reader, call.cancel)
    }
}
pub(super) fn check_cancelled(cancel: Option<CallCancel<'_>>) -> Result<()> {
    if cancel.is_some_and(|c| c.is_cancelled()) {
        return Err(CoreError::Internal("needs-you read cancelled".into()));
    }
    Ok(())
}
pub(super) fn load_needs_you(
    reader: &NeedsYouReader<'_>,
    cancel: CallCancel<'_>,
) -> Result<wire::NeedsYouList> {
    check_cancelled(Some(cancel))?;
    let mut items = reader.needs_you_all(Scope::Device, Some(cancel))?;
    items.truncate(CAP);
    let count = u32::try_from(items.len()).unwrap_or(u32::MAX);
    Ok(wire::NeedsYouList { count, items })
}
pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    #[cfg(test)]
    return register_kernel_with_loader(builder, load_needs_you);
    #[cfg(not(test))]
    builder.register_query::<NeedsYouReadQuery>(NEEDS_YOU_PLUGIN, |_| {
        Ok(Box::new(NeedsYouHandler {}) as Box<dyn QueryHandler<NeedsYouReadQuery>>)
    })
}
#[cfg(test)]
pub(super) fn register_kernel_with_loader(
    builder: &mut RegistryBuilder,
    load: NeedsYouLoader,
) -> BuildResult<()> {
    builder.register_query::<NeedsYouReadQuery>(NEEDS_YOU_PLUGIN, move |_| {
        Ok(Box::new(NeedsYouHandler { load }) as Box<dyn QueryHandler<NeedsYouReadQuery>>)
    })
}
