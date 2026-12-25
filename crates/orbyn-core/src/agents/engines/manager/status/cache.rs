//! Single-flight list refresh. Cached reads and invalidation never wait on a driver.
use super::{EngineManager, EngineStatus, LookupOptions, ProviderLatestVersions, Result, lock};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Snapshot {
    generation: u64,
    values: Option<Vec<EngineStatus>>,
}

#[derive(Default)]
pub(in crate::agents::engines) struct StatusCache {
    snapshot: Arc<Mutex<Snapshot>>,
    refresh: tokio::sync::Mutex<()>,
}

impl StatusCache {
    pub(super) fn invalidate(&self) {
        let mut snapshot = lock(&self.snapshot);
        snapshot.generation += 1;
        snapshot.values = None;
    }

    pub(super) fn get(&self, id: &str) -> Option<EngineStatus> {
        lock(&self.snapshot)
            .values
            .as_ref()?
            .iter()
            .find(|s| s.id == id)
            .cloned()
    }

    #[cfg(test)]
    pub(in crate::agents::engines) fn seed(&self, values: Vec<EngineStatus>) {
        lock(&self.snapshot).values = Some(values);
    }
}

impl EngineManager {
    pub(super) async fn read_statuses(&self, refresh: bool) -> Result<Vec<EngineStatus>> {
        if !refresh && let Some(values) = lock(&self.statuses.snapshot).values.clone() {
            return Ok(values);
        }
        let _refresh = self.statuses.refresh.lock().await;
        loop {
            let generation = {
                let mut snapshot = lock(&self.statuses.snapshot);
                if !refresh && let Some(values) = &snapshot.values {
                    return Ok(values.clone());
                }
                snapshot.generation += 1;
                snapshot.generation
            };
            // With provider checks off, only an asked-for refresh looks up the latest version.
            let lookup = refresh || self.provider_checks_on();
            let drivers = self.all_drivers()?;
            if lookup
                && self.config.lookup_latest
                && let Some(data_dir) = self
                    .config
                    .cursor_auth_dir
                    .as_deref()
                    .and_then(std::path::Path::parent)
            {
                let acp_ids: Vec<String> = drivers
                    .iter()
                    .map(|driver| driver.descriptor().id)
                    .filter(|id| id.starts_with("acp-"))
                    .collect();
                if !acp_ids.is_empty() {
                    crate::agents::acp_registry::spawn_background_update_check(
                        self.http.clone(),
                        crate::agents::acp_registry::REGISTRY_URL.to_owned(),
                        data_dir.to_path_buf(),
                        acp_ids,
                    );
                }
            }

            let probes = drivers
                .iter()
                .map(|driver| self.probe_status(driver.as_ref(), lookup, !refresh));
            let (values, sources): (Vec<_>, Vec<_>) = futures_util::future::join_all(probes)
                .await
                .into_iter()
                .unzip();
            {
                let mut snapshot = lock(&self.statuses.snapshot);
                // Login PATH or credentials changed while the probes were running.
                if snapshot.generation != generation {
                    continue;
                }
                snapshot.values = Some(values.clone());
            }
            for (index, source) in sources.into_iter().enumerate() {
                let Some(source) = source else { continue };
                let cache = Arc::downgrade(&self.statuses.snapshot);
                let http = self.http.clone();
                let changes = self.changes.clone();
                tokio::spawn(async move {
                    let Some(version) = ProviderLatestVersions::global()
                        .fetch_latest(
                            &http,
                            &source,
                            LookupOptions {
                                fresh: false,
                                fallback_to_stale: true,
                            },
                        )
                        .await
                    else {
                        return;
                    };
                    let Some(cache) = cache.upgrade() else { return };
                    {
                        let mut snapshot = lock(&cache);
                        if snapshot.generation != generation {
                            return;
                        }
                        let Some(item) = snapshot
                            .values
                            .as_mut()
                            .and_then(|items| items.get_mut(index))
                        else {
                            return;
                        };
                        if item.latest.as_ref() == Some(&version) {
                            return;
                        }
                        item.latest = Some(version);
                    }
                    changes.send_modify(|count| *count += 1);
                });
            }
            return Ok(values);
        }
    }
}
