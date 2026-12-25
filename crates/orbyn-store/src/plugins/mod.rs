//! Durable plugin configuration states and computer-use per-app consent grants.

use orbyn_contracts::{
    AppConsentGrant, ComputerMode, ComputerUseConfig, LiveTalkerProvider, LiveTurnDetectionMode,
    LiveTurnEagerness, UpsertAppConsentGrantRequest, VoiceConfig, VoiceEngineKind, VoiceInputMode,
    VoiceRoutingMode,
};
use rusqlite::{OptionalExtension, Row, params};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::util::now;
use crate::{AuditRecord, Store, insert_audit, parse_json, parse_wire, wire_name};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod voice_tests;

const COMPUTER_USE_PLUGIN_ID: &str = "computer_use";
const STREAMING_VOICE_PLUGIN_ID: &str = "streaming_voice";
const MAX_ICON_DATA_URL_BYTES: usize = 32_768;

const PROTECTED_TARGET_MARKERS: &[&str] = &[
    "axsecuretextfield",
    "secure_text_field",
    "securetextfield",
    "password",
    "passwd",
    "passcode",
    "keychain",
    "credential",
];

/// Returns `true` when `value` names a protected password manager, keychain, or OS auth dialog app.
pub fn is_protected_computer_app(value: &str) -> bool {
    orbyn_contracts::is_protected_credential_app(value, "", &[])
}

/// Returns `true` when `value` matches a protected app or a password/secure-text-field/auth target.
pub fn is_protected_computer_target(value: &str) -> bool {
    if is_protected_computer_app(value) {
        return true;
    }
    let lower = value.trim().to_ascii_lowercase();
    !lower.is_empty()
        && PROTECTED_TARGET_MARKERS
            .iter()
            .any(|marker| lower.contains(marker))
}

/// Stored enablement and configuration payload for one plugin.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredPluginState {
    pub plugin_id: String,
    pub enabled: bool,
    pub config_json: Value,
    pub updated_at: String,
}

fn plugin_state_row(row: &Row<'_>) -> rusqlite::Result<StoredPluginState> {
    let config_raw: String = row.get("config_json")?;
    Ok(StoredPluginState {
        plugin_id: row.get("plugin_id")?,
        enabled: row.get::<_, i64>("enabled")? != 0,
        config_json: parse_json(2, &config_raw)?,
        updated_at: row.get("updated_at")?,
    })
}

fn computer_app_grant_row(row: &Row<'_>) -> rusqlite::Result<AppConsentGrant> {
    Ok(AppConsentGrant {
        app_id: row.get("app_id")?,
        bundle_or_aumid: row.get("bundle_or_aumid")?,
        display_name: row.get("display_name")?,
        icon_data_url: row.get("icon_data_url")?,
        decision: parse_wire(4, row.get("decision")?)?,
        updated_at: row.get("updated_at")?,
    })
}

fn computer_use_from_row(row: StoredPluginState) -> ComputerUseConfig {
    let defaults = ComputerUseConfig::default();
    let mode = if !row.enabled {
        ComputerMode::Off
    } else {
        row.config_json
            .get("mode")
            .cloned()
            .and_then(|value| serde_json::from_value::<ComputerMode>(value).ok())
            .unwrap_or(defaults.mode)
    };
    ComputerUseConfig {
        enabled: row.enabled,
        mode,
        pointer_pause: row
            .config_json
            .get("pointer_pause")
            .and_then(Value::as_bool)
            .unwrap_or(defaults.pointer_pause),
        double_esc_abort: row
            .config_json
            .get("double_esc_abort")
            .and_then(Value::as_bool)
            .unwrap_or(defaults.double_esc_abort),
    }
}

fn voice_from_row(row: StoredPluginState) -> VoiceConfig {
    let defaults = VoiceConfig::default();
    VoiceConfig {
        enabled: row.enabled,
        engine: row
            .config_json
            .get("engine")
            .cloned()
            .and_then(|value| serde_json::from_value::<VoiceEngineKind>(value).ok())
            .unwrap_or(defaults.engine),
        hotkey: row
            .config_json
            .get("hotkey")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|hotkey| !hotkey.is_empty())
            .map(str::to_owned)
            .unwrap_or(defaults.hotkey),
        floating_pill: row
            .config_json
            .get("floating_pill")
            .and_then(Value::as_bool)
            .unwrap_or(defaults.floating_pill),
        tts_replies: row
            .config_json
            .get("tts_replies")
            .and_then(Value::as_bool)
            .unwrap_or(defaults.tts_replies),
        include_active_window_default: row
            .config_json
            .get("include_active_window_default")
            .and_then(Value::as_bool)
            .unwrap_or(defaults.include_active_window_default),
        mode: row
            .config_json
            .get("mode")
            .cloned()
            .and_then(|value| serde_json::from_value::<VoiceInputMode>(value).ok())
            .unwrap_or(defaults.mode),
        live_provider: row
            .config_json
            .get("live_provider")
            .cloned()
            .and_then(|value| serde_json::from_value::<LiveTalkerProvider>(value).ok())
            .unwrap_or(defaults.live_provider),
        tts_rate: row
            .config_json
            .get("tts_rate")
            .and_then(Value::as_f64)
            .map(|value| orbyn_contracts::clamp_voice_tts_rate(value as f32)),
        locale: row
            .config_json
            .get("locale")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        voice_name: row
            .config_json
            .get("voice_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        turn_end_silence_ms: row
            .config_json
            .get("turn_end_silence_ms")
            .and_then(Value::as_u64)
            .map(|value| {
                orbyn_contracts::clamp_voice_turn_end_silence_ms(value.min(u32::MAX as u64) as u32)
            }),
        live_turn_detection: row
            .config_json
            .get("live_turn_detection")
            .cloned()
            .and_then(|value| serde_json::from_value::<LiveTurnDetectionMode>(value).ok()),
        live_turn_eagerness: row
            .config_json
            .get("live_turn_eagerness")
            .cloned()
            .and_then(|value| serde_json::from_value::<LiveTurnEagerness>(value).ok()),
        live_model: row
            .config_json
            .get("live_model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        routing_mode: row
            .config_json
            .get("routing_mode")
            .cloned()
            .and_then(|value| serde_json::from_value::<VoiceRoutingMode>(value).ok()),
        fast_talker_model: row
            .config_json
            .get("fast_talker_model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
    }
}

impl Store {
    /// Returns `true` when `value` names a protected password manager, keychain, or OS auth dialog app.
    pub fn is_protected_computer_app(value: &str) -> bool {
        is_protected_computer_app(value)
    }

    /// Returns `true` when `value` matches a protected app or a password/secure-text-field/auth target.
    pub fn is_protected_computer_target(value: &str) -> bool {
        is_protected_computer_target(value)
    }

    /// Lists all stored plugin states ordered by `plugin_id`.
    pub fn list_plugin_states(&self) -> Result<Vec<StoredPluginState>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT plugin_id, enabled, config_json, updated_at
             FROM plugin_states ORDER BY plugin_id ASC",
        )?;
        let rows = statement.query_map([], plugin_state_row)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Reads one stored plugin state by `plugin_id`, if present.
    pub fn get_plugin_state(&self, plugin_id: &str) -> Result<Option<StoredPluginState>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT plugin_id, enabled, config_json, updated_at
                 FROM plugin_states WHERE plugin_id = ?1",
                [plugin_id],
                plugin_state_row,
            )
            .optional()?)
    }

    /// Inserts or updates a plugin state row after validating a non-empty `plugin_id`.
    pub fn upsert_plugin_state(
        &self,
        plugin_id: &str,
        enabled: bool,
        config_json: &Value,
    ) -> Result<StoredPluginState> {
        let plugin_id = plugin_id.trim();
        if plugin_id.is_empty() {
            return Err(CoreError::Invalid("plugin_id must not be empty.".into()));
        }
        let encoded_config = serde_json::to_string(config_json)?;
        let canonical_config: Value = serde_json::from_str(&encoded_config)?;
        let updated_at = now();
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO plugin_states (plugin_id, enabled, config_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(plugin_id) DO UPDATE SET
                     enabled = excluded.enabled,
                     config_json = excluded.config_json,
                     updated_at = excluded.updated_at",
                params![plugin_id, i64::from(enabled), encoded_config, updated_at],
            )?;
            Ok(())
        })?;
        Ok(StoredPluginState {
            plugin_id: plugin_id.to_owned(),
            enabled,
            config_json: canonical_config,
            updated_at,
        })
    }

    /// Reads the stored Computer Use configuration, or returns defaults when unset.
    pub fn computer_use_config(&self) -> Result<ComputerUseConfig> {
        Ok(self
            .get_plugin_state(COMPUTER_USE_PLUGIN_ID)?
            .map_or_else(ComputerUseConfig::default, computer_use_from_row))
    }

    /// Normalizes and persists only the `"computer_use"` plugin state row.
    pub fn save_computer_use_config(
        &self,
        config: &ComputerUseConfig,
    ) -> Result<ComputerUseConfig> {
        let mut normalized = config.clone();
        if !normalized.enabled {
            normalized.mode = ComputerMode::Off;
        } else if normalized.mode == ComputerMode::Off {
            normalized.mode = ComputerMode::GuideOnly;
        }
        let payload = serde_json::to_value(&normalized)?;
        self.upsert_plugin_state(COMPUTER_USE_PLUGIN_ID, normalized.enabled, &payload)?;
        Ok(normalized)
    }

    /// Reads the stored Streaming Voice configuration, or returns defaults when unset.
    pub fn voice_config(&self) -> Result<VoiceConfig> {
        Ok(self
            .get_plugin_state(STREAMING_VOICE_PLUGIN_ID)?
            .map_or_else(VoiceConfig::default, voice_from_row))
    }

    /// Persists only the `"streaming_voice"` plugin state row.
    pub fn save_voice_config(&self, config: &VoiceConfig) -> Result<VoiceConfig> {
        let payload = serde_json::to_value(config)?;
        self.upsert_plugin_state(STREAMING_VOICE_PLUGIN_ID, config.enabled, &payload)?;
        Ok(config.clone())
    }

    /// Lists all computer-use app consent grants ordered by display name then `app_id`.
    pub fn list_computer_app_grants(&self) -> Result<Vec<AppConsentGrant>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT app_id, bundle_or_aumid, display_name, icon_data_url, decision, updated_at
             FROM computer_app_grants
             ORDER BY display_name COLLATE NOCASE ASC, app_id ASC",
        )?;
        let rows = statement.query_map([], computer_app_grant_row)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Reads one computer-use app consent grant by `app_id`, if present.
    pub fn get_computer_app_grant(&self, app_id: &str) -> Result<Option<AppConsentGrant>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT app_id, bundle_or_aumid, display_name, icon_data_url, decision, updated_at
                 FROM computer_app_grants WHERE app_id = ?1",
                [app_id],
                computer_app_grant_row,
            )
            .optional()?)
    }

    /// Finds one computer-use app consent grant matching either `app_id` or `bundle_or_aumid`.
    pub fn find_computer_app_grant(
        &self,
        app_id_or_bundle: &str,
    ) -> Result<Option<AppConsentGrant>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT app_id, bundle_or_aumid, display_name, icon_data_url, decision, updated_at
                 FROM computer_app_grants
                 WHERE app_id = ?1 COLLATE NOCASE OR bundle_or_aumid = ?1 COLLATE NOCASE
                 ORDER BY CASE WHEN app_id = ?1 COLLATE NOCASE THEN 0 ELSE 1 END, updated_at DESC, app_id ASC
                 LIMIT 1",
                [app_id_or_bundle],
                computer_app_grant_row,
            )
            .optional()?)
    }

    /// Validates and upserts a computer-use app consent grant, recording an audit event.
    pub fn upsert_computer_app_grant(
        &self,
        req: &UpsertAppConsentGrantRequest,
    ) -> Result<AppConsentGrant> {
        let app_id = req.app_id.trim();
        let bundle_or_aumid = req.bundle_or_aumid.trim();
        let display_name = req.display_name.trim();
        if app_id.is_empty() || bundle_or_aumid.is_empty() || display_name.is_empty() {
            return Err(CoreError::Invalid(
                "app_id, bundle_or_aumid, and display_name must not be empty.".into(),
            ));
        }
        if is_protected_computer_app(app_id)
            || is_protected_computer_app(bundle_or_aumid)
            || is_protected_computer_app(display_name)
        {
            return Err(CoreError::Invalid(
                "Computer Use consent grants are blocked for protected password, keychain, and authentication apps.".into(),
            ));
        }
        if let Some(url) = req.icon_data_url.as_deref()
            && (!url.starts_with("data:image/") || url.len() > MAX_ICON_DATA_URL_BYTES)
        {
            return Err(CoreError::Invalid(
                "icon_data_url must start with 'data:image/' and be at most 32768 bytes.".into(),
            ));
        }
        let decision_wire = wire_name(req.decision)?;
        let updated_at = now();
        let saved = self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO computer_app_grants
                    (app_id, bundle_or_aumid, display_name, icon_data_url, decision, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(app_id) DO UPDATE SET
                     bundle_or_aumid = excluded.bundle_or_aumid,
                     display_name = CASE
                         WHEN lower(excluded.display_name) = lower(excluded.bundle_or_aumid)
                              AND lower(computer_app_grants.display_name) <> lower(computer_app_grants.bundle_or_aumid)
                         THEN computer_app_grants.display_name
                         WHEN lower(excluded.display_name) = lower(excluded.app_id)
                              AND lower(computer_app_grants.display_name) <> lower(computer_app_grants.app_id)
                              AND lower(computer_app_grants.display_name) <> lower(computer_app_grants.bundle_or_aumid)
                         THEN computer_app_grants.display_name
                         ELSE excluded.display_name
                     END,
                     icon_data_url = COALESCE(excluded.icon_data_url, computer_app_grants.icon_data_url),
                     decision = excluded.decision,
                     updated_at = excluded.updated_at",
                params![
                    app_id,
                    bundle_or_aumid,
                    display_name,
                    req.icon_data_url,
                    decision_wire,
                    updated_at,
                ],
            )?;
            let row = tx.query_row(
                "SELECT app_id, bundle_or_aumid, display_name, icon_data_url, decision, updated_at
                 FROM computer_app_grants WHERE app_id = ?1",
                [app_id],
                computer_app_grant_row,
            )?;
            insert_audit(
                tx,
                &AuditRecord {
                    actor: "person".into(),
                    action: "computer.grant.upsert".into(),
                    target: app_id.to_owned(),
                    decision: None,
                    source: "store".into(),
                    thread_id: None,
                    run_id: None,
                    detail: serde_json::json!({
                        "app_id": app_id,
                        "bundle_or_aumid": bundle_or_aumid,
                        "decision": req.decision,
                    }),
                },
            )?;
            Ok(row)
        })?;
        Ok(saved)
    }

    /// Deletes one `allow_once` grant by exact primary key `app_id`, returning whether it existed.
    pub fn consume_allow_once_grant(&self, app_id: &str) -> Result<bool> {
        self.commit(|tx, _| {
            let count = tx.execute(
                "DELETE FROM computer_app_grants WHERE app_id = ?1 AND decision = 'allow_once'",
                [app_id],
            )?;
            Ok(count > 0)
        })
    }

    /// Deletes a computer-use app consent grant by `app_id` and records an audit event if removed.
    pub fn delete_computer_app_grant(&self, app_id: &str) -> Result<bool> {
        self.commit(|tx, _| {
            let count = tx.execute(
                "DELETE FROM computer_app_grants WHERE app_id = ?1",
                [app_id],
            )?;
            if count > 0 {
                insert_audit(
                    tx,
                    &AuditRecord {
                        actor: "person".into(),
                        action: "computer.grant.delete".into(),
                        target: app_id.to_owned(),
                        decision: None,
                        source: "store".into(),
                        thread_id: None,
                        run_id: None,
                        detail: serde_json::json!({ "app_id": app_id }),
                    },
                )?;
            }
            Ok(count > 0)
        })
    }
}

#[cfg(test)]
mod voice_row_tests {
    use super::*;

    #[test]
    fn voice_from_row_falls_back_on_invalid_enums_and_whitespace_live_model() {
        let row = StoredPluginState {
            plugin_id: STREAMING_VOICE_PLUGIN_ID.to_owned(),
            enabled: true,
            config_json: serde_json::json!({
                "engine": "builtin_sherpa",
                "live_turn_detection": "invalid_vad",
                "live_turn_eagerness": "extreme",
                "live_model": "   ",
            }),
            updated_at: "2026-01-01T00:00:00Z".to_owned(),
        };
        let decoded = voice_from_row(row);
        assert_eq!(decoded.live_turn_detection, None);
        assert_eq!(decoded.live_turn_eagerness, None);
        assert_eq!(decoded.live_model, None);
    }
}
