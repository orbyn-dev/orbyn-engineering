use std::sync::Arc;
use std::time::{Duration, Instant};

use orbyn_contracts::{EngineFeedbackReceipt, EngineFeedbackRequest, EngineModels, ModelSelection};

use super::super::catalog_cache::Entry;
use super::super::{EngineManager, lock};
use crate::agents::driver::ModelCatalog;
use crate::error::Result;

const MODELS_TTL: Duration = Duration::from_secs(5 * 60);
/// How often an engine's catalog key is compared. Reading it starts processes.
pub(in crate::agents::engines) const MODELS_KEY_CHECK: Duration = Duration::from_secs(60);
/// A model list is served without a refresh for this long; after it, the next call
/// answers from the kept list and has the engine's catalog key checked in the background.
pub(in crate::agents::engines) const MODELS_FRESH: Duration = Duration::from_secs(30);
/// Past this, a kept list is no longer shown without a read.
pub(in crate::agents::engines) const MODELS_MAX_AGE: Duration = Duration::from_secs(30 * 60);
/// A stand-in list is kept only long enough not to start a process per read.
const MODELS_RETRY: Duration = Duration::from_secs(30);
const MODELS_TIMEOUT: Duration = Duration::from_secs(20);

pub(in crate::agents::engines) struct CachedModels {
    pub(in crate::agents::engines) checked: Instant,
    key: Option<String>,
    models: EngineModels,
}

impl EngineManager {
    /// Sends a report through the engine's own feedback route.
    pub async fn feedback(
        &self,
        id: &str,
        request: &EngineFeedbackRequest,
    ) -> Result<EngineFeedbackReceipt> {
        self.driver(id)?.feedback(request).await
    }

    /// What the engine says it offers. A failure is reported with the list empty,
    /// so custom models still work, and only a good answer is kept for long.
    /// The last list answers at once and is checked again in the background after
    /// 30 seconds, announcing `models:<engine>` when it changed. `refresh` reads now.
    pub async fn models(self: &Arc<Self>, id: &str, refresh: bool) -> Result<EngineModels> {
        // A removed engine must not answer with the list it had.
        self.driver(id)?;
        let manager = self.clone();
        let engine = id.to_owned();
        self.model_reads
            .get(
                &crate::util::swr::key(&[id]),
                &format!("models:{id}"),
                refresh,
                move || async move { manager.read_models(&engine, refresh).await },
            )
            .await
    }

    pub fn set_notify(&self, notify: &crate::util::swr::Notify) {
        self.model_reads.set_notify(notify.clone());
    }

    pub(in crate::agents::engines) async fn read_models(
        &self,
        id: &str,
        refresh: bool,
    ) -> Result<EngineModels> {
        let mut cache = self.models.lock().await;
        let driver = self.driver(id)?;
        // With provider checks off, a kept list is not read again on its own.
        if !refresh
            && let Some(cached) = cache.get(id)
            && !self.provider_checks_on()
        {
            return Ok(cached.models.clone());
        }
        if !refresh
            && let Some(cached) = cache.get(id)
            && cached.key.is_some()
            && cached.checked.elapsed() < MODELS_KEY_CHECK
        {
            return Ok(cached.models.clone());
        }
        let key = driver.catalog_key().await;
        if !refresh
            && let Some(cached) = cache.get_mut(id)
            && still_good(cached, key.as_ref())
        {
            return Ok(cached.models.clone());
        }
        let report = tokio::time::timeout(MODELS_TIMEOUT, driver.models()).await;
        let (catalog, error) = match report {
            Ok(Ok(Some(catalog))) => (catalog, None),
            Ok(Ok(None)) => (empty_catalog(), None),
            Ok(Err(error)) => (empty_catalog(), Some(error.public_message())),
            Err(_) => (
                empty_catalog(),
                Some("The engine did not list its models in time.".to_owned()),
            ),
        };
        // An answer that lost every model says less than the list already held, so it
        // cannot replace it. Nor can a stand-in or a failure.
        if !refresh_can_replace(&catalog, &error) {
            let failure = catalog.fallback.clone().or_else(|| error.clone());
            let mut known = lock(&self.known_models);
            if let Some(stored) = known.get(id) {
                let mut kept = stored.clone();
                kept.error = failure;
                return Ok(kept);
            }
            // A list from another key belongs to a binary or login that is no longer
            // there, so it cannot answer for this one. Only a failed or stand-in
            // read may fall back: a good empty answer means the engine really has
            // no models, and an old list would hide that.
            if failure.is_some()
                && let Some(entry) = self
                    .catalog
                    .load(id)
                    .filter(|entry| entry.key.as_ref() == key.as_ref())
            {
                let mut kept = entry.models;
                kept.error = failure;
                known.insert(id.to_owned(), kept.clone());
                return Ok(kept);
            }
        }
        let fallback = catalog.fallback.is_some();
        let models = EngineModels {
            engine: id.to_owned(),
            source: catalog.source.to_owned(),
            models: catalog.models,
            error: catalog.fallback.or(error),
            checked_at: crate::util::now(),
            fallback,
            options: catalog.options,
            agents: catalog.agents,
            output_styles: catalog.output_styles,
            output_style: catalog.output_style,
            remembered: None,
        };
        if models.error.is_none() {
            if !catalog.commands.is_empty() {
                self.store.add_engine_commands(id, &catalog.commands)?;
            }
            self.store.set_engine_agents(id, &models.agents)?;
            lock(&self.known_models).insert(id.to_owned(), models.clone());
            // An empty answer is not a list worth restoring, so it does not replace
            // the last non-empty one a later failure would fall back to.
            if !models.models.is_empty() {
                self.catalog.save(
                    id,
                    &Entry {
                        key: key.clone(),
                        models: models.clone(),
                    },
                );
            }
        }
        if models.error.is_none() || fallback {
            let cached = CachedModels {
                checked: Instant::now(),
                key: key.filter(|_| !fallback),
                models: models.clone(),
            };
            cache.insert(id.to_owned(), cached);
        }
        Ok(models)
    }

    /// Refuses what the last good list says the model does not offer, without
    /// waiting on an engine. With no list yet, the run's own start checks it.
    pub fn check_selection(&self, engine: &str, selection: &ModelSelection) -> Result<()> {
        match lock(&self.known_models).get(engine) {
            Some(catalog) => crate::agents::selection::check(catalog, selection),
            None => Ok(()),
        }
    }

    /// The last good list an engine gave, without waiting on it. `None` means it has
    /// not answered yet, so a check that cannot wait learns nothing and must accept.
    pub(crate) fn known_models(&self, engine: &str) -> Option<EngineModels> {
        lock(&self.known_models).get(engine).cloned()
    }
}

fn refresh_can_replace(catalog: &ModelCatalog, error: &Option<String>) -> bool {
    error.is_none() && catalog.fallback.is_none() && !catalog.models.is_empty()
}

fn empty_catalog() -> ModelCatalog {
    ModelCatalog {
        source: "none",
        ..ModelCatalog::default()
    }
}

/// A keyed list lasts until its key changes. Anything else ages out.
fn still_good(cached: &mut CachedModels, key: Option<&String>) -> bool {
    let age = cached.checked.elapsed();
    match &cached.key {
        Some(known) if key == Some(known) => {
            cached.checked = Instant::now();
            true
        }
        Some(_) => false,
        None if cached.models.fallback => age < MODELS_RETRY,
        None => age < MODELS_TTL,
    }
}
