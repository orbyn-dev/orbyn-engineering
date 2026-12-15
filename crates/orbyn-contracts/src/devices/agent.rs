//! Device tool inspection, agent-device install, and agent access grant contracts.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// What one tool row's inspection found. `update` needs a tested-version pin, which
/// this contract does not have.
pub enum DeviceToolState {
    Ready,
    Missing,
    Update,
    Failed,
}
}

wire! {
/// One row of `GET /api/devices/tools`: a platform tool the device service already
/// inspects, or the optional `agent-device`. No field is a path or a command.
#[serde(deny_unknown_fields)]
pub struct DeviceToolRow {
    /// A fixed id from the service, never used as a command or a selector.
    pub id: String,
    pub name: String,
    /// Required tools are the platform's own; `agent-device` is optional.
    pub required: bool,
    pub state: DeviceToolState,
    /// The version the tool reports, or the pinned `agent-device` version; absent
    /// when a platform tool is missing or its version could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub version: Option<String>,
    /// A plain sentence for a failed row, never raw tool output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}
}

wire! {
/// `GET /api/devices/tools`.
#[serde(deny_unknown_fields)]
pub struct DeviceToolList {
    pub tools: Vec<DeviceToolRow>,
    /// When the service read the tool rows, as an RFC 3339 UTC timestamp.
    pub checked_at: String,
}
}

wire_enum! {
/// `POST /api/devices/tools/agent-device/install`'s outcome. A failed install is a
/// normal answer: the files were refused or the download failed and nothing is installed.
pub enum DeviceToolInstallState {
    Done,
    Failed,
}
}

wire! {
/// The answer to the one install Orbyn runs. `error` is fixed copy, never raw
/// download or archive output; `version` is the pin that was attempted.
#[serde(deny_unknown_fields)]
pub struct DeviceToolInstallResult {
    pub state: DeviceToolInstallState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}
}

wire_enum! {
/// How long an agent's answer lasts. `once` covers one command; `thread` lasts
/// until the thread closes or the person revokes it.
pub enum AgentGrantScope {
    Once,
    Thread,
}
}

wire_enum! {
/// Who answered an agent's request: the person at the desktop, or the lead path.
pub enum AgentGrantBy {
    Person,
    Lead,
}
}

wire_enum! {
/// The state of one agent device request as the shim waits on it.
pub enum AgentDeviceStatus {
    Waiting,
    Once,
    Thread,
    Denied,
}
}

wire_enum! {
/// The person's answer to one request: this command only, this thread, or no.
pub enum AgentDeviceDecision {
    Once,
    Thread,
    Deny,
}
}

wire! {
/// `POST /api/devices/agent-access/requests`: the shim names the device and
/// agent; the thread comes from the per-run token, never the body.
#[serde(deny_unknown_fields)]
pub struct AgentDeviceRequestInput {
    pub device: String,
    pub agent: String,
}
}

wire! {
/// The answer to opening a request. `waiting` means the shim should poll;
/// `once`, `thread` or `denied` means the request was already answered by an
/// existing grant or the lead path.
#[serde(deny_unknown_fields)]
pub struct AgentDeviceOpened {
    pub id: String,
    pub status: AgentDeviceStatus,
}
}

wire! {
/// `GET /api/devices/agent-access/requests/{id}`: the answer, after a long poll.
/// A denial may carry the words the person gave; they are read once.
#[serde(deny_unknown_fields)]
pub struct AgentDeviceState {
    pub status: AgentDeviceStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reply: Option<String>,
}
}

wire! {
/// `POST /api/devices/agent-access/requests/{id}/answer`: a person's decision
/// and, for a denial, the words the agent reads.
#[serde(deny_unknown_fields)]
pub struct AgentDeviceAnswer {
    pub decision: AgentDeviceDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reply: Option<String>,
}
}

wire! {
/// `PUT /api/devices/agent-access`: the person's switch. A write that turns it
/// on is refused while agent device access stays unbuilt.
#[serde(deny_unknown_fields)]
pub struct AgentAccessSetting {
    pub enabled: bool,
}
}

wire! {
/// One waiting request for an agent to use a device.
#[serde(deny_unknown_fields)]
pub struct AgentDeviceRequest {
    pub id: String,
    pub agent: String,
    pub device: String,
    pub thread: Option<String>,
}
}

wire! {
/// One answer that lets an agent use a device.
#[serde(deny_unknown_fields)]
pub struct AgentDeviceGrant {
    pub agent: String,
    pub device: String,
    pub scope: AgentGrantScope,
    pub thread: Option<String>,
    /// `lead` when the lead path answered; absent for a person's answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub by: Option<AgentGrantBy>,
    /// The mode the answer was made under, when the service records it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mode: Option<String>,
    /// The person has taken the device over (frame device-agent-paused): the agent's requests are refused until they
    /// hand it back.
    #[serde(default)]
    pub paused: bool,
}
}

wire! {
/// `PUT /api/devices/agent-access/grant/paused`: take a device over from the agent that holds a grant for it, or hand
/// it back. The grant itself stays.
#[serde(deny_unknown_fields)]
pub struct AgentGrantPause {
    pub thread: String,
    pub device: String,
    pub paused: bool,
}
}

wire! {
/// `GET /api/devices/agent-access`: H27's one state. `enabled` is true only when
/// the setting is on and the optional agent-device CLI is ready.
#[serde(deny_unknown_fields)]
pub struct AgentAccessState {
    pub enabled: bool,
    pub request: Option<AgentDeviceRequest>,
    /// Every waiting device request, oldest first (Pass 515). Empty when none wait.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<AgentDeviceRequest>>")]
    pub requests: Vec<AgentDeviceRequest>,
    pub grant: Option<AgentDeviceGrant>,
    /// A plain sentence the service gives when access could be on but is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
}
}
