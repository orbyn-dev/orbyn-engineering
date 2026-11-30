//! The read-only agent-access state (docs/devices.md, H27).
//!
//! The setting is the person's switch, and the H21 install is the other half: access
//! is on only when both are. H27 PR 1 has no request or grant producer yet, so both
//! are always `None`.

use orbyn_contracts::{AgentAccessState, DeviceToolList, DeviceToolState};

use super::PACKAGE;
use crate::app::Core;
use crate::error::Result;

/// The sentence the state carries when the switch is on but the CLI is not installed.
const INSTALL_FIRST_MESSAGE: &str = "Install agent-device first.";

impl Core {
    /// The agent-access state for the environment, or for one project's override.
    pub async fn agent_access_state(&self, project: Option<&str>) -> Result<AgentAccessState> {
        let stored = self.preference("enable_agent_device_access", project)?;
        let setting = stored.as_bool() == Some(true);
        let installed = setting && agent_device_installed(&self.devices.tools().await);
        let (enabled, reason) = combine(setting, installed);
        Ok(AgentAccessState {
            enabled,
            request: None,
            grant: None,
            reason: reason.map(str::to_owned),
        })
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
