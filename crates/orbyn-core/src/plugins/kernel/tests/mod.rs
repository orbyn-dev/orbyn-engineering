//! Tests for the compiled Kernel registry. Synthetic plugins exercise registration, dependency
//! resolution, lazy activation, failure isolation, availability, cancellation and disposal; no
//! test touches a database, clock, network or model call.

mod availability;
mod build;
mod lifecycle;
mod regressions;
mod runtime;
mod scale;
mod scale_support;

use std::marker::PhantomData;
use std::sync::{Arc, Mutex};

use super::*;

pub(super) type Log = Arc<Mutex<Vec<&'static str>>>;

pub(super) fn log() -> Log {
    Arc::new(Mutex::new(Vec::new()))
}

pub(super) fn entries(log: &Log) -> Vec<&'static str> {
    log.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// A service the probe query can require in these tests.
#[derive(Clone)]
pub(super) struct TestService {
    pub(super) value: &'static str,
}

impl TestService {
    pub(super) fn new(value: &'static str) -> Self {
        Self { value }
    }
}

pub(super) const TEST_SERVICE: ServiceKey<TestService> = ServiceKey::new("test.service.v1");
pub(super) const AUX_SERVICE: ServiceKey<TestService> = ServiceKey::new("test.aux.v1");

pub(super) struct ProbeQuery;

impl ReadQuery for ProbeQuery {
    const KEY: &'static str = "test.probe.v1";
    const SCOPE: ScopeKind = ScopeKind::Project;
    type Input = ();
    type Output = String;
    type Reader<'a> = RequestScope<'a>;
}

pub(super) struct SecondQuery;

impl ReadQuery for SecondQuery {
    const KEY: &'static str = "test.second.v1";
    const SCOPE: ScopeKind = ScopeKind::Project;
    type Input = ();
    type Output = String;
    type Reader<'a> = RequestScope<'a>;
}

pub(super) struct ThreadQuery;

impl ReadQuery for ThreadQuery {
    const KEY: &'static str = "test.thread.v1";
    const SCOPE: ScopeKind = ScopeKind::Thread;
    type Input = ();
    type Output = String;
    type Reader<'a> = RequestScope<'a>;
}

pub(super) struct FnHandler<Q: ReadQuery, F>(Arc<F>, PhantomData<fn() -> Q>);

impl<Q, F> QueryHandler<Q> for FnHandler<Q, F>
where
    Q: ReadQuery<Output = String>,
    F: for<'a> Fn(&Call<'a, Q>) -> crate::error::Result<String> + Send + Sync + 'static,
{
    fn read(&self, call: Call<'_, Q>) -> crate::error::Result<String> {
        (self.0)(&call)
    }
}

/// Wraps a closure as a query handler. The higher-ranked bound infers a closure over any call
/// lifetime, so tests do not name a call lifetime.
pub(super) fn handler<Q, F>(f: F) -> FnHandler<Q, F>
where
    Q: ReadQuery<Output = String>,
    F: for<'a> Fn(&Call<'a, Q>) -> crate::error::Result<String> + Send + Sync + 'static,
{
    FnHandler(Arc::new(f), PhantomData)
}

pub(super) fn factory<Q, F>(
    f: F,
) -> impl Fn(&ServiceAccess<'_>) -> BuildResult<Box<dyn QueryHandler<Q>>>
where
    Q: ReadQuery<Output = String>,
    F: for<'a> Fn(&Call<'a, Q>) -> crate::error::Result<String> + Send + Sync + 'static,
{
    let handler = Arc::new(f);
    move |_deps| {
        let boxed: Box<dyn QueryHandler<Q>> =
            Box::new(FnHandler::<Q, F>(Arc::clone(&handler), PhantomData));
        Ok(boxed)
    }
}

pub(super) fn desc(
    id: &'static str,
    provides: &'static str,
    requires: &'static [&'static str],
) -> KernelPluginDescriptor {
    KernelPluginDescriptor {
        id,
        version: "1.0.0",
        host_api: HOST_API,
        scope: ScopeKind::Project,
        provides,
        requires,
        client_view: None,
    }
}

pub(super) fn register_service(
    builder: &mut RegistryBuilder,
    id: &'static str,
    capability: &'static str,
    value: &'static str,
) -> BuildResult<()> {
    let key: &'static ServiceKey<TestService> = match capability {
        "test.service.v1" => &TEST_SERVICE,
        "test.aux.v1" => &AUX_SERVICE,
        other => return Err(format!("test helper does not know service '{other}'")),
    };
    builder.register_service::<TestService>(desc(id, capability, &[]), key, move |_deps| {
        Ok(TestService::new(value))
    })
}

pub(super) fn register_probe(
    builder: &mut RegistryBuilder,
    requires: &'static [&'static str],
    handler: impl for<'a> Fn(&Call<'a, ProbeQuery>) -> crate::error::Result<String>
    + Send
    + Sync
    + 'static,
) -> BuildResult<()> {
    builder.register_query::<ProbeQuery>(
        desc("test.probe", "test.probe.v1", requires),
        factory::<ProbeQuery, _>(handler),
    )
}

pub(super) fn register_second(
    builder: &mut RegistryBuilder,
    handler: impl for<'a> Fn(&Call<'a, SecondQuery>) -> crate::error::Result<String>
    + Send
    + Sync
    + 'static,
) -> BuildResult<()> {
    builder.register_query::<SecondQuery>(
        desc("test.second", "test.second.v1", &[]),
        factory::<SecondQuery, _>(handler),
    )
}

pub(super) fn register_thread(
    builder: &mut RegistryBuilder,
    handler: impl for<'a> Fn(&Call<'a, ThreadQuery>) -> crate::error::Result<String>
    + Send
    + Sync
    + 'static,
) -> BuildResult<()> {
    let descriptor = KernelPluginDescriptor {
        id: "test.thread",
        version: "1.0.0",
        host_api: HOST_API,
        scope: ScopeKind::Thread,
        provides: "test.thread.v1",
        requires: &[],
        client_view: None,
    };
    builder.register_query::<ThreadQuery>(descriptor, factory::<ThreadQuery, _>(handler))
}

pub(super) fn ok_probe()
-> impl for<'a> Fn(&Call<'a, ProbeQuery>) -> crate::error::Result<String> + Send + Sync + 'static {
    |call: &Call<'_, ProbeQuery>| Ok(call.reader.id().to_owned())
}
