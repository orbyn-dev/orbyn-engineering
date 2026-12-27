use super::super::*;

impl RunManager {
    /// The selection this run goes out with, checked against the engine's current
    /// list: admission may have had none to hand, and a queued message can outlive
    /// a model. Nothing is asked of the engine when there is nothing to check.
    pub(super) async fn selection_for_run(
        &self,
        thread: &Thread,
        driver: &dyn EngineDriver,
        run: &str,
    ) -> Result<ModelSelection> {
        let chosen = selection::of_thread(thread);
        let keeps = driver.keeps_turn_overrides();
        if !keeps && selection::is_empty(&chosen) {
            return Ok(chosen);
        }
        let catalog = self
            .engines
            .models_for(&thread.engine, &[chosen.model.as_deref()])
            .await?;
        let is_crew_worker = self
            .crew
            .get()
            .and_then(std::sync::Weak::upgrade)
            .is_some_and(|core| core.is_crew_worker_thread(&thread.id));
        let chosen = if self.store.is_preparation_retry(run)? {
            crate::project::project_setup::check_captured_selection(
                &self.store,
                &thread.engine,
                &chosen,
                &catalog,
            )?;
            chosen
        } else if is_crew_worker
            || thread.engine == crate::agents::driver::harness::ORBYN_HARNESS_ENGINE_ID
        {
            // Harness IDs pin a destination. Only admission may resolve that
            // binding, including when a queued turn outlives its model.
            chosen
        } else {
            self.fall_back_if_gone(thread, chosen, &catalog)?
        };
        selection::check(&catalog, &chosen)?;
        Ok(if keeps {
            selection::with_defaults(&catalog, &chosen)
        } else {
            chosen
        })
    }

    /// Runs on `fallback_model` when the engine's own list no longer has the thread's
    /// model. A custom model is on no list, and a stand-in list proves nothing, so
    /// neither counts. The thread keeps its choice for when the model comes back, and
    /// effort and options belonged to the model that is gone.
    fn fall_back_if_gone(
        &self,
        thread: &Thread,
        chosen: ModelSelection,
        catalog: &orbyn_contracts::EngineModels,
    ) -> Result<ModelSelection> {
        let Some(model) = chosen.model.clone() else {
            return Ok(chosen);
        };
        let fallback = crate::settings::preferences::stored_preference(
            &self.store,
            "fallback_model",
            Some(&thread.project_id),
        )?;
        let fallback = fallback.as_str().unwrap_or_default();
        let listed = |id: &str| catalog.models.iter().any(|known| known.id == id);
        let trusted = !catalog.fallback && catalog.error.is_none();
        if fallback.is_empty() || !trusted || listed(&model) || !listed(fallback) {
            return Ok(chosen);
        }
        let customs =
            crate::settings::preferences::stored_preference(&self.store, "custom_models", None)?;
        let custom = customs.as_array().is_some_and(|list| {
            list.iter().any(|item| {
                item["engine"] == thread.engine.as_str() && item["id"] == model.as_str()
            })
        });
        if custom {
            return Ok(chosen);
        }
        self.store.note_thread_event(
            &thread.id,
            "engine.warning",
            json!({ "message": format!("{model} is not available, so this turn runs on {fallback}.") }),
        )?;
        Ok(ModelSelection {
            model: Some(fallback.to_owned()),
            effort: None,
            options: std::collections::BTreeMap::new(),
        })
    }
}
