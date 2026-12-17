use std::sync::Arc;
use std::time::{Duration, Instant};

use orbyn_contracts::{
    EngineFeedbackReceipt, EngineFeedbackRequest, EngineModels, ModelOption, ModelSelection,
};

use super::super::catalog_cache::Entry;
use super::super::{EngineManager, lock};
use crate::agents::driver::ModelCatalog;
use crate::agents::selection::EFFORT;
use crate::error::{CoreError, Result};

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
/// How long an on-demand variant probe is reused for its connection and model.
const VARIANT_PROBE_TTL: Duration = Duration::from_secs(10 * 60);
/// Most on-demand results kept; the oldest is dropped when full.
const VARIANT_PROBES_MAX: usize = 256;
/// Longest one on-demand probe may take.
const VARIANT_PROBE_TIMEOUT: Duration = Duration::from_secs(20);
/// Most selected/allowed models one catalog read probes on demand.
pub(in crate::agents::engines) const VARIANT_PROBES_PER_READ: usize = 8;
/// Total time one catalog read may spend on on-demand probes.
const VARIANT_PROBES_BUDGET: Duration = Duration::from_secs(25);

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

    /// The engine's catalog plus on-demand variant options for the selected/allowed models. A
    /// model beyond the catalog-wide probe cap gets probed here when it is the one being read,
    /// resolved or validated; unprobed models still offer no variant rather than a generic list.
    pub async fn models_for(
        self: &Arc<Self>,
        id: &str,
        models: &[Option<&str>],
    ) -> Result<EngineModels> {
        let mut catalog = self.models(id, false).await?;
        self.probe_models_into(id, &mut catalog, models).await;
        Ok(catalog)
    }

    /// Probes one model's options on demand (for example an ACP selected model beyond the
    /// catalog probe cap). Results are cached per connection and model, one probe runs at a
    /// time, and an accepted variant list is merged into the cached catalogs so later reads and
    /// checks see the same answer. A failed probe is not cached and is reported to the caller.
    pub async fn probe_model_options(
        &self,
        engine: &str,
        model: &str,
    ) -> Result<Option<ModelOption>> {
        let key = (engine.to_owned(), model.to_owned());
        if let Some(cached) = self.cached_variant(&key) {
            return Ok(cached);
        }
        let _gate = self.probe_gate.lock().await;
        if let Some(cached) = self.cached_variant(&key) {
            return Ok(cached);
        }
        let driver = self.driver(engine)?;
        let probe =
            tokio::time::timeout(VARIANT_PROBE_TIMEOUT, driver.probe_model_options(model)).await;
        let option = match probe {
            Ok(Ok(option)) => option,
            Ok(Err(error)) => return Err(error),
            Err(_) => {
                return Err(CoreError::EngineUnavailable(format!(
                    "The engine did not answer the variant probe for {model} in time."
                )));
            }
        };
        self.store_variant(&key, option.clone());
        self.merge_cached_variant(engine, model, option.as_ref())
            .await;
        Ok(option)
    }

    /// Probes the selected/allowed models that still have no variant options in `catalog`.
    /// Returns short readback notes for behavior views: what was probed on demand, or why no
    /// variant is offered. Unlisted models are not probed, and the bounded budget/order keeps
    /// the first requested model from being starved by later ones.
    pub async fn probe_models_into(
        &self,
        engine: &str,
        catalog: &mut EngineModels,
        models: &[Option<&str>],
    ) -> Vec<String> {
        let mut notes = Vec::new();
        // Only OpenCode's ACP path has model-specific variants to discover on demand; every
        // other engine keeps the catalog-wide probe answer and its existing behavior notes.
        let Ok(driver) = self.driver(engine) else {
            return notes;
        };
        if driver.family() != "opencode" {
            return notes;
        }
        let mut candidates: Vec<String> = Vec::new();
        for model in models.iter().flatten() {
            let model = model.trim();
            if !model.is_empty() && !candidates.iter().any(|seen| seen == model) {
                candidates.push(model.to_owned());
            }
        }
        if let Some(default) = catalog
            .models
            .iter()
            .find(|model| model.is_default)
            .or_else(|| catalog.models.first())
            .map(|model| model.id.clone())
            && !candidates.contains(&default)
        {
            candidates.push(default);
        }
        let deadline = Instant::now() + VARIANT_PROBES_BUDGET;
        let mut probes = 0;
        for model in candidates {
            if probes >= VARIANT_PROBES_PER_READ {
                break;
            }
            let Some(known) = catalog.models.iter().find(|known| known.id == model) else {
                continue;
            };
            if known.options.iter().any(|option| option.id == EFFORT) {
                // A cached probe means this variant list was discovered on demand rather
                // than by the catalog-wide probe; say so in the behavior readback.
                if self
                    .cached_variant(&(engine.to_owned(), model.clone()))
                    .is_some()
                {
                    notes.push(format!(
                        "Variant options for {model} were discovered on demand for this selected model."
                    ));
                }
                continue;
            }
            probes += 1;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                notes.push(format!(
                    "Variant options for {model} were not probed in time; no variant is offered."
                ));
                break;
            }
            match tokio::time::timeout(remaining, self.probe_model_options(engine, &model)).await {
                Ok(Ok(Some(option))) => {
                    merge_variant(catalog, &model, Some(&option));
                    notes.push(format!(
                        "Variant options for {model} were discovered on demand for this selected model."
                    ));
                }
                Ok(Ok(None)) => {
                    merge_variant(catalog, &model, None);
                    notes.push(format!(
                        "No variant is offered for {model}: the engine accepted none."
                    ));
                }
                Ok(Err(error)) => notes.push(format!(
                    "Variant options for {model} could not be retrieved ({}); no variant is offered.",
                    error.public_message()
                )),
                Err(_) => {
                    notes.push(format!(
                        "Variant options for {model} were not probed in time; no variant is offered."
                    ));
                    break;
                }
            }
        }
        notes
    }

    fn cached_variant(&self, key: &(String, String)) -> Option<Option<ModelOption>> {
        let mut cache = lock(&self.variant_probes);
        cache.retain(|_, (_, at)| at.elapsed() < VARIANT_PROBE_TTL);
        cache.get(key).map(|(option, _)| option.clone())
    }

    fn store_variant(&self, key: &(String, String), option: Option<ModelOption>) {
        let mut cache = lock(&self.variant_probes);
        if cache.len() >= VARIANT_PROBES_MAX && !cache.contains_key(key) {
            let oldest = cache
                .iter()
                .min_by_key(|(_, (_, at))| *at)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                cache.remove(&oldest);
            }
        }
        cache.insert(key.clone(), (option, Instant::now()));
    }

    /// Merges a probed variant option into the known list, the models cache and the SWR
    /// answer, so a later read or a sync preflight uses the variants discovered here.
    async fn merge_cached_variant(&self, engine: &str, model: &str, option: Option<&ModelOption>) {
        {
            let mut cache = self.models.lock().await;
            if let Some(cached) = cache.get_mut(engine) {
                merge_variant(&mut cached.models, model, option);
            }
        }
        if let Some(known) = lock(&self.known_models).get_mut(engine) {
            merge_variant(known, model, option);
        }
        let key = crate::util::swr::key(&[engine]);
        if let Some(mut current) = self.model_reads.peek(&key) {
            merge_variant(&mut current, model, option);
            self.model_reads.put(&key, current);
        }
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
            favorites: Vec::new(),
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
        let Some(mut catalog) = lock(&self.known_models).get(engine).cloned() else {
            return Ok(());
        };
        // A variant probe run on demand (for a selected model beyond the catalog cap) also
        // answers a sync preflight that cannot wait on the engine.
        let model = selection
            .model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty() && !model.eq_ignore_ascii_case("default"))
            .map(str::to_owned)
            .or_else(|| {
                catalog
                    .models
                    .iter()
                    .find(|model| model.is_default)
                    .or_else(|| catalog.models.first())
                    .map(|model| model.id.clone())
            });
        if let Some(model) = model {
            let cached = self.cached_variant(&(engine.to_owned(), model.clone()));
            if let Some(option) = cached.as_ref() {
                merge_variant(&mut catalog, &model, option.as_ref());
            }
            // An OpenCode model beyond the catalog probe cap can have no variant list yet;
            // a sync preflight must not deny its effort before an on-demand probe ran. The
            // turn's own ACP session validates the value and fails with the engine's error
            // (never a substitute) if the model rejects it.
            let unprobed = cached.is_none()
                && catalog.models.iter().any(|known| {
                    known.id == model && !known.options.iter().any(|o| o.id == EFFORT)
                });
            let opencode = self
                .driver(engine)
                .is_ok_and(|driver| driver.family() == "opencode");
            if unprobed && opencode && selection.effort.is_some() {
                let mut deferred = selection.clone();
                deferred.effort = None;
                return crate::agents::selection::check(&catalog, &deferred);
            }
        }
        crate::agents::selection::check(&catalog, selection)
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

/// Replaces a model's probed effort option in a catalog (`None` removes it: the model accepted
/// no variant). Other options of the model are kept.
fn merge_variant(catalog: &mut EngineModels, model: &str, option: Option<&ModelOption>) {
    let Some(known) = catalog.models.iter_mut().find(|known| known.id == model) else {
        return;
    };
    known.options.retain(|existing| existing.id != EFFORT);
    if let Some(option) = option {
        known.options.push(option.clone());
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
