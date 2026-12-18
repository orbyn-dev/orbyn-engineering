//! Scheduled tasks and automation history as compiled Kernel read queries:
//! `automations.tasks.read.v1` and `automations.history.read.v1`.
//!
//! Both queries use `ScopeKind::Device` and a narrow read-only [`AutomationsReader`] exposing no
//! signing secrets, token digests, `claim_slot`, or write methods; `Core::tick_tasks` and the
//! single scheduler lease remain untouched in Core.

use std::sync::Once;

use orbyn_contracts::{ScheduledTask, TaskRun, WebhookAddress, WebhookDelivery};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, CallCancel, HOST_API, KernelPluginDescriptor, QueryHandler, ReadQuery,
    RegistryBuilder, RequestScope, ScopeKind, ScopedReader,
};
use crate::store::Store;

pub(crate) const TASKS_QUERY_KEY: &str = "automations.tasks.read.v1";
pub(crate) const HISTORY_QUERY_KEY: &str = "automations.history.read.v1";

/// Narrow read-only reader for scheduled tasks, history, and non-secret webhook status.
/// Exposes no signing secrets, token digests, `claim_slot`, or write methods.
pub(crate) struct AutomationsReader<'a> {
    store: &'a Store,
    scope: RequestScope<'a>,
}

impl<'a> AutomationsReader<'a> {
    pub(crate) fn for_device(store: &'a Store) -> Self {
        Self {
            store,
            scope: RequestScope::device(),
        }
    }
    pub(super) fn tasks(&self) -> Result<Vec<ScheduledTask>> {
        self.store.tasks()
    }
    pub(super) fn task_exists(&self, task_id: &str) -> Result<()> {
        let _ = self.store.task(task_id)?;
        Ok(())
    }
    pub(super) fn task_runs(&self, task_id: &str) -> Result<Vec<TaskRun>> {
        self.store.task_runs(task_id)
    }
    pub(super) fn deliveries(&self, task_id: &str) -> Result<Vec<WebhookDelivery>> {
        self.store.deliveries(task_id)
    }
    /// Returns only whether a webhook token digest exists; never exposes the digest or secret.
    pub(super) fn webhook_configured(&self, task_id: &str) -> Result<bool> {
        let (digest, _) = self.store.task_keys(task_id)?;
        Ok(digest.is_some())
    }
}

impl<'a> ScopedReader<'a> for AutomationsReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}

pub(crate) struct AutomationsTasksQuery;
impl ReadQuery for AutomationsTasksQuery {
    const KEY: &'static str = TASKS_QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Device;
    type Input = ();
    type Output = Vec<ScheduledTask>;
    type Reader<'a> = AutomationsReader<'a>;
}
pub(crate) const AUTOMATIONS_TASKS_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.automations.tasks",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Device,
    provides: TASKS_QUERY_KEY,
    requires: &[],
    client_view: None,
};
pub(crate) enum AutomationsHistoryInput {
    TaskRuns(String),
    Deliveries(String),
    WebhookAddress(String),
}
#[derive(Debug, PartialEq)]
pub(crate) enum AutomationsHistoryOutput {
    TaskRuns(Vec<TaskRun>),
    Deliveries(Vec<WebhookDelivery>),
    WebhookAddress(WebhookAddress),
}
pub(crate) struct AutomationsHistoryQuery;
impl ReadQuery for AutomationsHistoryQuery {
    const KEY: &'static str = HISTORY_QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Device;
    type Input = AutomationsHistoryInput;
    type Output = AutomationsHistoryOutput;
    type Reader<'a> = AutomationsReader<'a>;
}
pub(crate) const AUTOMATIONS_HISTORY_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.automations.history",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Device,
    provides: HISTORY_QUERY_KEY,
    requires: &[],
    client_view: None,
};

fn check_cancel(cancel: CallCancel<'_>, label: &str) -> Result<()> {
    if cancel.is_cancelled() {
        return Err(CoreError::Internal(format!(
            "the {label} read was cancelled before completion"
        )));
    }
    Ok(())
}

struct AutomationsTasksHandler;
impl QueryHandler<AutomationsTasksQuery> for AutomationsTasksHandler {
    fn read(&self, call: Call<'_, AutomationsTasksQuery>) -> Result<Vec<ScheduledTask>> {
        check_cancel(call.cancel, "automations tasks")?;
        call.reader.tasks()
    }
}

struct AutomationsHistoryHandler;
impl QueryHandler<AutomationsHistoryQuery> for AutomationsHistoryHandler {
    fn read(&self, call: Call<'_, AutomationsHistoryQuery>) -> Result<AutomationsHistoryOutput> {
        check_cancel(call.cancel, "automations history")?;
        match call.input {
            AutomationsHistoryInput::TaskRuns(id) => {
                call.reader.task_exists(&id)?;
                check_cancel(call.cancel, "automations history")?;
                Ok(AutomationsHistoryOutput::TaskRuns(
                    call.reader.task_runs(&id)?,
                ))
            }
            AutomationsHistoryInput::Deliveries(id) => {
                call.reader.task_exists(&id)?;
                check_cancel(call.cancel, "automations history")?;
                Ok(AutomationsHistoryOutput::Deliveries(
                    call.reader.deliveries(&id)?,
                ))
            }
            AutomationsHistoryInput::WebhookAddress(id) => {
                let configured = call.reader.webhook_configured(&id)?;
                Ok(AutomationsHistoryOutput::WebhookAddress(WebhookAddress {
                    configured,
                    path_prefix: format!("/hooks/{id}/"),
                }))
            }
        }
    }
}

/// Registers both automations read queries in the compiled Kernel registry.
pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<AutomationsTasksQuery>(AUTOMATIONS_TASKS_PLUGIN, |_| {
        Ok(Box::new(AutomationsTasksHandler) as Box<dyn QueryHandler<AutomationsTasksQuery>>)
    })?;
    builder.register_query::<AutomationsHistoryQuery>(AUTOMATIONS_HISTORY_PLUGIN, |_| {
        Ok(Box::new(AutomationsHistoryHandler) as Box<dyn QueryHandler<AutomationsHistoryQuery>>)
    })
}

macro_rules! route_history {
    ($self:expr, $variant:ident, $id:expr, $orig:expr) => {{
        if !$self.kernel_read_selected(HISTORY_QUERY_KEY) {
            return $orig;
        }
        static W: Once = Once::new();
        let reader = AutomationsReader::for_device(&$self.store);
        let input = AutomationsHistoryInput::$variant($id.to_owned());
        match $self.invoke_or_original::<AutomationsHistoryQuery>(reader, input, &W, || {
            $orig.map(AutomationsHistoryOutput::$variant)
        })? {
            AutomationsHistoryOutput::$variant(v) => Ok(v),
            _ => Err(CoreError::Internal("unexpected automations payload".into())),
        }
    }};
}

impl Core {
    pub(super) fn tasks_routed(&self) -> Result<Vec<ScheduledTask>> {
        if !self.kernel_read_selected(TASKS_QUERY_KEY) {
            return self.tasks_original();
        }
        static W: Once = Once::new();
        let reader = AutomationsReader::for_device(&self.store);
        self.invoke_or_original::<AutomationsTasksQuery>(reader, (), &W, || self.tasks_original())
    }

    pub(super) fn webhook_address_routed(&self, id: &str) -> Result<WebhookAddress> {
        route_history!(self, WebhookAddress, id, self.webhook_address_original(id))
    }
    pub(crate) fn webhook_address_original(&self, id: &str) -> Result<WebhookAddress> {
        let (digest, _) = self.store.task_keys(id)?;
        Ok(WebhookAddress {
            configured: digest.is_some(),
            path_prefix: format!("/hooks/{id}/"),
        })
    }
    pub(super) fn task_runs_routed(&self, id: &str) -> Result<Vec<TaskRun>> {
        route_history!(self, TaskRuns, id, self.task_runs_original(id))
    }
    pub(crate) fn task_runs_original(&self, id: &str) -> Result<Vec<TaskRun>> {
        self.store.task(id)?;
        self.store.task_runs(id)
    }
    pub(super) fn deliveries_routed(&self, id: &str) -> Result<Vec<WebhookDelivery>> {
        route_history!(self, Deliveries, id, self.deliveries_original(id))
    }
    pub(crate) fn deliveries_original(&self, id: &str) -> Result<Vec<WebhookDelivery>> {
        self.store.task(id)?;
        self.store.deliveries(id)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use orbyn_contracts::{UpsertTask, WebhookDelivery};
    use serde::Serialize;
    use serde_json::json;

    use super::*;
    use crate::app::CoreConfig;
    use crate::crew::fixtures;
    use crate::plugins::kernel::{
        AvailabilityState, CallOptions, CancelToken, KernelError, Outcome, Registry,
        RegistryBuilder,
    };
    fn open_with(reads: Option<&[&str]>) -> (Core, crate::testing::TempDir) {
        let dir = crate::testing::TempDir::new();
        let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        cfg.crew_confine_workers = false;
        if let Some(keys) = reads {
            cfg.kernel_reads = keys.iter().map(|k| (*k).to_owned()).collect();
        }
        (Core::open(cfg).unwrap(), dir)
    }

    fn json_eq<T: Serialize>(a: &T, b: &T) {
        assert_eq!(
            serde_json::to_vec(a).unwrap(),
            serde_json::to_vec(b).unwrap()
        );
    }

    fn assert_all_parity(core: &Core, id: &str) -> WebhookAddress {
        json_eq(&core.tasks().unwrap(), &core.tasks_original().unwrap());
        json_eq(
            &core.task_runs(id).unwrap(),
            &core.task_runs_original(id).unwrap(),
        );
        json_eq(
            &core.deliveries(id).unwrap(),
            &core.deliveries_original(id).unwrap(),
        );
        let addr = core.webhook_address(id).unwrap();
        json_eq(&addr, &core.webhook_address_original(id).unwrap());
        addr
    }

    fn seed(core: &Core, dir: &crate::testing::TempDir, secret: &str) -> (ScheduledTask, String) {
        let proj = fixtures::project(core, &dir.path().to_string_lossy(), "AutoKernel", false);
        core.store.trust_project(&proj.id, "test").unwrap();
        let req: UpsertTask = serde_json::from_value(json!({
            "project_id": proj.id, "name": "Nightly", "prompt": "Review", "engine": "claude",
            "schedule": { "kind": "interval", "every_minutes": 15 }, "secret": secret
        }))
        .unwrap();
        let task = core.save_task(req, "user").unwrap();
        let ep = core.rotate_webhook(&task.id, "user").unwrap();
        let run = core.store.begin_task_run(&task.id, "schedule").unwrap();
        core.store
            .finish_task_run(&run, None, None, "refused", Some("t"))
            .unwrap();
        let del: WebhookDelivery = serde_json::from_value(json!({
            "id": "del-1", "task_id": task.id, "received_at": "2026-12-18T02:00:00Z",
            "sender": "GitHub", "status": "accepted", "headers": {"x-event": "push"}, "body": "{}"
        }))
        .unwrap();
        core.store
            .record_delivery(&del, Some("d1"), 1_766_023_200)
            .unwrap();
        (task, ep.token)
    }

    #[test]
    fn parity_secret_non_leakage_refusals_and_per_key_rollback() {
        let (def, d0) = open_with(None);
        let (t0, _) = seed(&def, &d0, "s0");
        let _ = assert_all_parity(&def, &t0.id);
        assert!(def.kernel.observations().is_empty());

        let secret = "whsec_super_secret_signing_key_98765";
        let (mut core, dir) = open_with(Some(&[TASKS_QUERY_KEY, HISTORY_QUERY_KEY]));
        let (task, token) = seed(&core, &dir, secret);
        let id = &task.id;
        let (digest, stored) = core.store.task_keys(id).unwrap();
        let digest = digest.unwrap();
        assert_eq!(stored.as_deref(), Some(secret));
        let addr = assert_all_parity(&core, id);
        let raw = serde_json::to_string(&addr).unwrap();
        assert!(addr.configured && !raw.contains(secret) && !raw.contains(&token));
        assert!(!raw.contains(&digest));
        fn is_nf<T>(r: Result<T>) -> bool {
            matches!(r, Err(CoreError::NotFound(_)))
        }
        assert!(
            is_nf(core.webhook_address("missing"))
                && is_nf(core.task_runs("missing"))
                && is_nf(core.deliveries("missing"))
        );
        let obs = core.kernel.observations();
        assert_eq!(obs.len(), 7);
        assert!(obs[..4].iter().all(|o| o.outcome == Outcome::Ok));
        assert!(obs[4..].iter().all(|o| o.outcome == Outcome::Refused));

        // Independent per-key rollback in both directions.
        core.config.kernel_reads.retain(|k| k != TASKS_QUERY_KEY);
        assert_eq!(core.tasks().unwrap().len(), 1);
        assert!(core.webhook_address(id).unwrap().configured);
        assert_eq!(core.kernel.observations().len(), 8);
        assert_eq!(core.kernel.observations()[7].query_key, HISTORY_QUERY_KEY);
        core.config.kernel_reads = vec![TASKS_QUERY_KEY.into()];
        assert_eq!(core.tasks().unwrap().len(), 1);
        assert_eq!(core.task_runs(id).unwrap().len(), 1);
        assert_eq!(core.deliveries(id).unwrap().len(), 1);
        assert!(core.webhook_address(id).unwrap().configured);
        assert_eq!(core.kernel.observations().len(), 9);
        assert_eq!(core.kernel.observations()[8].query_key, TASKS_QUERY_KEY);
        core.config.kernel_reads.clear();
        assert_eq!(core.tasks().unwrap().len(), 1);
        assert_eq!(core.kernel.observations().len(), 9);

        // Falsify refusal-without-fallback and Internal fallback on the seeded task (where *_original succeeds).
        struct ErrHandler(fn() -> CoreError);
        impl QueryHandler<AutomationsTasksQuery> for ErrHandler {
            fn read(&self, _: Call<'_, AutomationsTasksQuery>) -> Result<Vec<ScheduledTask>> {
                Err((self.0)())
            }
        }
        impl QueryHandler<AutomationsHistoryQuery> for ErrHandler {
            fn read(
                &self,
                _: Call<'_, AutomationsHistoryQuery>,
            ) -> Result<AutomationsHistoryOutput> {
                Err((self.0)())
            }
        }
        let make_reg = |err: fn() -> CoreError| -> Registry {
            let mut b = RegistryBuilder::new();
            b.register_query::<AutomationsTasksQuery>(AUTOMATIONS_TASKS_PLUGIN, move |_| {
                Ok(Box::new(ErrHandler(err)) as Box<dyn QueryHandler<AutomationsTasksQuery>>)
            })
            .unwrap();
            b.register_query::<AutomationsHistoryQuery>(AUTOMATIONS_HISTORY_PLUGIN, move |_| {
                Ok(Box::new(ErrHandler(err)) as Box<dyn QueryHandler<AutomationsHistoryQuery>>)
            })
            .unwrap();
            b.build().unwrap()
        };
        let check_all = |core: &Core, want: Outcome| {
            let obs = core.kernel.observations();
            assert_eq!(obs.len(), 4);
            assert!(obs.iter().all(|o| o.outcome == want));
        };
        core.config.kernel_reads = vec![TASKS_QUERY_KEY.into(), HISTORY_QUERY_KEY.into()];
        core.kernel = make_reg(|| CoreError::FolderUntrusted);
        fn is_untrusted<T>(r: Result<T>) -> bool {
            matches!(r, Err(CoreError::FolderUntrusted))
        }
        assert!(
            is_untrusted(core.tasks())
                && is_untrusted(core.task_runs(id))
                && is_untrusted(core.deliveries(id))
                && is_untrusted(core.webhook_address(id))
        );
        check_all(&core, Outcome::Refused);
        core.kernel = make_reg(|| CoreError::Internal("boom".into()));
        let _ = assert_all_parity(&core, id);
        check_all(&core, Outcome::Failed);
    }

    #[tokio::test]
    async fn cancellation_inflight_shutdown_drain_and_single_lease() {
        let (mut core, dir) = open_with(Some(&[TASKS_QUERY_KEY, HISTORY_QUERY_KEY]));
        let (task, _) = seed(&core, &dir, "s3");
        let before = core.task_runs(&task.id).unwrap().len();
        core.store
            .save_task(&task, Some(crate::util::unix_now() - 60), None)
            .unwrap();
        assert_eq!(core.tasks().unwrap().len(), 1);
        core.run_due_tasks().await;
        core.run_due_tasks().await;
        assert_eq!(core.task_runs(&task.id).unwrap().len(), before + 1);

        let cancel = CancelToken::new();
        cancel.cancel();
        let opts = CallOptions {
            cancel: Some(&cancel),
            deadline: None,
        };
        let r1 = core.kernel.invoke_with::<AutomationsTasksQuery>(
            AutomationsReader::for_device(&core.store),
            (),
            opts,
        );
        let r2 = core.kernel.invoke_with::<AutomationsHistoryQuery>(
            AutomationsReader::for_device(&core.store),
            AutomationsHistoryInput::TaskRuns(task.id.clone()),
            opts,
        );
        assert!(matches!(r1, Err(KernelError::Cancelled { .. })));
        assert!(matches!(r2, Err(KernelError::Cancelled { .. })));

        let (etx, erx) = mpsc::channel();
        type Entered = Arc<Mutex<Option<mpsc::Sender<()>>>>;
        let entered: Entered = Arc::new(Mutex::new(Some(etx)));
        struct WaitCancel(Entered);
        impl QueryHandler<AutomationsTasksQuery> for WaitCancel {
            fn read(&self, call: Call<'_, AutomationsTasksQuery>) -> Result<Vec<ScheduledTask>> {
                if let Some(tx) = self.0.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                let limit = Instant::now() + Duration::from_secs(2);
                while !call.cancel.is_cancelled() && Instant::now() < limit {
                    thread::sleep(Duration::from_millis(2));
                }
                check_cancel(call.cancel, "automations tasks")?;
                Ok(vec![])
            }
        }
        let mut b = RegistryBuilder::new();
        b.register_query::<AutomationsTasksQuery>(AUTOMATIONS_TASKS_PLUGIN, move |_| {
            Ok(Box::new(WaitCancel(entered.clone()))
                as Box<dyn QueryHandler<AutomationsTasksQuery>>)
        })
        .unwrap();
        core.kernel = b.build().unwrap();
        let expected = core.tasks_original().unwrap();
        let core = Arc::new(core);
        let c1 = core.clone();
        let handle = thread::spawn(move || c1.tasks());
        erx.recv_timeout(Duration::from_secs(2)).unwrap();
        core.shutdown().await;
        assert_eq!(handle.join().unwrap().unwrap(), expected);
        assert!(
            core.kernel
                .observations()
                .iter()
                .any(|o| o.outcome == Outcome::Cancelled)
        );
        let avail = core.kernel.read_availability::<AutomationsTasksQuery>();
        assert_eq!(avail.state, AvailabilityState::Stopped);
        assert_eq!(core.tasks().unwrap(), expected);
    }
}
