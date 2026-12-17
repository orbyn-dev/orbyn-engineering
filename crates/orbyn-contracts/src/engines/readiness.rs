//! One readiness record per executable, profile, account and host, shared by Crew setup
//! and every chat picker. Stages are ordered; the first step that is not ready is the
//! first failing step, and it names the recovery actions that apply there.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// The ordered readiness checks, from the runtime to a session that can start. The first
/// stage that is not ready is the first failing step.
pub enum ReadinessStep {
    /// The chosen runtime exists and can be run.
    RuntimeInstalled,
    /// The runtime answered a version or handshake probe.
    RuntimeReachable,
    /// The account or login needed for this engine is confirmed.
    Authenticated,
    /// At least one model is available from the engine.
    ModelAvailable,
    /// A session was started (or the engine reported it can start) for this profile.
    SessionStartable,
}
}

wire_enum! {
/// One stage result. Unknown is shown as unknown; NotChecked means the probe stopped
/// at an earlier failing stage.
pub enum ReadinessStageStatus {
    Ready,
    Failed,
    Unknown,
    NotChecked,
}
}

wire_enum! {
/// Where the engine runtime comes from. Only external providers can be located by the
/// person; a bundled runtime is repaired, never pointed at another executable.
pub enum RuntimeSource {
    /// Shipped inside the Orbyn package; there is no executable picker for it.
    Bundled,
    /// The person own program or an explicitly configured external provider.
    External,
    /// Not known, for example a stand-in engine.
    Unknown,
}
}

wire_enum! {
/// How the evidence in a readiness record was obtained.
pub enum ReadinessEvidence {
    /// A probe ran against the chosen executable now.
    Live,
    /// The last probe answer, kept while a fresh probe runs.
    Cached,
    /// A fixture or recorded answer, never a live claim.
    Fixture,
    /// Static engine declarations only; no probe answered.
    Unverified,
}
}

wire_enum! {
/// A recovery action offered at the first failing step. Locate executable is only ever
/// offered for external providers.
pub enum ReadinessAction {
    LocateExecutable,
    SignIn,
    RefreshModels,
    Recheck,
    Repair,
}
}

wire! {
/// The chosen runtime: its source, the executable when safe to show, and its version.
pub struct ReadinessRuntime {
    pub source: RuntimeSource,
    /// The executable the probe used, when safe to show; never a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub version: Option<String>,
}
}

wire! {
/// One readiness stage with plain-text detail; never a secret or a raw environment dump.
pub struct ReadinessStage {
    pub step: ReadinessStep,
    pub status: ReadinessStageStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
}
}

wire! {
/// What a Crew role needs from the engine, checked separately from a chat turn. A working
/// chat model can still be unsuitable for a role; unavailable capabilities stay labelled
/// individually.
pub struct ReadinessRoleCapabilities {
    /// The bot can accept a follow-up message.
    pub follow_up: bool,
    /// A running turn can be steered.
    pub steer: bool,
    /// A running turn can be stopped.
    pub stop: bool,
    /// A saved native session can be resumed.
    pub resume: bool,
    /// The engine can receive Orbyn skills.
    pub skills: bool,
}
}

wire! {
/// One readiness record for an executable, profile, account and host. Crew setup and chat
/// pickers read the same record, so they never present different evidence.
pub struct ProviderReadiness {
    pub engine: String,
    /// Stable key for this record: engine, runtime source/version, host, profile and
    /// connection. Late answers with another key or an older generation are discarded.
    pub key: String,
    pub runtime: ReadinessRuntime,
    /// The execution host the probe ran on (`local` or a named remote host).
    pub host: String,
    /// The profile or instance the probe used; never a credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub profile: Option<String>,
    /// A masked account alias, when the engine reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account: Option<String>,
    /// The connection this record belongs to; empty for the engine default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub connection: Option<String>,
    /// Monotonic generation of the account/profile state this record was probed for.
    pub generation: u64,
    /// When this probe ran, as an RFC 3339 UTC time.
    pub probed_at: String,
    /// When the last good record was probed: a live answer with no failed stage. A failed
    /// recheck keeps the previous value visible; absent until a good probe answer exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_good_at: Option<String>,
    /// Every stage in fixed order: runtime installed, reachable, authenticated, model
    /// available, session startable.
    pub stages: Vec<ReadinessStage>,
    /// First stage that is not ready (Failed or Unknown), or absent when all are ready.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub first_failing_step: Option<ReadinessStep>,
    pub role_capabilities: ReadinessRoleCapabilities,
    /// Recovery actions offered at the first failing step; empty when all are ready.
    pub actions: Vec<ReadinessAction>,
    pub evidence: ReadinessEvidence,
}
}
