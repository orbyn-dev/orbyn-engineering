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

    /// OpenCode's owner depends on the server's reported background-compaction capability:
    /// with `supportsDisableBackgroundCompaction` Orbyn's default disables the provider's auto
    /// compaction, so the host owns triggering; without it the provider still owns auto.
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
