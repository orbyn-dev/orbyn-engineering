//! Plugin catalog, Computer Use settings/grants/history, and Streaming Voice facade on [`Core`].

mod discovery;
pub(crate) mod kernel;
pub mod voice;

#[cfg(test)]
mod restart_tests;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::OnceLock;

use orbyn_contracts::{
    AppConsentGrant, ComputerHistoryEntry, ComputerMode, ComputerUseConfig, LiveTalkerProvider,
    PluginDescriptor, PluginGroup, PluginToggleRequest, PluginsOverview, PolicyEffect,
    SystemPermissionStatus, UpsertAppConsentGrantRequest, VoiceConfig, VoiceEngineKind,
    VoiceInputMode, VoiceStatus,
};
use regex::Regex;
use serde_json::{Map, Value};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::redaction::Redactor;

const COMPUTER_USE_ID: &str = "computer_use";
const STREAMING_VOICE_ID: &str = "streaming_voice";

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
                let saved = self.store.save_computer_use_config(&next)?;
                target.enabled = saved.enabled;
                if !saved.enabled || saved.mode == ComputerMode::Off {
                    self.stop_computer_stream_nonblocking();
                }
                self.shell.set_overlay_mode(saved.mode);
                self.engines.end_warm();
            }
            STREAMING_VOICE_ID => {
                let next = apply_voice_toggle(voice, req)?;
                let saved = self.store.save_voice_config(&next)?;
                target.enabled = saved.enabled;
                if !saved.enabled {
                    let _ = self.voice.cancel();
                    self.voice.deactivate_live_now();
                    self.voice.stop_tts();
                } else if !saved.tts_replies {
                    self.voice.stop_tts();
                }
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
        self.store.computer_use_config()
    }

    /// Offloads `stop_stream_sync()` onto a blocking thread when running inside Tokio so
    /// native `SCStream::stop_capture()` never blocks an async worker thread.
    fn stop_computer_stream_nonblocking(&self) {
        let computer = std::sync::Arc::clone(&self.computer);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(move || computer.stop_stream_sync());
        } else {
            computer.stop_stream_sync();
        }
    }

    /// Normalizes and persists the Computer Use configuration without touching voice state.
    pub fn set_computer_use_config(&self, config: ComputerUseConfig) -> Result<ComputerUseConfig> {
        let saved = self.store.save_computer_use_config(&config)?;
        if !saved.enabled || saved.mode == ComputerMode::Off {
            self.stop_computer_stream_nonblocking();
        }
        self.shell.set_overlay_mode(saved.mode);
        self.engines.end_warm();
        Ok(saved)
    }

    /// Builds the `<computer_use>` prompt guidance block for the current persisted
    /// Computer Use configuration, or `None` when disabled or `Off`.
    pub(crate) fn computer_use_prompt_block(&self, for_chief_of_staff: bool) -> Option<String> {
        let config = self.store.computer_use_config().ok()?;
        computer_use_prompt_block_for(&config, for_chief_of_staff)
    }

    /// Reports OS permission capability status from the desktop shell's reported facts
    /// without spawning subprocesses.
    pub fn computer_permissions(&self) -> SystemPermissionStatus {
        let shell = self.shell.status();
        let permissions = &shell.facts.permissions;
        let lookup = |id: &str| {
            permissions
                .iter()
                .find(|entry| entry.id == id)
                .is_some_and(|entry| entry.granted)
        };
        let detail = if permissions.is_empty() {
            Some("OS permission status is queried by the desktop shell.".to_owned())
        } else {
            None
        };
        SystemPermissionStatus {
            accessibility: lookup("accessibility"),
            screen_recording: lookup("screen_recording"),
            microphone: lookup("microphone"),
            platform: std::env::consts::OS.to_owned(),
            detail,
        }
    }

    /// Lists running non-protected desktop apps (including icons) for the per-app consent picker.
    pub async fn list_computer_apps(&self) -> Result<serde_json::Value> {
        self.computer.list_running_apps().await
    }

    /// Lists all Computer Use per-app consent grants.
    pub fn list_computer_grants(&self) -> Result<Vec<AppConsentGrant>> {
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
        self.store.voice_config()
    }

    /// Validates and persists the Streaming Voice configuration without touching Computer Use state.
    pub fn set_voice_config(&self, mut config: VoiceConfig) -> Result<VoiceConfig> {
        let hotkey = config.hotkey.trim();
        voice::validate_voice_hotkey(hotkey).map_err(CoreError::Invalid)?;
        config.hotkey = hotkey.to_owned();
        let saved = self.store.save_voice_config(&config)?;
        if !saved.enabled {
            let _ = self.voice.cancel();
            self.voice.deactivate_live_now();
            self.voice.stop_tts();
        } else if !saved.tts_replies {
            self.voice.stop_tts();
        }
        Ok(saved)
    }

    /// Reports the current Streaming Voice readiness and model status.
    pub fn voice_status(&self) -> Result<VoiceStatus> {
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
        Ok(plugins)
    }
}

/// Drops a standalone `<computer_use>` block if `crew_coordinator` already includes one.
pub(crate) fn dedup_computer_use<'a>(
    crew_coordinator: Option<&str>,
    computer_use: Option<&'a str>,
) -> Option<&'a str> {
    computer_use.filter(|_| !crew_coordinator.is_some_and(|c| c.contains("<computer_use>")))
}

pub(crate) fn computer_use_prompt_block_for(
    config: &ComputerUseConfig,
    for_chief_of_staff: bool,
) -> Option<String> {
    if !config.enabled || config.mode == ComputerMode::Off {
        return None;
    }
    let (mode_label, tools_line) = match config.mode {
        ComputerMode::GuideOnly => (
            "Guide-only (read desktop state, inspect windows, and draw click-through overlay annotations; physical input clicks and typing are disabled)",
            "Built-in `orbyn_engineering` MCP tools available in Guide-only mode: \
             `computer_list_apps`, `computer_list_windows`, `computer_list_displays`, \
             `computer_observe_window`, `computer_find`, `computer_screenshot`, `computer_wait`, \
             `computer_annotate`, `computer_draw`, `computer_clear_overlay`, `computer_stop`, \
             `computer_browser_text`, `computer_browser_screenshot` (read/inspect/annotate only).",
        ),
        ComputerMode::Controlled => (
            "Controlled (full desktop and browser control subject to per-app consent and approvals)",
            "Built-in `orbyn_engineering` MCP tools available in Controlled mode: \
             `computer_list_apps`, `computer_list_windows`, `computer_list_displays`, \
             `computer_observe_window`, `computer_find`, `computer_screenshot`, `computer_wait`, \
             `computer_annotate`, `computer_draw`, `computer_clear_overlay`, `computer_stop`, \
             `computer_browser_text`, `computer_browser_screenshot`, `computer_ax_action`, \
             `computer_pointer`, `computer_launch`, `computer_key`, `computer_type`, \
             `computer_paste`, `computer_browser_navigate`, `computer_browser_click`, \
             `computer_desktop`.",
        ),
        ComputerMode::Off => return None,
    };
    let mut block = format!(
        "<computer_use>\nActive mode: {mode_label}\n\
         {tools_line}\n\
         Use these built-in `computer_*` MCP tools directly when Computer Use is needed—do not \
         fall back to external/OS workarounds or ask the user to install anything.\n\
         Priority 1 — Code, files, Git, tests, APIs: Always use normal code, terminal, MCP, and Crew tools; never drive a GUI for tasks a CLI or API can perform.\n\
         Priority 2 — Localhost & web checks: Prefer headless/CDP browser tools over moving the physical cursor.\n\
         Priority 3 — Native GUI apps & visual guidance: Use `computer_*` tools only when the user explicitly references a desktop app or visible screen, or when a task requires a GUI app with no CLI/API.\n"
    );
    if for_chief_of_staff {
        block.push_str(
            "Delegation rule: Delegated Crew bots are barred from calling `computer_*` tools; \
             Chief of Staff must invoke `computer_*` tools directly instead of delegating computer-use actions.\n",
        );
    }
    block.push_str("</computer_use>");
    Some(block)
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
            "Screen observation, click-through guidance overlays, and consented desktop actions.",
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
        if let Some(mode) = map.get("mode") {
            next.mode = serde_json::from_value::<VoiceInputMode>(mode.clone())
                .map_err(|err| CoreError::Invalid(format!("Invalid voice mode: {err}")))?;
        }
        if let Some(live_provider) = map.get("live_provider") {
            next.live_provider = serde_json::from_value::<LiveTalkerProvider>(
                live_provider.clone(),
            )
            .map_err(|err| CoreError::Invalid(format!("Invalid voice live_provider: {err}")))?;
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

#[cfg(test)]
mod permissions_facts_tests {
    use crate::CoreConfig;
    use crate::app::Core;
    use crate::testing::TempDir;

    #[test]
    fn computer_permissions_reflects_reported_shell_facts() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();

        let initial = core.computer_permissions();
        assert!(!initial.accessibility);
        assert!(!initial.screen_recording);
        assert!(!initial.microphone);
        assert!(initial.detail.is_some());

        assert!(core.shell.on_line(
            r#"{"type":"shell_facts","permissions":[{"id":"accessibility","granted":true},{"id":"screen_recording","granted":false},{"id":"microphone","granted":true}]}"#
        ));

        let reported = core.computer_permissions();
        assert!(reported.accessibility);
        assert!(!reported.screen_recording);
        assert!(reported.microphone);
        assert!(reported.detail.is_none());
    }
}
