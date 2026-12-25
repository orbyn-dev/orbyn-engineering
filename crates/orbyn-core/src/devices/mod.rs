//! Local devices: thin `Core` + `ApprovalGate` bridge over [`orbyn_devices`]. See [README](README.md).

pub use orbyn_devices::*;

mod agent_access;
mod agent_requests;
#[cfg(test)]
mod agent_requests_tests;

pub use agent_requests::LONG_POLL;
