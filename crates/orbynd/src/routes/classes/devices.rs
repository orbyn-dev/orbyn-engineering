//! Devices `Person` route table for `routes::classes`.

pub(super) const PERSON: &[(&str, &str, &str)] = &[
    (
        "DELETE",
        "/api/devices/agent-access/grant",
        "revokes a thread's permission for an agent to drive a device",
    ),
    (
        "POST",
        "/api/devices/agent-access/requests/{id}/answer",
        "the person's once, thread or deny answer to an agent's device request",
    ),
    (
        "PUT",
        "/api/devices/agent-access",
        "turns the person's agent-device access switch on or off",
    ),
    (
        "PUT",
        "/api/devices/agent-access/grant/paused",
        "the person takes a device over from the agent that holds a grant for it, or hands it back",
    ),
    (
        "POST",
        "/api/devices/tools/agent-device/install",
        "the person's explicit click installs the optional agent-device beside Orbyn and never on PATH (docs/devices.md)",
    ),
    (
        "POST",
        "/api/devices/{id}/actions",
        "controls a local device and can expose its screen; every action is a Person write (docs/devices.md)",
    ),
    (
        "PUT",
        "/api/devices/{id}/tools",
        "changes a device's own appearance, text size, location or app permissions; person-only and never reachable through the agent path (docs/devices.md)",
    ),
    (
        "POST",
        "/api/devices/{id}/push",
        "sends a notification payload to an iOS simulator; person-only and never reachable through the agent path (docs/devices.md)",
    ),
    (
        "POST",
        "/api/devices/{id}/start",
        "boots a local simulator from the person's click; person-only and never reachable through the agent path (docs/devices.md)",
    ),
    (
        "POST",
        "/api/devices/{id}/restart",
        "shuts a local simulator down and boots it again from the person's click; person-only and never reachable through the agent path (docs/devices.md)",
    ),
    (
        "POST",
        "/api/devices/{id}/shutdown",
        "shuts a local device down from the person's click; person-only and never reachable through the agent path (docs/devices.md)",
    ),
];
