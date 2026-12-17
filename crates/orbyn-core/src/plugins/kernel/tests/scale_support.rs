//! Synthetic graph/factory helpers for the env-gated Kernel scalability test (test-only, not shipped).
//! The matrix and assertions live in `scale.rs`; synthetic plugins exist only in these test files.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::plugins::kernel::{
    Call, HOST_API, KernelPluginDescriptor, QueryHandler, ReadQuery, ScopeKind,
};

pub(crate) struct SynthService {
    pub(crate) id: usize,
    pub(crate) deps: Vec<Arc<SynthService>>,
    pub(crate) drops: Option<Arc<Mutex<Vec<usize>>>>,
}

impl Drop for SynthService {
    fn drop(&mut self) {
        if let Some(drops) = &self.drops {
            drops
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(self.id);
        }
    }
}

pub(crate) struct ScaleQuery;

impl ReadQuery for ScaleQuery {
    const KEY: &'static str = "scale.root.v1";
    const SCOPE: ScopeKind = ScopeKind::Project;
    type Input = ();
    type Output = usize;
    type Reader = ();
}

pub(crate) struct ScaleHandler;

impl QueryHandler<ScaleQuery> for ScaleHandler {
    fn read(&self, _call: Call<'_, ScaleQuery>) -> crate::error::Result<usize> {
        Ok(1)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Fail {
    None,
    At(usize),
    Block {
        at: usize,
        entered: &'static Barrier,
        release: &'static Barrier,
    },
}

/// Synthetic graph: `n` service plugins `scale.plugin.{i}` with dependency edges, plus `scale.root`
/// query requiring `root_deps` (at most 16).
pub(crate) struct Graph {
    pub(crate) n: usize,
    pub(crate) deps: Vec<Vec<usize>>,
    pub(crate) root_deps: Vec<usize>,
    pub(crate) missing_root: bool,
}

impl Graph {
    pub(crate) fn flat(n: usize) -> Self {
        Self {
            n,
            deps: vec![Vec::new(); n],
            root_deps: Vec::new(),
            missing_root: false,
        }
    }

    pub(crate) fn flat_root(n: usize, roots: &[usize]) -> Self {
        Self {
            n,
            deps: vec![Vec::new(); n],
            root_deps: roots.to_vec(),
            missing_root: false,
        }
    }

    pub(crate) fn chain(k: usize) -> Self {
        let deps = (0..k)
            .map(|i| if i + 1 < k { vec![i + 1] } else { Vec::new() })
            .collect();
        Self {
            n: k,
            deps,
            root_deps: vec![0],
            missing_root: false,
        }
    }

    /// Root requires `branching` layer-1 nodes, each node requires up to `branching` children;
    /// depth 3 with branching 10 is 10 + 100 + 1000 = 1,110 capabilities.
    pub(crate) fn wide(branching: usize, depth: usize) -> Self {
        let mut layer_starts = Vec::with_capacity(depth);
        let mut total = 0;
        for layer in 1..=depth {
            layer_starts.push(total);
            total += branching.pow(layer as u32);
        }
        let mut deps = vec![Vec::new(); total];
        for layer in 1..depth {
            let width = branching.pow(layer as u32);
            let next_width = branching.pow(layer as u32 + 1);
            for node in 0..width {
                let start = layer_starts[layer] + next_width / width * node;
                deps[layer_starts[layer - 1] + node] =
                    (start..start + next_width / width).collect();
            }
        }
        let root_deps = (layer_starts[0]..layer_starts[0] + branching).collect();
        Self {
            n: total,
            deps,
            root_deps,
            missing_root: false,
        }
    }

    /// Adds a requirement that no registered plugin provides, for the missing-dependency failure.
    pub(crate) fn with_missing_root(mut self) -> Self {
        self.missing_root = true;
        self
    }
}

pub(crate) fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

pub(crate) fn cap(index: usize) -> &'static str {
    leak(format!("scale.svc.{index}"))
}

pub(crate) fn service_desc(
    id: &'static str,
    provides: &'static str,
    requires: Vec<&'static str>,
) -> KernelPluginDescriptor {
    let requires: &'static [&'static str] = Box::leak(requires.into_boxed_slice());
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

pub(crate) struct Built {
    pub(crate) registry: Registry,
    pub(crate) factories: Arc<AtomicUsize>,
    pub(crate) drops: Arc<Mutex<Vec<usize>>>,
}

pub(crate) fn build_graph(graph: &Graph, fail: Fail, record_drops: bool) -> BuildResult<Built> {
    let caps: Vec<&'static str> = (0..graph.n).map(cap).collect();
    let factories = Arc::new(AtomicUsize::new(0));
    let drops = Arc::new(Mutex::new(Vec::new()));
    let failed_once = Arc::new(AtomicBool::new(false));
    let mut builder = RegistryBuilder::new();
    for index in 0..graph.n {
        let id = leak(format!("scale.plugin.{index}"));
        let requires: Vec<&'static str> = graph.deps[index].iter().map(|&d| caps[d]).collect();
        let dep_caps = requires.clone();
        let count = Arc::clone(&factories);
        let drop_log = Arc::clone(&drops);
        let failed_once = Arc::clone(&failed_once);
        let factory = move |deps: &ServiceAccess<'_>| {
            count.fetch_add(1, Ordering::SeqCst);
            match fail {
                Fail::At(at) if at == index => {
                    if !failed_once.swap(true, Ordering::SeqCst) {
                        return Err(format!("injected factory failure at {index}"));
                    }
                }
                Fail::Block {
                    at,
                    entered,
                    release,
                } if at == index => {
                    entered.wait();
                    release.wait();
                }
                _ => {}
            }
            let mut held = Vec::with_capacity(dep_caps.len());
            for cap in &dep_caps {
                let key = ServiceKey::<SynthService>::new(cap);
                held.push(deps.required(&key)?);
            }
            Ok(SynthService {
                id: index,
                deps: held,
                drops: if record_drops {
                    Some(Arc::clone(&drop_log))
                } else {
                    None
                },
            })
        };
        let key = ServiceKey::<SynthService>::new(caps[index]);
        builder.register_service::<SynthService>(
            service_desc(id, caps[index], requires),
            &key,
            factory,
        )?;
    }
    let mut root_requires: Vec<&'static str> = graph.root_deps.iter().map(|&d| caps[d]).collect();
    if graph.missing_root {
        root_requires.push("scale.missing.v1");
    }
    let root_id = leak("scale.root".to_owned());
    builder.register_query::<ScaleQuery>(
        service_desc(root_id, "scale.root.v1", root_requires),
        |_deps| Ok(Box::new(ScaleHandler) as Box<dyn QueryHandler<ScaleQuery>>),
    )?;
    Ok(Built {
        registry: builder.build()?,
        factories,
        drops,
    })
}

pub(crate) fn scope() -> RequestScope {
    RequestScope::project("scale-project").unwrap()
}

pub(crate) fn activate(built: &Built) -> std::result::Result<usize, KernelError> {
    built.registry.invoke::<ScaleQuery>(&scope(), &(), ())
}

pub(crate) fn measure<T>(label: &str, count: usize, mut run: impl FnMut() -> T) -> Vec<Duration> {
    let mut samples = Vec::with_capacity(count);
    for _ in 0..count {
        let started = Instant::now();
        let value = run();
        std::hint::black_box(value);
        samples.push(started.elapsed());
    }
    summarize(label, &mut samples);
    samples
}

pub(crate) fn summarize(label: &str, samples: &mut [Duration]) {
    if samples.is_empty() {
        return;
    }
    samples.sort();
    let n = samples.len();
    let median = if n.is_multiple_of(2) {
        (samples[n / 2 - 1] + samples[n / 2]) / 2
    } else {
        samples[n / 2]
    };
    let p95 = samples[((n * 95).div_ceil(100)).saturating_sub(1).min(n - 1)];
    println!(
        "{label}: n={n} p50={:.1}us p95={:.1}us",
        median.as_secs_f64() * 1e6,
        p95.as_secs_f64() * 1e6
    );
}

/// Resident set size in KiB on Linux; `None` elsewhere. Pages are assumed 4 KiB (x86_64 Linux).
pub(crate) fn rss_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|text| {
            text.split_whitespace()
                .nth(1)
                .and_then(|value| value.parse::<u64>().ok())
        })
        .map(|pages| pages * 4)
}

pub(crate) fn print_rss(label: &str) {
    match rss_kib() {
        Some(kib) => println!("{label}: rss={:.1}MiB", kib as f64 / 1024.0),
        None => println!("{label}: rss=unavailable (non-Linux)"),
    }
}
