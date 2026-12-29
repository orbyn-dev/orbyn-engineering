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
        retry: bool,
    ) -> Result<(ModelSelection, bool)> {
        let chosen = selection::of_thread(thread);
        let keeps = driver.keeps_turn_overrides();
        if !keeps && selection::is_empty(&chosen) {
            return Ok((chosen, false));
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
        let (chosen, fallback) = if self.store.is_preparation_retry(run)? {
            crate::project::project_setup::check_captured_selection(
                &self.store,
                &thread.engine,
                &chosen,
                &catalog,
            )?;
            (chosen, false)
        } else if is_crew_worker
            || thread.engine == crate::agents::driver::harness::ORBYN_HARNESS_ENGINE_ID
        {
            // Harness IDs pin a destination. Only admission may resolve that
            // binding, including when a queued turn outlives its model.
            (chosen, false)
        } else {
            self.fall_back_if_gone(thread, chosen, &catalog, run, retry)?
        };
        selection::check(&catalog, &chosen)?;
        let driver = if keeps {
            selection::with_defaults(&catalog, &chosen)
        } else {
            chosen
        };
        Ok((driver, fallback))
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
        run: &str,
        retry: bool,
    ) -> Result<(ModelSelection, bool)> {
        let Some(model) = chosen.model.clone() else {
            return Ok((chosen, false));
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
            return Ok((chosen, false));
        }
        let customs =
            crate::settings::preferences::stored_preference(&self.store, "custom_models", None)?;
        let custom = customs.as_array().is_some_and(|list| {
            list.iter().any(|item| {
                item["engine"] == thread.engine.as_str() && item["id"] == model.as_str()
            })
        });
        if custom {
            return Ok((chosen, false));
        }
        self.store.append_run_event(
            run,
            &AgUiEvent::Custom {
                name: "engine.warning".into(),
                value: json!({
                    "message": format!("{model} is not available, so this turn runs on {fallback}."),
                    "attempt": if retry { 2 } else { 1 },
                }),
            },
        )?;
        Ok((
            ModelSelection {
                model: Some(fallback.to_owned()),
                effort: None,
                options: std::collections::BTreeMap::new(),
            },
            true,
        ))
    }

    /// Record only what Core knows when the driver accepts a start. A driver
    /// may translate these options, and a provider may apply its own defaults.
    pub(super) fn record_selection(
        &self,
        thread: &Thread,
        run: &str,
        retry: bool,
        chosen: &ModelSelection,
        fallback: bool,
        handle: &RunHandle,
    ) -> Result<()> {
        let mut route = json!({
            "attempt": if retry { 2 } else { 1 },
            "requested": identifiers(thread.model.as_deref(), thread.effort.as_deref()),
            "driver": identifiers(chosen.model.as_deref(), chosen.effort.as_deref()),
        });
        if fallback {
            route["fallback"] = json!("model_unavailable");
        }
        // A custom event predating Core's reservation of the name is not evidence.
        // This marker permits a later receipt, without promising readback.
        if thread.engine == crate::agents::driver::harness::ORBYN_HARNESS_ENGINE_ID {
            route["responses_settings"] = json!(true);
        }
        // Preserve the exact selection shape for resume and handoff readers.
        let events = [
            AgUiEvent::Custom {
                name: "engine.selection".into(),
                value: json!(chosen),
            },
            AgUiEvent::Custom {
                name: "engine.routing".into(),
                value: route,
            },
        ];
        if let Err(error) = self.store.append_run_events(run, &events) {
            handle.cancel.cancel();
            handle.task.abort();
            return Err(error);
        }
        Ok(())
    }
}

pub(super) fn responses_event(
    settings: crate::agents::driver::harness::responses_transport::ResponsesSettings,
    retry: bool,
) -> AgUiEvent {
    let (sent, reported) = settings.into_choices();
    let choice = |s: ModelSelection| identifiers(s.model.as_deref(), s.effort.as_deref());
    AgUiEvent::Custom {
        name: "engine.responses_settings".into(),
        value: json!({
            "attempt": if retry { 2 } else { 1 },
            "sent": choice(sent),
            "reported": choice(reported),
        }),
    }
}

// No provider payloads, arbitrary driver options, free text or credentials.
fn identifiers(model: Option<&str>, effort: Option<&str>) -> ModelSelection {
    let id = |value: Option<&str>| {
        value
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 256
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-:/+".contains(&b))
                    && !s.contains("://")
                    && orbyn_redaction::Redactor::locked().spans(s).is_empty()
            })
            .map(str::to_owned)
    };
    ModelSelection {
        model: id(model),
        effort: id(effort),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routing_omits_non_identifiers_and_credentials() {
        for value in [
            "",
            "a b",
            "https://host",
            "a@b.test",
            &"x".repeat(257),
            &format!("ghp_{}", "a".repeat(36)),
        ] {
            assert_eq!(json!(identifiers(Some(value), Some(value))), json!({}));
        }
    }

    #[tokio::test]
    async fn a_rejected_selection_append_stops_the_started_driver() {
        use crate::conversation::runs::tests::{finished, fixture};
        let f = fixture(finished()).await;
        let thread = f.core.store.thread(&f.thread).unwrap();
        let handle = RunHandle {
            cancel: CancellationToken::new(),
            task: tokio::spawn(std::future::pending()),
            input: None,
            control: None,
        };
        let result = f.core.runs.record_selection(
            &thread,
            "missing-run",
            false,
            &ModelSelection::default(),
            false,
            &handle,
        );
        assert!(result.is_err());
        assert!(handle.cancel.is_cancelled());
        assert!(handle.task.await.unwrap_err().is_cancelled());
    }
}
