//! The inputs a run and an ephemeral approval turn carry. Kept apart from the driver
//! contract so the trait and its large input types each stay readable.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::RunKind;

fn default_ready_status() -> orbyn_contracts::ForgeIdentityStatus {
    orbyn_contracts::ForgeIdentityStatus::Ready
}

/// Resolved GitHub forge identity carried into an agent run's isolated child environment.
/// Never contains raw tokens or secrets.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RunForgeIdentity {
    pub host: String,
    pub repository: String,
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub rule_label: String,
    #[serde(default)]
    pub origin_id: Option<String>,
    #[serde(default = "default_ready_status")]
    pub status: orbyn_contracts::ForgeIdentityStatus,
}

/// A named connection's spawn environment, split by source: non-secret `environment` values
/// and bound keychain secrets. Confined runs keep the plain settings and withhold every
/// secret; values are never logged or returned.
#[derive(Clone, Debug, Default)]
pub struct InstanceEnv {
    pub plain: Vec<(String, String)>,
    pub secrets: Vec<(String, String)>,
}

impl InstanceEnv {
    pub fn is_empty(&self) -> bool {
        self.plain.is_empty() && self.secrets.is_empty()
    }

    /// Plain settings first, then bound secrets, for a process that may receive both.
    pub fn all(&self) -> Vec<(String, String)> {
        self.plain.iter().chain(&self.secrets).cloned().collect()
    }
}

/// Provenance and sequencing metadata for a structured historical handoff item.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StructuredHistoricalMetadata {
    pub thread_id: String,
    pub run_id: Option<String>,
    pub item_id: String,
    pub seq: i64,
    pub ts: String,
    pub status: Option<String>,
    pub truncated: bool,
}

/// One normalized historical message or activity item for native provider replay (such as Codex).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StructuredHistoricalMessage {
    pub role: String,
    pub kind: orbyn_contracts::HistoricalItemKind,
    pub content: String,
    pub metadata: StructuredHistoricalMetadata,
}

/// Everything a driver needs for one run.
#[derive(Clone, Debug)]
pub struct RunSpec {
    pub run_id: String,
    pub thread_id: String,
    /// Where the engine process starts. Claude starts in the checkout, so the project's
    /// own instructions are the primary ones; Codex's process starts at the workspace
    /// root and its turns name the checkout; every other engine starts in the checkout.
    pub cwd: PathBuf,
    /// The selected checkout, which is the only place this run may write.
    pub checkout: PathBuf,
    /// The shared skills library. An engine that does not start there may add it as an
    /// extra folder, for its skills and reference only.
    pub library: PathBuf,
    /// A per-run read-only copy of the device-local skills, laid out as a
    /// `.claude/skills` root, for an engine that discovers skills natively.
    pub local_skills: Option<PathBuf>,
    /// The prompt, with its workspace context already in front of it.
    pub prompt: String,
    /// The prompt alone, for engines that cannot take context.
    pub user_prompt: String,
    /// The Orbyn context alone, for engines with a separate instructions channel.
    pub context: String,
    pub kind: RunKind,
    pub mode: orbyn_contracts::PermissionMode,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Choices beyond model and effort, by `ModelOption` id.
    pub options: BTreeMap<String, String>,
    /// The engine's own session id from an earlier run of this thread.
    pub resume: Option<String>,
    /// Per-run MCP URL; the token inside it is revoked at run end.
    pub mcp_url: Option<String>,
    /// The connection's declared external server URL (OpenCode's `server_url`): `Some`
    /// attaches through the engine host's native OpenCode family; `None` uses the engine's
    /// own local server or the product default. Never a credential.
    pub server_url: Option<String>,
    /// Private scratch directory for this run, removed at run end.
    pub run_dir: PathBuf,
    /// Set for a crew worker: the engine process starts under this restriction. A driver
    /// that cannot apply it must not start the run.
    pub confine: Option<crate::host::confine::Confinement>,
    /// Set for a crew worker: the task it works. Its engine process carries a git identity that names the task
    /// (`worker_identity`), so a commit it makes can be told from a person's.
    pub crew_task: Option<String>,
    /// A JSON Schema the engine enforces on this turn's final message itself (M20), for an engine that takes one natively
    /// (`EngineDriver::native_result_schema`). The core still validates the message it gets; this only constrains it.
    pub result_schema: Option<serde_json::Value>,
    /// Paths to files attached to this turn (masked copies where applicable).
    pub attachments: Vec<PathBuf>,
    /// Resolved GitHub forge identity for child-process isolation (`None` for non-GitHub checkouts).
    pub forge_identity: Option<RunForgeIdentity>,
}

impl RunSpec {
    /// Internal run-option key marking a channel-bot child run. Drivers read it only through
    /// [`RunSpec::is_channel_bot`]; it is never forwarded as an engine config option.
    pub(crate) const CHANNEL_BOT_OPTION: &'static str = "orbyn:channel_bot";

    /// Internal run-option key carrying serialized [`StructuredHistoricalMessage`] replay items
    /// for drivers that support native historical replay (such as Codex). Never forwarded as
    /// a provider config option.
    pub(crate) const NATIVE_HANDOFF_OPTION: &'static str = "orbyn:native_handoff";

    /// Marks a channel-bot child run's options without touching the model-option choices.
    pub(crate) fn channel_bot_options(
        mut options: std::collections::BTreeMap<String, String>,
        channel_bot: bool,
    ) -> std::collections::BTreeMap<String, String> {
        if channel_bot {
            options.insert(Self::CHANNEL_BOT_OPTION.to_owned(), "1".to_owned());
        }
        options
    }

    /// Attaches structured historical replay messages onto `options` when non-empty.
    pub(crate) fn with_native_handoff_options(
        mut options: BTreeMap<String, String>,
        messages: Option<&[StructuredHistoricalMessage]>,
    ) -> BTreeMap<String, String> {
        if let Some(messages) = messages.filter(|list| !list.is_empty())
            && let Ok(encoded) = serde_json::to_string(messages)
        {
            options.insert(Self::NATIVE_HANDOFF_OPTION.to_owned(), encoded);
        }
        options
    }

    /// True for a channel-bot child run (a Crew bot dispatched through the channel router,
    /// which has no formal `crew_task` row).
    pub fn is_channel_bot(&self) -> bool {
        self.options
            .get(Self::CHANNEL_BOT_OPTION)
            .is_some_and(|value| value == "1")
    }

    /// Returns any structured historical replay messages carried on this run spec.
    pub fn native_handoff_messages(&self) -> Vec<StructuredHistoricalMessage> {
        self.options
            .get(Self::NATIVE_HANDOFF_OPTION)
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default()
    }
}

/// A separate, ephemeral approval turn. It has no checkout, session, attachments,
/// MCP binding or tools. Budgets distinguish the provider's output cap and
/// estimated-spend stop from post-usage acceptance limits. Neither total input
/// usage nor billed spend has a hard pre-spend ceiling.
#[derive(Clone, Debug)]
pub struct ApprovalSpec {
    pub run_id: String,
    pub thread_id: String,
    pub prompt: String,
    pub family: String,
    pub model: String,
    pub effort: Option<String>,
    pub options: BTreeMap<String, String>,
    /// Version obtained by the registry's ordinary status path, never inferred.
    pub engine_version: Option<String>,
    pub deadline: std::time::Instant,
    pub max_output_tokens: u32,
    /// Reject an answer whose reported total usage exceeds this; usage may
    /// already have been spent before it is reported.
    pub max_reported_tokens: u64,
    /// Provider estimated-spend stop, which can overshoot. Core also rejects a
    /// completed answer reporting estimated cost above this amount.
    pub estimated_spend_stop_usd: f64,
}
