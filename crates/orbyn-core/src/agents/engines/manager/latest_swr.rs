use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, Weak};

use super::super::latest_versions::{LookupOptions, ProviderLatestVersions, cache_key_for};
use crate::agents::engines::maintenance::LatestVersionSource;

type GateArc = Arc<Mutex<HashSet<String>>>;

struct ManagerState {
    alive: Weak<Mutex<HashSet<String>>>,
    probe_gen: u64,
    cached_gen: u64,
    latest_keys: HashMap<String, String>,
}

static MANAGER_STATES: LazyLock<Mutex<HashMap<usize, ManagerState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn with_state<R>(gate: &GateArc, f: impl FnOnce(&mut ManagerState) -> R) -> R {
    let id = Arc::as_ptr(gate) as usize;
    let mut map = MANAGER_STATES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.retain(|_, state| state.alive.strong_count() > 0);
    let state = map.entry(id).or_insert_with(|| ManagerState {
        alive: Arc::downgrade(gate),
        probe_gen: 1,
        cached_gen: 1,
        latest_keys: HashMap::new(),
    });
    f(state)
}

pub(super) fn probe_gen(gate: &GateArc) -> u64 {
    with_state(gate, |s| s.probe_gen)
}

pub(super) fn is_fresh(gate: &GateArc) -> bool {
    with_state(gate, |s| s.cached_gen == s.probe_gen)
}

pub(super) fn commit_if_current(gate: &GateArc, start_gen: u64) -> bool {
    with_state(gate, |s| {
        if s.probe_gen == start_gen {
            s.cached_gen = start_gen;
            true
        } else {
            false
        }
    })
}

pub(super) fn bump_and_clear(gate: &GateArc, clear_keys: bool) {
    with_state(gate, |s| {
        s.probe_gen = s.probe_gen.saturating_add(1);
        if clear_keys {
            s.latest_keys.clear();
        }
    });
}

pub(super) fn overlay_last_known(gate: &GateArc, engine_id: &str) -> Option<String> {
    let key = with_state(gate, |s| s.latest_keys.get(engine_id).cloned())?;
    ProviderLatestVersions::global().last_known(&key)
}

pub(super) fn swr_spawn(
    last: Option<String>,
    refresh: impl std::future::Future<Output = ()> + Send + 'static,
) -> Option<String> {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(refresh);
    }
    last
}

/// Returns the last-known version immediately and refreshes in the background.
pub(super) fn fetch_latest_swr(
    http: &reqwest::Client,
    source: &LatestVersionSource,
    gate: &GateArc,
    engine_id: &str,
) -> Option<String> {
    let key = cache_key_for(source)?;
    with_state(gate, |s| {
        if s.latest_keys.len() >= 1024 {
            s.latest_keys.clear();
        }
        s.latest_keys.insert(engine_id.to_owned(), key.clone());
    });
    let cache = ProviderLatestVersions::global();
    let (http, source) = (http.clone(), source.clone());
    let opts = LookupOptions {
        fresh: false,
        fallback_to_stale: true,
    };
    swr_spawn(cache.last_known(&key), async move {
        let _ = cache.fetch_latest(&http, &source, opts).await;
    })
}

#[cfg(test)]
pub(super) fn has_manager(id: usize) -> bool {
    let mut map = MANAGER_STATES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.retain(|_, s| s.alive.strong_count() > 0);
    map.contains_key(&id)
}
