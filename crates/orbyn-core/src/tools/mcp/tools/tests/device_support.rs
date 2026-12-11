//! The device fixtures: the tool names a machine like this one lists and reads, the argv the fake
//! platform ran, and the approvals the gate is holding.

use super::*;

/// The device tool names a machine like this one lists, in the table's order.
pub(super) fn device_tool_names(devices: &crate::devices::Devices) -> Vec<String> {
    tool_specs(devices.tools_available())
        .filter_map(|spec| spec["name"].as_str().map(str::to_owned))
        .filter(|name| is_device_tool(name))
        .collect()
}

/// Every device tool, in the table's order, so a test can walk the whole surface.
pub(super) fn device_tools() -> [&'static str; 10] {
    [
        "orbyn_device_list",
        "orbyn_device_screenshot",
        "orbyn_device_fold",
        "orbyn_device_unfold",
        "orbyn_device_rotate",
        "orbyn_device_button",
        "orbyn_device_hinge",
        "orbyn_device_hinge_preset",
        "orbyn_device_power_off",
        "orbyn_device_open",
    ]
}

/// Every argv the fake platform tool ran, as the words after the tool name.
pub(super) fn device_calls(w: &DeviceWorld, tool: &str) -> Vec<Vec<String>> {
    w.fake
        .calls()
        .into_iter()
        .filter(|call| call["tool"] == tool)
        .map(|call| {
            call["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap().to_owned())
                .collect()
        })
        .collect()
}

/// Whether an argv ends with exactly these words.
pub(super) fn argv_ends_with(argv: &[String], tail: &[&str]) -> bool {
    argv.len() >= tail.len()
        && argv[argv.len() - tail.len()..]
            .iter()
            .zip(tail)
            .all(|(word, wanted)| word == wanted)
}

/// The approvals waiting for a person, once a tool has asked the gate in a mode that asks.
pub(super) async fn wait_for_pending_approval(w: &DeviceWorld) -> Vec<orbyn_contracts::Approval> {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let pending = w
                .core
                .store
                .list_approvals(Some(orbyn_contracts::ApprovalState::Pending))
                .unwrap();
            if !pending.is_empty() {
                return pending;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the tool never asked the gate")
}
