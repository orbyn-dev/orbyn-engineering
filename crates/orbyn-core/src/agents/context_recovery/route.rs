//! Compaction route declarations (Order 3 Slice 1).
//!
//! A route says who may compact a session generation, and whether the engine or the host owns
//! that decision. Slice 1 only declares and observes routes: nothing here triggers compaction,
//! suppresses a provider, retries a run or changes a provider default.

use orbyn_contracts::EngineTier;
use serde_json::Value;

/// Who may compact a session generation. Closed set; unknown wire text fails parsing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompactionOwner {
    /// The engine compacts on its own policy; Orbyn observes and reconciles.
    NativeAuto,
    /// The host triggers the engine's own manual compaction endpoint when one is advertised.
    HostTriggered,
    /// No compaction capability is declared for this route.
    Unsupported,
}

impl CompactionOwner {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NativeAuto => "native_auto",
            Self::HostTriggered => "host_triggered",
            Self::Unsupported => "unsupported",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "native_auto" => Some(Self::NativeAuto),
            "host_triggered" => Some(Self::HostTriggered),
            "unsupported" => Some(Self::Unsupported),
            _ => None,
        }
    }
}

/// A route's declaration. `negotiated` routes confirm manual support only from the engine's
/// advertised `compact` command: they are never proactively offered as an Orbyn command, and
/// before the command is advertised their effective owner is Unsupported (fail-closed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompactionRoute {
    pub owner: CompactionOwner,
    pub manual: bool,
    pub auto: bool,
    pub negotiated: bool,
    pub version: String,
}

/// Read-only OpenCode handshake facts from the engine host's `open` reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenCodeHandshake {
    pub supports_disable_background_compaction: bool,
    pub server_version: Option<String>,
}

impl OpenCodeHandshake {
    /// Read the two fields the host already reports; absent fields leave the route undetermined.
    pub fn from_open_reply(value: &Value) -> Option<Self> {
        let supports_disable_background_compaction = value
            .get("supportsDisableBackgroundCompaction")
            .and_then(Value::as_bool)?;
        let server_version = value
            .get("serverVersion")
            .and_then(Value::as_str)
            .map(version_token)
            .filter(|version| version != "unknown");
        Some(Self {
            supports_disable_background_compaction,
            server_version,
        })
    }
}

impl CompactionRoute {
    pub fn unsupported() -> Self {
        Self {
            owner: CompactionOwner::Unsupported,
            manual: false,
            auto: false,
            negotiated: false,
            version: "none".into(),
        }
    }

    pub fn native_auto(version: &'static str) -> Self {
        Self {
            owner: CompactionOwner::NativeAuto,
            manual: true,
            auto: true,
            negotiated: false,
            version: version.into(),
        }
    }

    pub fn host_triggered(version: &'static str) -> Self {
        Self {
            owner: CompactionOwner::HostTriggered,
            manual: true,
            auto: false,
            negotiated: false,
            version: version.into(),
        }
    }

    fn negotiated(version: &'static str) -> Self {
        Self {
            owner: CompactionOwner::Unsupported,
            manual: false,
            auto: false,
            negotiated: true,
            version: version.into(),
        }
    }

    /// DeepSeek Harness compacts natively and its log is read post-run; the manual path exists
    /// only when the ACP agent advertises `compact`.
    pub fn deepseek() -> Self {
        Self {
            owner: CompactionOwner::NativeAuto,
            manual: false,
            auto: true,
            negotiated: true,
            version: "deepseek-dsh-log-v4".into(),
        }
    }

    /// Antigravity ACP compacts natively; the manual path exists only when the agent advertises
    /// `compact` in `available_commands`.
    pub fn antigravity() -> Self {
        Self {
            owner: CompactionOwner::NativeAuto,
            manual: false,
            auto: true,
            negotiated: true,
            version: "antigravity-acp".into(),
        }
    }

    /// OpenCode's declared owner depends on the server's reported background-compaction
    /// capability: with `supportsDisableBackgroundCompaction` the host can own triggering (only
    /// an explicit `disableBackgroundCompaction` opt-in on a non-Crew run disables auto);
    /// without it the provider stays native-auto. Crew tasks and channel-bot child runs never
    /// disable background auto.
    pub fn opencode(handshake: Option<&OpenCodeHandshake>) -> Self {
        let Some(handshake) = handshake else {
            return Self {
                owner: CompactionOwner::Unsupported,
                manual: false,
                auto: false,
                negotiated: true,
                version: "opencode-server:unknown".into(),
            };
        };
        let version = format!(
            "opencode-server:{}",
            handshake.server_version.as_deref().unwrap_or("unknown")
        );
        if handshake.supports_disable_background_compaction {
            Self {
                owner: CompactionOwner::HostTriggered,
                manual: false,
                auto: false,
                negotiated: true,
                version,
            }
        } else {
            Self {
                owner: CompactionOwner::NativeAuto,
                manual: false,
                auto: true,
                negotiated: true,
                version,
            }
        }
    }

    /// Apply the engine's advertised `compact` command to a negotiated route.
    pub fn resolve(mut self, advertised_compact: bool) -> Self {
        if self.negotiated {
            self.manual = advertised_compact;
            if advertised_compact && self.owner == CompactionOwner::Unsupported {
                self.owner = CompactionOwner::HostTriggered;
            } else if !advertised_compact && self.owner == CompactionOwner::HostTriggered {
                self.owner = CompactionOwner::Unsupported;
            }
        }
        self
    }

    /// True when Orbyn itself should list `/compact`; negotiated routes are listed only by the
    /// engine's own advertised commands so existing composer behaviour is unchanged.
    pub fn offers_orbyn_compact(&self) -> bool {
        self.manual && !self.negotiated
    }

    /// True when the declaration itself says the route cannot compact at all.
    pub fn static_unsupported(&self) -> bool {
        self.owner == CompactionOwner::Unsupported && !self.negotiated
    }

    /// True when admission must refuse `/compact` before dispatch.
    pub fn refuses_compact(&self) -> bool {
        self.owner == CompactionOwner::Unsupported && !self.negotiated && !self.manual
    }
}

/// Keep provider version text bounded and inert before it reaches an audit record.
fn version_token(raw: &str) -> String {
    let token: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
        .take(48)
        .collect();
    if token.is_empty() {
        "unknown".into()
    } else {
        token
    }
}

pub fn claude_route() -> CompactionRoute {
    CompactionRoute::native_auto("claude-cli")
}

pub fn codex_route() -> CompactionRoute {
    CompactionRoute::native_auto("codex-app-server")
}

/// A hard-coded declaration for one family, independent of a live handshake. Adapters with
/// handshake facts (the host's OpenCode family, ACP's run-time commands) resolve them separately.
pub fn default_route(family: &str, tier: EngineTier) -> CompactionRoute {
    match family {
        "claude" => claude_route(),
        "codex" => codex_route(),
        "pi" => CompactionRoute::native_auto("pi-compaction"),
        "cursor" => CompactionRoute::native_auto("cursor-sdk"),
        "muse" => CompactionRoute::native_auto("muse-compaction"),
        "kiro" => CompactionRoute::host_triggered("kiro-extension"),
        "deepseek" => CompactionRoute::deepseek(),
        "antigravity" => CompactionRoute::antigravity(),
        "fx" => CompactionRoute::unsupported(),
        "opencode" => CompactionRoute::opencode(None),
        // Only other ACP agents negotiate through `available_commands`; an unknown custom
        // Native tier is not ACP-negotiated and fails closed as unsupported (it may override
        // `compaction_route` to declare its own owner). Agui/Terminal stand-ins cannot compact.
        _ => match tier {
            EngineTier::Acp => CompactionRoute::negotiated("acp-available-commands"),
            EngineTier::Native | EngineTier::Agui | EngineTier::Terminal => {
                CompactionRoute::unsupported()
            }
        },
    }
}

/// The ACP adapter's declaration: known families keep their native/extension facts; every other
/// agent is negotiated through its advertised commands.
pub fn acp_route(family: &str) -> CompactionRoute {
    default_route(family, EngineTier::Acp)
}

/// The host adapter's declaration. Only OpenCode carries handshake facts; the other hosted
/// families resolve through the shared table.
pub fn host_route(family: &str, opencode: Option<&OpenCodeHandshake>) -> CompactionRoute {
    match family {
        "opencode" => CompactionRoute::opencode(opencode),
        other => default_route(other, EngineTier::Acp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handshake(version: Option<&str>, disabled: bool) -> OpenCodeHandshake {
        OpenCodeHandshake {
            supports_disable_background_compaction: disabled,
            server_version: version.map(str::to_owned),
        }
    }

    #[test]
    fn every_route_declares_one_owner_and_version() {
        let cases = [
            (
                "claude",
                EngineTier::Native,
                CompactionOwner::NativeAuto,
                true,
                true,
                false,
                "claude-cli",
            ),
            (
                "codex",
                EngineTier::Native,
                CompactionOwner::NativeAuto,
                true,
                true,
                false,
                "codex-app-server",
            ),
            (
                "pi",
                EngineTier::Acp,
                CompactionOwner::NativeAuto,
                true,
                true,
                false,
                "pi-compaction",
            ),
            (
                "cursor",
                EngineTier::Acp,
                CompactionOwner::NativeAuto,
                true,
                true,
                false,
                "cursor-sdk",
            ),
            (
                "muse",
                EngineTier::Acp,
                CompactionOwner::NativeAuto,
                true,
                true,
                false,
                "muse-compaction",
            ),
            (
                "kiro",
                EngineTier::Acp,
                CompactionOwner::HostTriggered,
                true,
                false,
                false,
                "kiro-extension",
            ),
            (
                "deepseek",
                EngineTier::Acp,
                CompactionOwner::NativeAuto,
                false,
                true,
                true,
                "deepseek-dsh-log-v4",
            ),
            (
                "antigravity",
                EngineTier::Acp,
                CompactionOwner::NativeAuto,
                false,
                true,
                true,
                "antigravity-acp",
            ),
            (
                "fx",
                EngineTier::Acp,
                CompactionOwner::Unsupported,
                false,
                false,
                false,
                "none",
            ),
            (
                "opencode",
                EngineTier::Acp,
                CompactionOwner::Unsupported,
                false,
                false,
                true,
                "opencode-server:unknown",
            ),
            (
                "custom-acp",
                EngineTier::Acp,
                CompactionOwner::Unsupported,
                false,
                false,
                true,
                "acp-available-commands",
            ),
            (
                "custom-native",
                EngineTier::Native,
                CompactionOwner::Unsupported,
                false,
                false,
                false,
                "none",
            ),
            (
                "custom-agui",
                EngineTier::Agui,
                CompactionOwner::Unsupported,
                false,
                false,
                false,
                "none",
            ),
            (
                "custom-term",
                EngineTier::Terminal,
                CompactionOwner::Unsupported,
                false,
                false,
                false,
                "none",
            ),
        ];
        for (family, tier, owner, manual, auto, negotiated, version) in cases {
            let route = default_route(family, tier);
            assert_eq!(route.owner, owner, "{family}: owner");
            assert_eq!(route.manual, manual, "{family}: manual");
            assert_eq!(route.auto, auto, "{family}: auto");
            assert_eq!(route.negotiated, negotiated, "{family}: negotiated");
            assert_eq!(route.version, version, "{family}: version");
        }
    }

    #[test]
    fn opencode_handshake_chooses_the_owner_and_bounds_the_version() {
        let host = CompactionRoute::opencode(Some(&handshake(Some("2.3.1"), true)));
        assert_eq!(host.owner, CompactionOwner::HostTriggered);
        assert!(!host.auto);
        assert_eq!(host.version, "opencode-server:2.3.1");
        let native = CompactionRoute::opencode(Some(&handshake(Some("2.2.4"), false)));
        assert_eq!(native.owner, CompactionOwner::NativeAuto);
        assert!(native.auto);
        assert_eq!(native.version, "opencode-server:2.2.4");
        let unknown = CompactionRoute::opencode(None);
        assert_eq!(unknown.owner, CompactionOwner::Unsupported);
        assert_eq!(unknown.version, "opencode-server:unknown");
        let parsed = OpenCodeHandshake::from_open_reply(&serde_json::json!({
            "supportsDisableBackgroundCompaction": true,
            "serverVersion": " 2.3.1!evil<script> ",
        }))
        .unwrap();
        assert_eq!(parsed.server_version.as_deref(), Some("2.3.1evilscript"));
        assert!(OpenCodeHandshake::from_open_reply(&serde_json::json!({})).is_none());
    }

    #[test]
    fn advertised_compact_resolves_only_negotiated_routes() {
        // Negotiated routes are deferred to the driver before the prompt when nothing is advertised.
        let generic = CompactionRoute::negotiated("acp-available-commands");
        let unadvertised = generic.clone().resolve(false);
        assert_eq!(unadvertised.owner, CompactionOwner::Unsupported);
        assert!(!unadvertised.manual);
        assert!(!unadvertised.refuses_compact());
        assert!(!unadvertised.static_unsupported());
        let hosted = generic.resolve(true);
        assert_eq!(hosted.owner, CompactionOwner::HostTriggered);
        assert!(hosted.manual && hosted.negotiated);
        assert!(!hosted.offers_orbyn_compact());
        assert!(!hosted.refuses_compact());
        let opencode = CompactionRoute::opencode(Some(&handshake(Some("2.3.1"), true)));
        let unadvertised = opencode.clone().resolve(false);
        assert_eq!(unadvertised.owner, CompactionOwner::Unsupported);
        assert!(!unadvertised.refuses_compact());
        let advertised = opencode.resolve(true);
        assert_eq!(advertised.owner, CompactionOwner::HostTriggered);
        assert!(advertised.manual);
        let deepseek = CompactionRoute::deepseek();
        assert_eq!(
            deepseek.clone().resolve(false).owner,
            CompactionOwner::NativeAuto
        );
        assert!(!deepseek.clone().resolve(false).manual);
        assert!(deepseek.resolve(true).manual);
        let kiro = CompactionRoute::host_triggered("kiro-extension");
        assert_eq!(kiro.clone().resolve(false), kiro);
        assert!(kiro.offers_orbyn_compact());
    }

    #[test]
    fn static_unsupported_routes_never_offer_compact() {
        let fx = default_route("fx", EngineTier::Acp);
        assert!(fx.static_unsupported() && fx.refuses_compact() && !fx.offers_orbyn_compact());
        let agui = default_route("custom-agui", EngineTier::Agui);
        assert!(
            agui.static_unsupported() && agui.refuses_compact() && !agui.offers_orbyn_compact()
        );
        // A custom Native tier is not ACP-negotiated: it fails closed unless it declares its own route.
        let custom_native = default_route("custom-native", EngineTier::Native);
        assert!(
            custom_native.static_unsupported()
                && custom_native.refuses_compact()
                && !custom_native.offers_orbyn_compact()
                && !custom_native.negotiated
        );
        let opencode = CompactionRoute::opencode(None);
        assert!(!opencode.offers_orbyn_compact());
        assert!(!opencode.static_unsupported());
    }

    #[test]
    fn driver_overrides_match_the_declaration() {
        use crate::agents::driver::EngineDriver;
        use crate::agents::driver::acp::AcpDriver;
        use crate::agents::driver::claude::ClaudeDriver;
        use crate::agents::driver::codex::CodexDriver;
        use crate::agents::engines::known::known_engine;
        use orbyn_contracts::CustomEngine;
        let claude = ClaudeDriver::new(
            "/nonexistent/claude".into(),
            std::time::Duration::from_secs(1),
        );
        assert_eq!(claude.compaction_route(), claude_route());
        let codex = CodexDriver::new("/nonexistent/codex".into(), "workspace-write".into());
        assert_eq!(codex.compaction_route(), codex_route());
        for family in ["kiro", "deepseek", "antigravity", "fx"] {
            let known = known_engine(family).unwrap();
            let mut custom = known.as_custom();
            custom.id = format!("{family}-route-test");
            let driver = AcpDriver::known(custom, known);
            assert_eq!(driver.compaction_route(), acp_route(family), "{family}");
        }
        let generic = AcpDriver::new(CustomEngine {
            id: "acp-route-test".into(),
            name: "ACP Route Test".into(),
            tier: EngineTier::Acp,
            target: "/nonexistent/acp".into(),
            args: Vec::new(),
        });
        assert_eq!(generic.compaction_route(), acp_route("acp-route-test"));
    }
}
