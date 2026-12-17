//! Core-facing config ownership: resolve a provider's profile, read its effective view,
//! preview, write and reset it. The format adapters and view building live in the parent module.

use std::collections::BTreeMap;

use orbyn_contracts::{
    ProviderConfigResetRequest, ProviderConfigRestoreRequest, ProviderConfigView,
    ProviderConfigWriteRequest, ProviderNativePolicy, SelectionRecord,
};

use super::*;
use crate::agents::providers::{defaults, instance_store};
use crate::app::Core;

fn orbyn_defaults_for(
    kind: AdapterKind,
    record: Option<&SelectionRecord>,
    engine: &str,
    family: &str,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(record) = record.filter(|record| defaults::provider_matches(record, engine, family))
    else {
        return out;
    };
    let model = record.model.trim();
    if !model.is_empty() {
        out.insert("model".to_owned(), model.to_owned());
    }
    if kind == AdapterKind::CodexToml
        && let Some(effort) = &record.effort
    {
        let id = effort.id.trim();
        if !id.is_empty() {
            out.insert("model_reasoning_effort".to_owned(), id.to_owned());
        }
    }
    out
}

impl Core {
    fn config_paths(&self) -> ConfigPaths {
        ConfigPaths {
            provider_home: self.config.provider_home.clone(),
        }
    }

    fn resolve_profile(&self, engine_id: &str) -> Result<Resolution> {
        let instance = instance_store::list(&self.store)?
            .into_iter()
            .find(|instance| instance.id == engine_id);
        let (connection, family, claude_config_dir, display) = match &instance {
            Some(instance) => {
                let driver = self.engines.driver(engine_id)?;
                let display = instance
                    .name
                    .clone()
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| driver.descriptor().name);
                (
                    Some(instance.id.clone()),
                    instance.driver.clone(),
                    instance.config_dir.clone(),
                    display,
                )
            }
            None => {
                let driver = self.engines.driver(engine_id)?;
                (None, driver.family(), None, driver.descriptor().name)
            }
        };
        let paths = self.config_paths();
        let connection_id = connection.clone().unwrap_or_else(|| engine_id.to_owned());
        let unsupported_external = |reason: String, hint: Option<String>| {
            Resolution::Unsupported(Box::new(unsupported_view(
                engine_id,
                connection.as_deref(),
                ConfigUnsupported {
                    reason,
                    reopen_native: true,
                    reopen_hint: hint,
                },
                None,
                None,
                false,
                Vec::new(),
            )))
        };
        match family.as_str() {
            "deepseek" => Ok(Resolution::Unsupported(Box::new(unsupported_view(
                engine_id,
                connection.as_deref(),
                ConfigUnsupported {
                    reason: "DeepSeek Harness runs from Orbyn's bundled runtime and keeps an Orbyn-owned profile. Orbyn does not edit it as a native configuration file."
                        .to_owned(),
                    reopen_native: false,
                    reopen_hint: None,
                },
                None,
                None,
                false,
                Vec::new(),
            )))),
            "codex" => {
                let Some(shared_home) = paths.codex_home() else {
                    return Ok(unsupported_external(
                        "Orbyn could not locate the Codex home folder.".to_owned(),
                        Some("Set CODEX_HOME or edit Codex's own configuration.".to_owned()),
                    ));
                };
                let (path, shared, shared_warning, forced_read_only, scope_note) =
                    match instance.as_ref() {
                        Some(instance) => {
                            let shadow = crate::agents::driver::codex::runtime::shadow_home_dir(
                                &self.config.data_dir,
                                &instance.id,
                            );
                            match crate::agents::driver::codex::runtime::materialize_shadow_home(
                                &shared_home,
                                &shadow,
                            ) {
                                Ok(()) => (
                                    shadow.join("config.toml"),
                                    false,
                                    None,
                                    None,
                                    Some(codex_admin::ISOLATED_NOTE.to_owned()),
                                ),
                                Err(_) => (
                                    shared_home.join("config.toml"),
                                    true,
                                    Some(codex_admin::SHARED_FALLBACK_REASON.to_owned()),
                                    Some(codex_admin::SHARED_FALLBACK_REASON.to_owned()),
                                    None,
                                ),
                            }
                        }
                        None => (
                            shared_home.join("config.toml"),
                            true,
                            Some(codex_admin::SHARED_BASE_WARNING.to_owned()),
                            None,
                            None,
                        ),
                    };
                let record = defaults::account_default(&self.store, &connection_id)?;
                let orbyn_defaults =
                    orbyn_defaults_for(AdapterKind::CodexToml, record.as_ref(), engine_id, &family);
                Ok(Resolution::Supported(Box::new(ProfilePlan {
                    engine: engine_id.to_owned(),
                    connection,
                    kind: AdapterKind::CodexToml,
                    path,
                    orbyn_defaults,
                    managed_policy: None,
                    admin: Some(paths.codex_admin_paths()),
                    shared,
                    shared_warning,
                    forced_read_only,
                    scope_note,
                    data_dir: self.config.data_dir.clone(),
                })))
            }
            "claude" => {
                let Some(path) = paths.claude_settings(claude_config_dir.as_deref()) else {
                    return Ok(unsupported_external(
                        "Orbyn could not locate Claude's settings folder.".to_owned(),
                        Some("Set CLAUDE_CONFIG_DIR or edit Claude's own configuration.".to_owned()),
                    ));
                };
                let record = defaults::account_default(&self.store, &connection_id)?;
                let orbyn_defaults =
                    orbyn_defaults_for(AdapterKind::ClaudeJson, record.as_ref(), engine_id, &family);
                Ok(Resolution::Supported(Box::new(ProfilePlan {
                    engine: engine_id.to_owned(),
                    connection,
                    kind: AdapterKind::ClaudeJson,
                    path,
                    orbyn_defaults,
                    managed_policy: paths.claude_managed_settings(),
                    admin: None,
                    shared: false,
                    shared_warning: None,
                    forced_read_only: None,
                    scope_note: None,
                    data_dir: self.config.data_dir.clone(),
                })))
            }
            _ => Ok(unsupported_external(
                format!(
                    "Orbyn does not edit {display}'s configuration yet. Use the provider's own configuration instead."
                ),
                Some("Open the provider's own settings or configuration file, then recheck.".to_owned()),
            )),
        }
    }

    /// Effective configuration ownership for an engine or connection, with sources, locks
    /// and overrides. A profile Orbyn cannot read safely is reported as not editable, with
    /// the reason, rather than guessed at.
    /// Read-only provider-native MCP and permission policy for one connection. Absent for
    /// providers without a readable native policy; never edits and never returns secrets,
    /// commands, URLs, env values, rule text or paths. Claude's project `.mcp.json` is read
    /// only from the store's project path for a validated `project_id`.
    pub fn provider_native_policy(
        &self,
        engine_id: &str,
        project_id: Option<&str>,
    ) -> Result<Option<ProviderNativePolicy>> {
        let plan = match self.resolve_profile(engine_id)? {
            Resolution::Supported(plan) => *plan,
            Resolution::Unsupported(_) => return Ok(None),
        };
        let project_path = project_id
            .and_then(|id| self.store.project(id).ok())
            .map(|project| std::path::PathBuf::from(project.path));
        Ok(Some(native_policy::read(&plan, project_path.as_deref())))
    }

    pub async fn provider_config(&self, engine_id: &str) -> Result<ProviderConfigView> {
        let plan = match self.resolve_profile(engine_id)? {
            Resolution::Supported(plan) => *plan,
            Resolution::Unsupported(view) => {
                return Ok(self.with_codex_endpoint_note(engine_id, *view));
            }
        };
        let raw = match atomic::read_profile(&plan.path) {
            Ok(raw) => raw,
            Err(reason) => {
                return Ok(self
                    .with_codex_endpoint_note(engine_id, read_failure_view(&plan, &reason, true)));
            }
        };
        match read_snapshot(&plan, &raw) {
            Ok(snapshot) => {
                Ok(self.with_codex_endpoint_note(engine_id, build_view(&plan, &raw, &snapshot)))
            }
            Err(reason) => Ok(self.with_codex_endpoint_note(
                engine_id,
                read_failure_view(&plan, &reason, raw.exists),
            )),
        }
    }

    /// A Codex connection's declared `server_url` is passed to Codex as `openai_base_url`
    /// launch configuration and wins over any `openai_base_url` in this profile. Say so in the
    /// config readback so the file view and the launch configuration do not contradict each other.
    fn with_codex_endpoint_note(
        &self,
        engine_id: &str,
        mut view: ProviderConfigView,
    ) -> ProviderConfigView {
        let Ok(instances) = instance_store::list(&self.store) else {
            return view;
        };
        let target = view.connection.as_deref().unwrap_or(engine_id);
        let Some(instance) = instances
            .into_iter()
            .find(|instance| instance.id == target && instance.driver == "codex")
        else {
            return view;
        };
        if instance_store::declared_endpoint(&instance).is_some() {
            view.notes.push(
                "This Codex connection declares a server URL; Orbyn passes it to Codex as `openai_base_url` launch configuration, which overrides any `openai_base_url` in this profile for model turns."
                    .to_owned(),
            );
        }
        view
    }

    /// Previews managed-key edits against the current profile. Writes nothing.
    pub async fn preview_provider_config(
        &self,
        engine_id: &str,
        request: &ProviderConfigPreviewRequest,
    ) -> Result<ProviderConfigPreview> {
        let plan = self.supported_plan(engine_id)?;
        plan.preview(request)
    }

    /// Writes managed-key edits atomically, refusing a changed file and preserving comments
    /// and unknown fields. Returns the new effective view.
    pub async fn write_provider_config(
        &self,
        engine_id: &str,
        request: &ProviderConfigWriteRequest,
    ) -> Result<ProviderConfigApplyResult> {
        let plan = self.supported_plan(engine_id)?;
        let result = plan.write_with_mcp(
            &request.edits,
            &request.mcp_edits,
            false,
            &request.expected_generation,
        )?;
        if !result.unchanged {
            self.engines.invalidate().await;
        }
        Ok(result)
    }

    /// Removes every managed key from the profile, returning it to Orbyn-only or provider
    /// defaults. Other keys, tables and comments stay untouched.
    pub async fn reset_provider_config(
        &self,
        engine_id: &str,
        request: &ProviderConfigResetRequest,
    ) -> Result<ProviderConfigApplyResult> {
        let plan = self.supported_plan(engine_id)?;
        let result = plan.reset(&request.expected_generation)?;
        if !result.unchanged {
            self.engines.invalidate().await;
        }
        Ok(result)
    }

    /// Restores the prior profile version kept from the last successful write or reset.
    /// Requires the current generation (`409 config_conflict` when the file changed), refuses
    /// a missing/expired snapshot (`404 no_previous_version`) or an unreadable one
    /// (`422 previous_unreadable`), and honours current managed policy locks.
    pub async fn restore_provider_config(
        &self,
        engine_id: &str,
        request: &ProviderConfigRestoreRequest,
    ) -> Result<ProviderConfigApplyResult> {
        let plan = self.supported_plan(engine_id)?;
        let result = plan.restore(&request.expected_generation)?;
        self.engines.invalidate().await;
        Ok(result)
    }

    fn supported_plan(&self, engine_id: &str) -> Result<ProfilePlan> {
        match self.resolve_profile(engine_id)? {
            Resolution::Supported(plan) => Ok(*plan),
            Resolution::Unsupported(view) => {
                let reason = view
                    .unsupported
                    .map(|unsupported| unsupported.reason)
                    .unwrap_or_else(|| {
                        "Orbyn does not edit this provider's configuration.".to_owned()
                    });
                Err(CoreError::Unsupported(reason))
            }
        }
    }
}

pub(super) fn layer_of(
    snapshot: &Snapshot,
    key: &str,
    orbyn_default: Option<&String>,
) -> Vec<(ConfigValueSource, Option<String>, String)> {
    let mut layers = Vec::new();
    if let Some(locked) = snapshot.locks.get(key) {
        layers.push((
            ConfigValueSource::ManagedPolicy,
            snapshot.lock_source.clone(),
            locked.clone(),
        ));
    }
    if let Some(value) = orbyn_default {
        layers.push((ConfigValueSource::OrbynDefault, None, value.clone()));
    }
    let base = snapshot.base.get(key);
    if snapshot.profile_overrides.contains(key) {
        if let Some(value) = snapshot.profile.get(key) {
            layers.push((
                ConfigValueSource::HarnessProfileNamed,
                snapshot.active_profile.clone(),
                value.clone(),
            ));
        }
        if let Some(value) = base {
            layers.push((ConfigValueSource::HarnessProfile, None, value.clone()));
        }
    } else if let Some(value) = snapshot.profile.get(key) {
        layers.push((ConfigValueSource::HarnessProfile, None, value.clone()));
    }
    layers
}

pub(super) fn normalize_edits(
    kind: AdapterKind,
    edits: &[ConfigEdit],
    reset: bool,
) -> Result<BTreeMap<String, Option<String>>> {
    if reset && !edits.is_empty() {
        return Err(invalid("Send either edits or reset, not both.".to_owned()));
    }
    if reset {
        return Ok(kind
            .managed_keys()
            .into_iter()
            .map(|key| (key.key, None))
            .collect());
    }
    let mut out = BTreeMap::new();
    for edit in edits {
        if out.contains_key(&edit.key) {
            return Err(invalid(format!("`{}` is listed twice.", edit.key)));
        }
        let value = edit.value.as_deref().map(str::trim);
        if value == Some("") {
            return Err(invalid(format!(
                "The value for `{}` is empty. Clear the key instead.",
                edit.key
            )));
        }
        kind.check_edit(&edit.key, value).map_err(invalid)?;
        out.insert(edit.key.clone(), value.map(str::to_owned));
    }
    Ok(out)
}

pub(super) fn effective_value(
    snapshot: &Snapshot,
    key: &str,
    orbyn: &BTreeMap<String, String>,
) -> Option<String> {
    snapshot
        .locks
        .get(key)
        .cloned()
        .or_else(|| orbyn.get(key).cloned())
        .or_else(|| snapshot.profile.get(key).cloned())
}

pub(super) fn invalid(reason: String) -> CoreError {
    CoreError::Invalid(reason)
}

pub(super) fn refused(
    status: u16,
    code: &'static str,
    message: String,
    detail: Value,
) -> CoreError {
    CoreError::Refused {
        status,
        code,
        message,
        detail,
    }
}

pub(super) fn conflict(current: &str, expected: &str) -> CoreError {
    refused(
        409,
        "config_conflict",
        "The profile file changed since it was read. Nothing was written; re-read it and try again."
            .to_owned(),
        serde_json::json!({
            "current_generation": current,
            "expected_generation": expected,
        }),
    )
}

pub(super) fn unreadable_edit(reason: String) -> CoreError {
    CoreError::Unsupported(reason)
}

pub(super) fn changes_for(
    plan: &ProfilePlan,
    snapshot: &Snapshot,
    edits: &BTreeMap<String, Option<String>>,
) -> Vec<ConfigChange> {
    let mut after_base = snapshot.base.clone();
    let mut after_profile = snapshot.profile.clone();
    let mut after_overrides = snapshot.profile_overrides.clone();
    for (key, value) in edits {
        match value {
            Some(value) => {
                if after_overrides.contains(key) {
                    after_profile.insert(key.clone(), value.clone());
                } else {
                    after_base.insert(key.clone(), value.clone());
                    after_profile.insert(key.clone(), value.clone());
                }
            }
            None => {
                after_base.remove(key);
                after_profile.remove(key);
                after_overrides.remove(key);
            }
        }
    }
    let mut changes = Vec::new();
    for managed in plan.kind.managed_keys() {
        let key = managed.key;
        let Some(after) = edits.get(&key) else {
            continue;
        };
        let before = snapshot.profile.get(&key).cloned();
        if before == *after {
            continue;
        }
        let effective_before = effective_value(snapshot, &key, &plan.orbyn_defaults);
        let effective_after = snapshot
            .locks
            .get(&key)
            .cloned()
            .or_else(|| plan.orbyn_defaults.get(&key).cloned())
            .or_else(|| after_profile.get(&key).cloned());
        changes.push(ConfigChange {
            key,
            before,
            after: after.clone(),
            effective_before,
            effective_after,
        });
    }
    changes
}

fn read_failure_view(plan: &ProfilePlan, reason: &str, exists: bool) -> ProviderConfigView {
    unsupported_view(
        &plan.engine,
        plan.connection.as_deref(),
        ConfigUnsupported {
            reason: reason.to_owned(),
            reopen_native: true,
            reopen_hint: Some(
                "Open the provider's own configuration to fix it, then recheck.".to_owned(),
            ),
        },
        Some(plan.kind.format()),
        Some(&plan.path),
        exists,
        Vec::new(),
    )
}
