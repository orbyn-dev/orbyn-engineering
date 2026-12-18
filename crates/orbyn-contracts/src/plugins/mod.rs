//! Plugin catalog, toggle requests, and overview contracts.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{ComputerUseConfig, VoiceConfig};

wire_enum! {
pub enum PluginGroup {
    Builtin,
    Beta,
    Installed,
}
}

wire! {
pub struct PluginDescriptor {
    pub id: String,
    pub name: String,
    pub description: String,
    pub group: PluginGroup,
    pub beta: bool,
    pub enabled: bool,
    pub always_enableable: bool,
    pub configurable: bool,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub status_badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub settings_route: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub kernel_plugin_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub client_view: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub availability: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub unavailable_reason: Option<String>,
}
}

wire! {
pub struct PluginToggleRequest {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub config: Option<serde_json::Value>,
}
}

wire! {
pub struct PluginsOverview {
    pub plugins: Vec<PluginDescriptor>,
    pub computer_use: ComputerUseConfig,
    pub voice: VoiceConfig,
}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_types_round_trip() {
        let descriptor = PluginDescriptor {
            id: "computer_use".into(),
            name: "Computer Use".into(),
            description: "Control desktop apps with consent".into(),
            group: PluginGroup::Beta,
            beta: true,
            enabled: false,
            always_enableable: true,
            configurable: true,
            source: "builtin".into(),
            status_badge: Some("Beta".into()),
            settings_route: Some("/plugins/computer-use".into()),
            kernel_plugin_id: None,
            client_view: None,
            availability: None,
            unavailable_reason: None,
        };
        let encoded = serde_json::to_string(&descriptor).unwrap();
        assert!(!encoded.contains("kernel_plugin_id"));
        assert!(!encoded.contains("client_view"));
        assert!(!encoded.contains("availability"));
        assert!(!encoded.contains("unavailable_reason"));
        let decoded: PluginDescriptor = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, descriptor);

        let projected = PluginDescriptor {
            kernel_plugin_id: Some("orbyn.vcs.sem".into()),
            client_view: Some("sem.overview".into()),
            availability: Some("eligible".into()),
            unavailable_reason: None,
            ..descriptor.clone()
        };
        let projected_json = serde_json::to_string(&projected).unwrap();
        let projected_decoded: PluginDescriptor = serde_json::from_str(&projected_json).unwrap();
        assert_eq!(projected_decoded, projected);

        let toggle = PluginToggleRequest {
            enabled: true,
            config: Some(serde_json::json!({"mode": "guide_only"})),
        };
        let encoded = serde_json::to_string(&toggle).unwrap();
        let decoded: PluginToggleRequest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, toggle);

        let overview = PluginsOverview {
            plugins: vec![descriptor],
            computer_use: ComputerUseConfig::default(),
            voice: VoiceConfig::default(),
        };
        let encoded = serde_json::to_string(&overview).unwrap();
        let decoded: PluginsOverview = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, overview);
    }

    #[test]
    fn empty_object_fails_plugin_toggle_deserialization() {
        assert!(serde_json::from_str::<PluginToggleRequest>("{}").is_err());
    }
}
