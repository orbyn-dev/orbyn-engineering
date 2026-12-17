//! Behavior readback and account defaults: the requested/sent/confirmed triple from the last
//! actual turn, the precedence chain (turn override -> pinned assignment -> project role ->
//! account default -> harness default), and the saved account/role defaults. A saved default is
//! a versioned `SelectionRecord`; a model switch invalidates the old effort and options unless
//! the request states new ones, and an unavailable saved choice is preserved with a replacement
//! requested before send rather than silently downgraded.

use std::collections::BTreeMap;

use orbyn_contracts::{
    AppliesTiming, BehaviorWriteResult, EngineControlMatrixEntry, EngineModels, ModelOption,
    ModelSelection, ModelSelectionIdentity, ProjectRoleDefaults, ProviderBehaviorView,
    ReadbackSupport, SelectionRecord, SelectionResolution, SelectionResolveRequest, SelectionValue,
    SetProviderBehavior, SetRoleDefault,
};
use serde_json::json;

use crate::agents::providers::{defaults, instance_store};
use crate::agents::selection as picked;
use crate::app::Core;
use crate::error::{CoreError, Result};

const EFFORT: &str = "effort";
const SERVICE_TIER: &str = "service_tier";

/// The connection a behavior request targets: the base engine or one named instance.
#[derive(Clone, Debug)]
struct Target {
    requested_engine: String,
    connection: Option<String>,
    effective: String,
    family: String,
    provider: String,
}

fn is_authoritative(catalog: &EngineModels) -> bool {
    catalog.source == "engine"
        && !catalog.fallback
        && catalog.error.is_none()
        && !catalog.models.is_empty()
}

fn has_any(record: &SelectionRecord) -> bool {
    !record.model.trim().is_empty() || record.effort.is_some() || !record.options.is_empty()
}

fn record_generation(record: Option<&SelectionRecord>) -> String {
    match record {
        Some(record) => {
            let bytes = serde_json::to_vec(record).unwrap_or_default();
            format!("sha256:{}", crate::util::sha256_hex(&bytes))
        }
        None => "none".to_owned(),
    }
}

fn selection_conflict(current: &str) -> CoreError {
    CoreError::Refused {
        status: 409,
        code: "model_generation_stale",
        message: "The saved model choice changed since it was read. Reload the behavior settings and try again."
            .to_owned(),
        detail: json!({ "current_generation": current }),
    }
}

fn record_to_selection(record: &SelectionRecord) -> ModelSelection {
    let model = record.model.trim();
    ModelSelection {
        model: (!model.is_empty() && !picked::is_default_model_sentinel(model))
            .then(|| model.to_owned()),
        effort: record
            .effort
            .as_ref()
            .map(|effort| effort.id.trim().to_owned())
            .filter(|effort| !effort.is_empty() && !effort.eq_ignore_ascii_case("default")),
        options: record.options.clone(),
    }
}

fn default_model(catalog: &EngineModels) -> Option<String> {
    catalog
        .models
        .iter()
        .find(|model| model.is_default)
        .or_else(|| catalog.models.first())
        .map(|model| model.id.clone())
}

fn find_option<'a>(
    catalog: &'a EngineModels,
    model: Option<&str>,
    id: &str,
) -> Option<&'a ModelOption> {
    let model = model.and_then(|id| catalog.models.iter().find(|model| model.id == id));
    model
        .and_then(|model| model.options.iter().find(|option| option.id == id))
        .or_else(|| catalog.options.iter().find(|option| option.id == id))
}

fn identity(target: &Target, model: &str) -> ModelSelectionIdentity {
    ModelSelectionIdentity {
        model: model.to_owned(),
        runtime_version: None,
        host: Some("local".to_owned()),
        profile: target.connection.clone(),
        connection: target.connection.clone(),
        backend: None,
        config_generation: 0,
    }
}

/// The harness default: the engine's default model and its advertised default effort.
mod resolve;
use resolve::{build_options, resolve_layers};

impl Core {
    fn behavior_target(&self, engine_id: &str, account: Option<&str>) -> Result<Target> {
        let account = account.map(str::trim).filter(|one| !one.is_empty());
        let effective = account.unwrap_or(engine_id).to_owned();
        let instance = instance_store::list(&self.store)?
            .into_iter()
            .find(|instance| instance.id == effective);
        let driver = self.engines.driver(&effective)?;
        let family = instance
            .as_ref()
            .map(|instance| instance.driver.clone())
            .unwrap_or_else(|| driver.family());
        let connection = instance.as_ref().map(|instance| instance.id.clone());
        let provider = instance
            .as_ref()
            .map(|instance| instance.driver.clone())
            .unwrap_or_else(|| engine_id.to_owned());
        Ok(Target {
            requested_engine: engine_id.to_owned(),
            connection,
            effective,
            family,
            provider,
        })
    }

    async fn behavior_capability(&self, target: &Target) -> Result<EngineControlMatrixEntry> {
        let matrix = self.engine_capabilities().await?;
        if let Some(entry) = matrix
            .entries
            .iter()
            .find(|entry| entry.engine == target.effective)
            .or_else(|| {
                matrix
                    .entries
                    .iter()
                    .find(|entry| entry.engine == target.family)
            })
            .cloned()
        {
            return Ok(entry);
        }
        let driver = self.engines.driver(&target.effective)?;
        Ok(crate::agents::capabilities::declaration(
            &target.effective,
            Some(driver.descriptor().tier),
        ))
    }

    fn role_default_for(
        &self,
        project_id: Option<&str>,
        role: Option<&str>,
    ) -> Result<Option<SelectionRecord>> {
        let (Some(project), Some(role)) = (project_id, role) else {
            return Ok(None);
        };
        if !defaults::valid_role_slug(role) {
            return Ok(None);
        }
        Ok(defaults::read_role_defaults(&self.store, project)?.remove(role))
    }

    /// The behavior read for a connection: saved account default, the controls with the last
    /// actual turn's requested/sent/confirmed values, and any saved value no longer offered.
    pub async fn provider_behavior(
        &self,
        engine_id: &str,
        account: Option<&str>,
        project_id: Option<&str>,
        role: Option<&str>,
    ) -> Result<ProviderBehaviorView> {
        let target = self.behavior_target(engine_id, account)?;
        let account_default = defaults::account_default(&self.store, &target.effective)?;
        let role_default = self.role_default_for(project_id, role)?;
        let last = self.store.last_engine_selection(&target.effective)?;
        // Probe the models the layers can select on demand (for example an OpenCode model
        // beyond the catalog-wide probe cap), so its real variant list is offered here.
        let candidates = [
            account_default.as_ref().map(|record| record.model.as_str()),
            role_default.as_ref().map(|record| record.model.as_str()),
            last.as_ref().and_then(|last| last.model.as_deref()),
        ];
        let (catalog, probe_notes) = self
            .engine_models_for(&target.effective, &candidates)
            .await?;
        let capability = self.behavior_capability(&target).await?;
        let resolved = resolve_layers(
            &target,
            &catalog,
            account_default.as_ref(),
            role_default.as_ref(),
            None,
            None,
            false,
            self.engines
                .driver(&target.effective)?
                .keeps_turn_overrides(),
            capability.readback,
        );
        let generation = record_generation(account_default.as_ref());
        let selected_model = resolved.selected.model.trim();
        let effective_model = if selected_model.is_empty() {
            default_model(&catalog)
        } else {
            Some(selected_model.to_owned())
        };
        let model = effective_model.clone();
        let options = build_options(
            &catalog,
            &capability,
            account_default.as_ref(),
            last.as_ref(),
            &resolved.unavailable,
            effective_model.as_deref(),
        );
        let mut notes = resolved.notes.clone();
        notes.extend(probe_notes);
        let native_policy = self.provider_native_policy(&target.effective, project_id)?;
        if last.is_none() {
            notes.push(
                "No turn has been sent for this connection yet; sent and confirmed are absent."
                    .to_owned(),
            );
        }
        if last.is_some() && capability.readback == ReadbackSupport::Unconfirmed {
            notes.push(
                "This engine cannot report applied values; confirmed shows unconfirmed.".to_owned(),
            );
        }
        if capability.unverified {
            notes.push("The control claims for this runtime version are unverified.".to_owned());
        }
        if account_default.is_none() {
            notes.push("No Orbyn-only account default is saved for this connection; the harness default applies.".to_owned());
        }
        if target.family == "codex"
            && let Some(connection) = target.connection.as_deref()
            && let Ok(instances) = instance_store::list(&self.store)
            && instances.into_iter().any(|instance| {
                instance.id == connection && instance_store::declared_endpoint(&instance).is_some()
            })
        {
            notes.push(
                "This connection's declared server URL is passed to Codex as `openai_base_url` launch configuration on model turns."
                    .to_owned(),
            );
        }
        Ok(ProviderBehaviorView {
            engine: target.requested_engine,
            account: target.connection,
            model,
            options,
            saved_unavailable: resolved.unavailable,
            selection: resolved.selected,
            generation,
            layers: resolved.layers,
            readback: capability.readback,
            applies: AppliesTiming::NextTurn,
            notes,
            native_policy,
        })
    }

    /// Saves the Orbyn-only account default for a connection. Omitted fields keep their saved
    /// value; a changed model drops the old effort and options unless new ones are stated.
    pub async fn set_provider_behavior(
        &self,
        engine_id: &str,
        request: &SetProviderBehavior,
    ) -> Result<BehaviorWriteResult> {
        let target = self.behavior_target(engine_id, request.account.as_deref())?;
        let previous = defaults::account_default(&self.store, &target.effective)?;
        let generation = record_generation(previous.as_ref());
        if let Some(expected) = request.expected_generation.as_deref()
            && expected != generation
        {
            return Err(selection_conflict(&generation));
        }
        let previous_model = previous
            .as_ref()
            .map(|record| record.model.trim().to_owned())
            .unwrap_or_default();
        let previous_effort = previous.as_ref().and_then(|record| record.effort.clone());
        let previous_options = previous
            .as_ref()
            .map(|record| record.options.clone())
            .unwrap_or_default();
        let model = match request.model.as_deref().map(str::trim) {
            Some(raw)
                if raw.is_empty()
                    || raw.eq_ignore_ascii_case("default")
                    || picked::is_default_model_sentinel(raw) =>
            {
                String::new()
            }
            Some(raw) => raw.to_owned(),
            None => previous_model.clone(),
        };
        let model_changed = model != previous_model;
        let candidates = [
            (!model.is_empty()).then_some(model.as_str()),
            (!previous_model.is_empty()).then_some(previous_model.as_str()),
        ];
        let (catalog, _) = self
            .engine_models_for(&target.effective, &candidates)
            .await?;
        let effort = match request.effort.as_deref().map(str::trim) {
            Some(raw) if raw.is_empty() || raw.eq_ignore_ascii_case("default") => None,
            Some(raw) => Some(SelectionValue {
                id: raw.to_owned(),
                label: None,
            }),
            None => {
                if model_changed {
                    None
                } else {
                    previous_effort
                }
            }
        };
        let options = match &request.options {
            Some(map) => {
                let mut out = BTreeMap::new();
                for (key, value) in map {
                    let key = key.trim();
                    let value = value.trim();
                    if key.is_empty() {
                        return Err(CoreError::Invalid("An option id cannot be empty.".into()));
                    }
                    if key == EFFORT {
                        return Err(CoreError::Invalid(
                            "Use `effort` for the effort setting.".into(),
                        ));
                    }
                    if value.is_empty() {
                        continue;
                    }
                    out.insert(key.to_owned(), value.to_owned());
                }
                out
            }
            None => {
                if model_changed {
                    BTreeMap::new()
                } else {
                    previous_options
                }
            }
        };
        let record = SelectionRecord {
            version: orbyn_contracts::SELECTION_RECORD_VERSION,
            provider: target.provider.clone(),
            model: model.clone(),
            effort,
            options,
            identity: Some(identity(&target, &model)),
            legacy_original: None,
        };
        if is_authoritative(&catalog)
            && !model.is_empty()
            && !catalog.models.iter().any(|known| known.id == model)
        {
            return Err(CoreError::UnsupportedOption(format!(
                "{model} is not in this engine's model list. Choose an offered model, or add it as a custom model."
            )));
        }
        picked::check(&catalog, &record_to_selection(&record))?;
        defaults::save_account_default(self, &target.effective, &record)?;
        let requested = record_to_selection(&record);
        let sent = if self
            .engines
            .driver(&target.effective)?
            .keeps_turn_overrides()
        {
            picked::with_defaults(&catalog, &requested)
        } else {
            requested.clone()
        };
        Ok(BehaviorWriteResult {
            generation: record_generation(Some(&record)),
            selection: record,
            requested,
            sent,
            confirmed: None,
        })
    }

    /// Clears the Orbyn-only account default for a connection; the harness default applies again.
    pub fn clear_provider_behavior(&self, engine_id: &str, account: Option<&str>) -> Result<()> {
        let target = self.behavior_target(engine_id, account)?;
        defaults::clear_account_default(self, &target.effective)
    }

    /// Resolves a selection from optional layers without saving anything.
    pub async fn resolve_provider_behavior(
        &self,
        engine_id: &str,
        request: &SelectionResolveRequest,
    ) -> Result<SelectionResolution> {
        let target = self.behavior_target(engine_id, request.account.as_deref())?;
        let account_default = defaults::account_default(&self.store, &target.effective)?;
        let role_default =
            self.role_default_for(request.project_id.as_deref(), request.role.as_deref())?;
        let candidates = [
            request
                .turn_override
                .as_ref()
                .map(|record| record.model.as_str()),
            request.pinned.as_ref().map(|record| record.model.as_str()),
            role_default.as_ref().map(|record| record.model.as_str()),
            account_default.as_ref().map(|record| record.model.as_str()),
        ];
        let (catalog, probe_notes) = self
            .engine_models_for(&target.effective, &candidates)
            .await?;
        let capability = self.behavior_capability(&target).await?;
        let mut resolution = resolve_layers(
            &target,
            &catalog,
            account_default.as_ref(),
            role_default.as_ref(),
            request.turn_override.as_ref(),
            request.pinned.as_ref(),
            request.running,
            self.engines
                .driver(&target.effective)?
                .keeps_turn_overrides(),
            capability.readback,
        );
        resolution.notes.extend(probe_notes);
        Ok(resolution)
    }

    /// A project's role defaults.
    pub fn project_role_defaults(&self, project_id: &str) -> Result<ProjectRoleDefaults> {
        self.store.project(project_id)?;
        Ok(ProjectRoleDefaults {
            project_id: project_id.to_owned(),
            roles: defaults::read_role_defaults(&self.store, project_id)?,
        })
    }

    /// Saves one project role default selection after validating it against its provider's list.
    pub async fn set_project_role_default(
        &self,
        project_id: &str,
        role: &str,
        request: &SetRoleDefault,
    ) -> Result<ProjectRoleDefaults> {
        self.store.project(project_id)?;
        let record = &request.selection;
        if record.version != orbyn_contracts::SELECTION_RECORD_VERSION {
            return Err(CoreError::Invalid(format!(
                "A selection record must be version {}.",
                orbyn_contracts::SELECTION_RECORD_VERSION
            )));
        }
        let provider = record.provider.trim();
        if provider.is_empty() {
            return Err(CoreError::Invalid(
                "A project role default names its provider.".into(),
            ));
        }
        let model = record.model.trim();
        let (catalog, _) = self
            .engine_models_for(provider, &[(!model.is_empty()).then_some(model)])
            .await?;
        if is_authoritative(&catalog)
            && !record.model.trim().is_empty()
            && !catalog
                .models
                .iter()
                .any(|known| known.id == record.model.trim())
        {
            return Err(CoreError::UnsupportedOption(format!(
                "{} is not in {provider}'s model list.",
                record.model.trim()
            )));
        }
        picked::check(&catalog, &record_to_selection(record))?;
        let roles = defaults::save_role_default(self, project_id, role, record)?;
        Ok(ProjectRoleDefaults {
            project_id: project_id.to_owned(),
            roles,
        })
    }

    /// Clears one project role default.
    pub fn clear_project_role_default(
        &self,
        project_id: &str,
        role: &str,
    ) -> Result<ProjectRoleDefaults> {
        self.store.project(project_id)?;
        let roles = defaults::clear_role_default(self, project_id, role)?;
        Ok(ProjectRoleDefaults {
            project_id: project_id.to_owned(),
            roles,
        })
    }
}

#[cfg(test)]
mod tests;
