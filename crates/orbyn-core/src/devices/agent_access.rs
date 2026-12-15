//! The agent-access state and the setting check every request reads at use time
//! (docs/devices.md, H27).
//!
//! The setting is the person's switch, and the H21 install is the other half:
//! access is on only when both are. The switch still refuses to be turned on.

use orbyn_contracts::{
    AgentAccessState, AgentDeviceGrant, AgentDeviceRequest, AgentGrantBy, AgentGrantScope,
    Approval, DeviceToolList, DeviceToolState,
};

use crate::app::Core;
use crate::devices::PACKAGE;
use crate::error::Result;
use crate::store::DeviceGrant;

/// The setting a person's switch writes.
pub const SETTING: &str = "enable_agent_device_access";
/// The sentence a request gets while the switch is off.
pub const OFF_MESSAGE: &str = "Agent access is off.";
/// The sentence the state carries when the switch is on but the CLI is not installed.
pub const INSTALL_FIRST_MESSAGE: &str = "Install agent-device first.";

impl Core {
    /// The agent-access state for the environment, or for one project's override.
    pub async fn agent_access_state(&self, project: Option<&str>) -> Result<AgentAccessState> {
        let setting = self.agent_access_setting(project)?;
        let installed = setting && agent_device_installed(&self.devices.tools().await);
        let (enabled, reason) = combine(setting, installed);
        let requests: Vec<AgentDeviceRequest> = self
            .store
            .pending_device_requests(project)?
            .iter()
            .map(agent_request)
            .collect();
        let request = requests.last().cloned();
        let grant = self
            .store
            .latest_device_grant(project)?
            .as_ref()
            .map(agent_grant);
        Ok(AgentAccessState {
            enabled,
            request,
            requests,
            grant,
            reason: reason.map(str::to_owned),
        })
    }

    /// Whether the person's switch is on for this environment or project.
    pub fn agent_access_setting(&self, project: Option<&str>) -> Result<bool> {
        Ok(self.preference(SETTING, project)?.as_bool() == Some(true))
    }

    /// The refusal a request reads at use time, or `None` when access is on and
    /// the CLI is ready. The setting is read on every call, never cached.
    pub async fn agent_access_refusal(
        &self,
        project: Option<&str>,
    ) -> Result<Option<&'static str>> {
        if !self.agent_access_setting(project)? {
            return Ok(Some(OFF_MESSAGE));
        }
        if !agent_device_installed(&self.devices.tools().await) {
            return Ok(Some(INSTALL_FIRST_MESSAGE));
        }
        Ok(None)
    }
}

fn agent_request(approval: &Approval) -> AgentDeviceRequest {
    AgentDeviceRequest {
        id: approval.id.clone(),
        agent: approval
            .detail
            .get("agent")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        device: approval
            .detail
            .get("device")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        thread: Some(approval.thread_id.clone()),
    }
}

fn agent_grant(grant: &DeviceGrant) -> AgentDeviceGrant {
    AgentDeviceGrant {
        agent: grant.agent.clone(),
        device: grant.device_id.clone(),
        scope: AgentGrantScope::Thread,
        thread: Some(grant.thread_id.clone()),
        by: (grant.by.as_deref() == Some("lead")).then_some(AgentGrantBy::Lead),
        mode: grant.mode.clone(),
        paused: grant.paused,
    }
}

/// Whether the optional H21 install can run. A row for it exists even when it is
/// missing; only `ready` (files present and Node works) counts, so a tool that cannot
/// run never unlocks the setting.
fn agent_device_installed(tools: &DeviceToolList) -> bool {
    tools
        .tools
        .iter()
        .any(|tool| tool.id == PACKAGE && tool.state == DeviceToolState::Ready)
}

/// The one rule, kept separate from the reads so tests can hold every input pair.
fn combine(setting: bool, installed: bool) -> (bool, Option<&'static str>) {
    if !setting {
        return (false, None);
    }
    if installed {
        (true, None)
    } else {
        (false, Some(INSTALL_FIRST_MESSAGE))
    }
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::DeviceToolRow;

    use super::*;

    #[test]
    fn access_stays_off_when_the_setting_is_off_and_the_cli_is_missing() {
        assert_eq!(combine(false, false), (false, None));
    }

    #[test]
    fn access_is_on_when_the_setting_is_on_and_the_cli_is_installed() {
        assert_eq!(combine(true, true), (true, None));
    }

    #[test]
    fn access_stays_off_with_a_reason_when_the_cli_is_missing() {
        assert_eq!(combine(true, false), (false, Some(INSTALL_FIRST_MESSAGE)));
    }

    #[test]
    fn access_stays_off_when_the_setting_is_off_even_if_the_cli_is_installed() {
        assert_eq!(combine(false, true), (false, None));
    }

    fn list(state: DeviceToolState, version: Option<&str>) -> DeviceToolList {
        DeviceToolList {
            tools: vec![DeviceToolRow {
                id: PACKAGE.to_owned(),
                name: "agent-device".to_owned(),
                required: false,
                state,
                version: version.map(str::to_owned),
                note: None,
            }],
            checked_at: "2026-11-08T10:00:00Z".to_owned(),
        }
    }

    #[test]
    fn only_a_ready_install_counts_as_installed() {
        let installed = |state, version| agent_device_installed(&list(state, version));
        assert!(installed(DeviceToolState::Ready, Some("1.0.0")));
        assert!(!installed(DeviceToolState::Missing, None));
        assert!(!installed(DeviceToolState::Update, Some("0.9.0")));
    }

    #[test]
    fn files_present_but_no_working_node_is_not_installed() {
        // The failed row keeps its version because the files are on disk.
        let tools = list(DeviceToolState::Failed, Some("1.0.0"));
        assert!(!agent_device_installed(&tools));
        let setting_on = true;
        assert_eq!(
            combine(setting_on, agent_device_installed(&tools)),
            (false, Some(INSTALL_FIRST_MESSAGE))
        );
    }
}
