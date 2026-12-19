//! Plugin catalog, Computer Use settings/grants/history, and Streaming Voice facade on [`Core`].

mod discovery;
pub(crate) mod kernel;
pub mod voice;

#[cfg(test)]
mod projection_tests;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Once, OnceLock};

use orbyn_contracts::{
    AppConsentGrant, ComputerHistoryEntry, ComputerMode, ComputerUseConfig, PluginDescriptor,
    PluginGroup, PluginToggleRequest, PluginsOverview, PolicyEffect, SystemPermissionStatus,
    UpsertAppConsentGrantRequest, VoiceConfig, VoiceEngineKind, VoiceStatus,
};
use regex::Regex;
use serde_json::{Map, Value};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::governance::computer::kernel::{self as ck, StateReq, StateRes};
use crate::redaction::Redactor;

const COMPUTER_USE_ID: &str = "computer_use";
const STREAMING_VOICE_ID: &str = "streaming_voice";
const KERNEL_PROJECTION_ENV: &str = "ORBYN_PLUGINS_KERNEL_PROJECTION";
const KERNEL_CATALOG_BINDINGS: &[(&str, &str)] = &[("sem", "orbyn.vcs.sem")];

impl Core {
    /// Returns the built-in, beta, and discovered installed plugins alongside typed configs.
    pub fn plugins_overview(&self) -> Result<PluginsOverview> {
        let computer_use = self.computer_use_config()?;
        let voice = self.voice_config()?;
        let plugins = self.catalog_plugins(&computer_use, &voice)?;
        Ok(PluginsOverview {
            plugins,
            computer_use,
            voice,
        })
    }

    /// Toggles a plugin on or off and optionally applies plugin-specific configuration.
    pub fn toggle_plugin(
        &self,
        plugin_id: &str,
        req: PluginToggleRequest,
    ) -> Result<PluginDescriptor> {
        let computer_use = self.computer_use_config()?;
        let voice = self.voice_config()?;
        let mut target = self
            .catalog_plugins(&computer_use, &voice)?
            .into_iter()
            .find(|plugin| plugin.id == plugin_id)
            .ok_or_else(|| CoreError::NotFound(format!("Unknown plugin: {plugin_id}")))?;

        match plugin_id {
            COMPUTER_USE_ID => {
                let next = apply_computer_use_toggle(computer_use, req)?;
                target.enabled = self.store.save_computer_use_config(&next)?.enabled;
            }
            STREAMING_VOICE_ID => {
                let next = apply_voice_toggle(voice, req)?;
                target.enabled = self.store.save_voice_config(&next)?.enabled;
            }
            _ => {
                let existing = self
                    .store
                    .get_plugin_state(plugin_id)?
                    .map(|row| row.config_json);
                let merged = merge_plugin_config(existing, req.config)?;
                target.enabled = self
                    .store
                    .upsert_plugin_state(plugin_id, req.enabled, &merged)?
                    .enabled;
            }
        }
        target.always_enableable = true;
        Ok(target)
    }

    /// Reads the persisted Computer Use configuration without touching voice state.
    pub fn computer_use_config(&self) -> Result<ComputerUseConfig> {
        let o = || self.computer_use_config_original().map(StateRes::Config);
        match self.cs_read(StateReq::Config, o)? {
            StateRes::Config(c) => Ok(c),
            _ => unreachable!(),
        }
    }
    fn computer_use_config_original(&self) -> Result<ComputerUseConfig> {
        self.store.computer_use_config()
    }

    /// Normalizes and persists the Computer Use configuration without touching voice state.
    pub fn set_computer_use_config(&self, config: ComputerUseConfig) -> Result<ComputerUseConfig> {
        self.store.save_computer_use_config(&config)
    }

    /// Reports OS permission capability status without spawning subprocesses.
    pub fn computer_permissions(&self) -> SystemPermissionStatus {
        SystemPermissionStatus {
            accessibility: false,
            screen_recording: false,
            microphone: false,
            platform: std::env::consts::OS.to_owned(),
            detail: Some("OS permission status is queried by the desktop shell.".to_owned()),
        }
    }

    /// Lists all Computer Use per-app consent grants.
    pub fn list_computer_grants(&self) -> Result<Vec<AppConsentGrant>> {
        let o = || self.list_computer_grants_original().map(StateRes::Grants);
        match self.cs_read(StateReq::Grants, o)? {
            StateRes::Grants(g) => Ok(g),
            _ => unreachable!(),
        }
    }
    fn list_computer_grants_original(&self) -> Result<Vec<AppConsentGrant>> {
        self.store.list_computer_app_grants()
    }

    /// Validates and persists a Computer Use per-app consent grant.
    pub fn upsert_computer_grant(
        &self,
        req: UpsertAppConsentGrantRequest,
    ) -> Result<AppConsentGrant> {
        self.store.upsert_computer_app_grant(&req)
    }

    /// Deletes a Computer Use per-app consent grant by `app_id`.
    pub fn delete_computer_grant(&self, app_id: &str) -> Result<bool> {
        self.store.delete_computer_app_grant(app_id)
    }

    /// Lists audited `computer.act` events with defense-in-depth redaction on `target`.
    pub fn list_computer_history(
        &self,
        thread_id: Option<&str>,
        limit: u32,
    ) -> Result<Vec<ComputerHistoryEntry>> {
        let req = StateReq::History(thread_id.map(str::to_owned), limit);
        let o = || {
            self.list_computer_history_original(thread_id, limit)
                .map(StateRes::History)
        };
        match self.cs_read(req, o)? {
            StateRes::History(h) => Ok(h),
            _ => unreachable!(),
        }
    }
    fn cs_read(&self, r: StateReq, o: impl FnOnce() -> Result<StateRes>) -> Result<StateRes> {
        if !self.kernel_read_selected(ck::STATE_QUERY_KEY) {
            return o();
        }
        static W: Once = Once::new();
        let rd = ck::ComputerStateReader::for_device(&self.store);
        self.invoke_or_original::<ck::ComputerStateReadQuery>(rd, r, &W, o)
    }
    fn list_computer_history_original(
        &self,
        thread_id: Option<&str>,
        limit: u32,
    ) -> Result<Vec<ComputerHistoryEntry>> {
        let events = self
            .store
            .list_audit_by_action("computer.act", thread_id, limit)?;
        let display_redactor = self.display_redactor()?;
        Ok(events
            .into_iter()
            .map(|event| ComputerHistoryEntry {
                id: event.id.to_string(),
                timestamp: event.ts,
                actor: event.actor,
                app_id: detail_str(&event.detail, "app_id"),
                action: detail_str(&event.detail, "action").unwrap_or(event.action),
                target: redact_history_target(&event.target, &display_redactor),
                decision: detail_str(&event.detail, "app_consent")
                    .or_else(|| detail_str(&event.detail, "reason"))
                    .or_else(|| event.decision.map(policy_effect_wire))
                    .unwrap_or_else(|| "unknown".to_owned()),
                thread_id: event.thread_id,
            })
            .collect())
    }

    /// Reads the persisted Streaming Voice configuration without touching Computer Use state.
    pub fn voice_config(&self) -> Result<VoiceConfig> {
        if self.kernel_read_selected(voice::kernel::VOICE_CONFIG_QUERY_KEY) {
            static WARNED: Once = Once::new();
            let reader = voice::kernel::VoiceConfigReader::for_device(&self.store);
            return self.invoke_or_original::<voice::kernel::VoiceConfigReadQuery>(
                reader,
                (),
                &WARNED,
                || self.voice_config_original(),
            );
        }
        self.voice_config_original()
    }

    pub(crate) fn voice_config_original(&self) -> Result<VoiceConfig> {
        self.store.voice_config()
    }

    /// Validates and persists the Streaming Voice configuration without touching Computer Use state.
    pub fn set_voice_config(&self, mut config: VoiceConfig) -> Result<VoiceConfig> {
        let hotkey = config.hotkey.trim();
        voice::validate_voice_hotkey(hotkey).map_err(CoreError::Invalid)?;
        config.hotkey = hotkey.to_owned();
        self.store.save_voice_config(&config)
    }

    /// Reports the current Streaming Voice readiness and model status.
    pub fn voice_status(&self) -> Result<VoiceStatus> {
        if self.kernel_integration_selected(voice::kernel::VOICE_STATUS_ADAPTER_KEY) {
            let config = self.voice_config()?;
            let snapshot = self.voice.status(&config);
            return Ok(voice::kernel::project_voice_status(&config, snapshot));
        }
        self.voice_status_original()
    }

    pub(crate) fn voice_status_original(&self) -> Result<VoiceStatus> {
        let config = self.voice_config()?;
        Ok(self.voice.status(&config))
    }

    fn catalog_plugins(
        &self,
        computer_use: &ComputerUseConfig,
        voice: &VoiceConfig,
    ) -> Result<Vec<PluginDescriptor>> {
        let overrides: HashMap<String, bool> = self
            .store
            .list_plugin_states()?
            .into_iter()
            .map(|state| (state.plugin_id, state.enabled))
            .collect();

        let mut plugins = builtin_and_beta_plugins(self.config.code_mode, computer_use, voice);
        plugins.extend(discovery::discover_installed_plugins(self));

        for plugin in &mut plugins {
            if plugin.id != COMPUTER_USE_ID
                && plugin.id != STREAMING_VOICE_ID
                && let Some(&enabled) = overrides.get(&plugin.id)
            {
                plugin.enabled = enabled;
            }
            plugin.always_enableable = true;
        }
        if kernel_projection_enabled() {
            project_kernel_catalog(&self.kernel, &mut plugins);
        }
        Ok(plugins)
    }
}

fn kernel_projection_enabled() -> bool {
    parse_kernel_projection_flag(std::env::var(KERNEL_PROJECTION_ENV).ok().as_deref())
}

fn parse_kernel_projection_flag(raw: Option<&str>) -> bool {
    let Some(value) = raw else {
        return true;
    };
    !matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "off"
    )
}

pub(super) fn project_kernel_catalog(
    registry: &kernel::Registry,
    plugins: &mut [PluginDescriptor],
) {
    let reports = registry.plugins();
    if reports.is_empty() {
        return;
    }
    let by_id: HashMap<&str, &kernel::KernelPluginReport> = reports
        .iter()
        .map(|report| (report.descriptor.id, report))
        .collect();
    for plugin in plugins {
        if plugin.group == PluginGroup::Installed {
            continue;
        }
        let Some(&(_, kernel_id)) = KERNEL_CATALOG_BINDINGS
            .iter()
            .find(|&&(catalog_id, _)| catalog_id == plugin.id)
        else {
            continue;
        };
        let Some(report) = by_id.get(kernel_id) else {
            continue;
        };
        plugin.kernel_plugin_id = Some(report.descriptor.id.to_owned());
        plugin.client_view = report.descriptor.client_view.map(str::to_owned);
        plugin.availability = Some(report.availability.state.as_str().to_owned());
        plugin.unavailable_reason = report.availability.reason.clone();
    }
}

fn builtin_and_beta_plugins(
    code_mode_default: bool,
    computer_use: &ComputerUseConfig,
    voice: &VoiceConfig,
) -> Vec<PluginDescriptor> {
    let entries = [
        (
            STREAMING_VOICE_ID,
            "Streaming Voice",
            "Speech-to-Chief-of-Staff capture from built-in or OS-native engines.",
            PluginGroup::Builtin,
            voice.enabled,
            "#/plugins/streaming_voice",
        ),
        (
            "snap_shot",
            "Snap Shot",
            "Instant region & window screenshot capture into chat.",
            PluginGroup::Builtin,
            true,
            "#/plugins/snap_shot",
        ),
        (
            "browser",
            "Browser & Page Checks",
            "Governed browser profiles, CDP inspection, and page checks.",
            PluginGroup::Builtin,
            true,
            "#/plugins/browser",
        ),
        (
            "sem",
            "Semantic Code (sem)",
            "Structural code entity search, semantic diffs, and impact analysis.",
            PluginGroup::Builtin,
            true,
            "#/plugins/sem",
        ),
        (
            "code_mode",
            "Code Mode (PTC)",
            "Programmatic tool calling script execution sandbox.",
            PluginGroup::Builtin,
            code_mode_default,
            "#/plugins/code_mode",
        ),
        (
            "devices",
            "Devices & Simulators",
            "iOS Simulator and Android emulator automation and previews.",
            PluginGroup::Builtin,
            true,
            "#/plugins/devices",
        ),
        (
            COMPUTER_USE_ID,
            "Computer Use",
            "Screen observation and consented desktop actions; on-screen guidance overlays are not available yet.",
            PluginGroup::Beta,
            computer_use.enabled,
            "#/plugins/computer_use",
        ),
        (
            "labs",
            "Labs",
            "Experimental opt-in capabilities and preview workflows.",
            PluginGroup::Beta,
            false,
            "#/plugins/labs",
        ),
    ];
    entries
        .into_iter()
        .map(|(id, name, desc, group, enabled, route)| PluginDescriptor {
            id: id.to_owned(),
            name: name.to_owned(),
            description: desc.to_owned(),
            beta: group == PluginGroup::Beta,
            group,
            enabled,
            always_enableable: true,
            configurable: true,
            source: "builtin".to_owned(),
            status_badge: Some(
                if group == PluginGroup::Beta {
                    "Beta"
                } else {
                    "Built-in"
                }
                .to_owned(),
            ),
            settings_route: Some(route.to_owned()),
            kernel_plugin_id: None,
            client_view: None,
            availability: None,
            unavailable_reason: None,
        })
        .collect()
}

fn config_object(config: Option<Value>) -> Result<Option<Map<String, Value>>> {
    let Some(value) = config.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    match value {
        Value::Object(map) => Ok(Some(map)),
        _ => Err(CoreError::Invalid(
            "Plugin config must be a JSON object.".into(),
        )),
    }
}

fn json_bool(map: &Map<String, Value>, key: &str, field: &str) -> Result<Option<bool>> {
    map.get(key)
        .map(|v| {
            v.as_bool()
                .ok_or_else(|| CoreError::Invalid(format!("{field} must be a boolean.")))
        })
        .transpose()
}

fn apply_computer_use_toggle(
    mut next: ComputerUseConfig,
    req: PluginToggleRequest,
) -> Result<ComputerUseConfig> {
    next.enabled = req.enabled;
    if let Some(map) = config_object(req.config)? {
        if let Some(mode) = map.get("mode") {
            next.mode = serde_json::from_value::<ComputerMode>(mode.clone())
                .map_err(|err| CoreError::Invalid(format!("Invalid computer_use mode: {err}")))?;
        }
        if let Some(v) = json_bool(&map, "pointer_pause", "computer_use.pointer_pause")? {
            next.pointer_pause = v;
        }
        if let Some(v) = json_bool(&map, "double_esc_abort", "computer_use.double_esc_abort")? {
            next.double_esc_abort = v;
        }
    }
    if !next.enabled {
        next.mode = ComputerMode::Off;
    } else if next.mode == ComputerMode::Off {
        next.mode = ComputerMode::GuideOnly;
    }
    Ok(next)
}

fn apply_voice_toggle(mut next: VoiceConfig, req: PluginToggleRequest) -> Result<VoiceConfig> {
    next.enabled = req.enabled;
    let mut hotkey_changed = false;
    if let Some(map) = config_object(req.config)? {
        if let Some(engine) = map.get("engine") {
            next.engine = serde_json::from_value::<VoiceEngineKind>(engine.clone())
                .map_err(|err| CoreError::Invalid(format!("Invalid voice engine: {err}")))?;
        }
        if let Some(hotkey) = map.get("hotkey") {
            next.hotkey = hotkey
                .as_str()
                .ok_or_else(|| CoreError::Invalid("voice.hotkey must be a string.".into()))?
                .to_owned();
            hotkey_changed = true;
        }
        if let Some(v) = json_bool(&map, "floating_pill", "voice.floating_pill")? {
            next.floating_pill = v;
        }
        if let Some(v) = json_bool(&map, "tts_replies", "voice.tts_replies")? {
            next.tts_replies = v;
        }
        if let Some(v) = json_bool(
            &map,
            "include_active_window_default",
            "voice.include_active_window_default",
        )? {
            next.include_active_window_default = v;
        }
    }
    let trimmed = next.hotkey.trim();
    if hotkey_changed {
        voice::validate_voice_hotkey(trimmed).map_err(CoreError::Invalid)?;
        next.hotkey = trimmed.to_owned();
    } else if voice::validate_voice_hotkey(trimmed).is_err() {
        next.hotkey = VoiceConfig::default().hotkey;
    } else {
        next.hotkey = trimmed.to_owned();
    }
    Ok(next)
}

fn merge_plugin_config(existing: Option<Value>, incoming: Option<Value>) -> Result<Value> {
    let mut base = match existing {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    if let Some(map) = config_object(incoming)? {
        base.extend(map);
    }
    Ok(Value::Object(base))
}

pub(crate) fn detail_str(detail: &Value, key: &str) -> Option<String> {
    detail
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub(crate) fn policy_effect_wire(effect: PolicyEffect) -> String {
    match effect {
        PolicyEffect::Allow => "allow",
        PolicyEffect::Ask => "ask",
        PolicyEffect::Deny => "deny",
    }
    .to_owned()
}

fn sensitive_assignment_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r#"(?i)(\b[A-Za-z0-9_-]*(?:password|passwd|passphrase|secret[_-]?key|secret|api[_-]?key|access[_-]?key|private[_-]?key|token|auth(?:orization)?)["']?\s*[:=]\s*)("[^"\n]*"|'[^'\n]*'|[^\s,;]+)"#,
        )
        .expect("fixed secret assignment regex")
    })
}

pub(crate) fn redact_history_target(target: &str, display_redactor: &Redactor) -> String {
    let locked_scrubbed = Redactor::locked().labelled(target);
    let display_scrubbed = display_redactor.labelled(&locked_scrubbed);
    sensitive_assignment_regex()
        .replace_all(&display_scrubbed, "${1}[redacted]")
        .into_owned()
}
