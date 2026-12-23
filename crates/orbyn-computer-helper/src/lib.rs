//! Privileged desktop automation helper server (`orbyn-computer-use`).
//!
//! Exposes [`orbyn_computer::DesktopDriver`], OS permission inspection/deep-links, and physical
//! human-input safety monitoring over an authenticated, same-UID Unix domain socket using the
//! versioned NDJSON protocol in [`orbyn_computer::helper_protocol`].

#[cfg(unix)]
mod dispatch;
pub mod permissions;
#[cfg(target_os = "macos")]
mod permissions_macos;
pub mod safety;
#[cfg(target_os = "macos")]
mod safety_macos;
#[cfg(unix)]
pub mod server;
#[cfg(unix)]
pub mod unix_socket;

pub use permissions::{PermissionBackend, PlatformPermissionBackend, current_platform_name};
pub use safety::{
    DOUBLE_ESC_WINDOW_MS, HelperSafetyController, PAUSED_BY_HUMAN_MESSAGE,
    POINTER_TAKEOVER_THRESHOLD_PX, PointerPos, SafetyBackend, SafetyStateMachine,
};
#[cfg(unix)]
pub use server::{HelperServer, HelperServerConfig, HelperServerHandle};
#[cfg(unix)]
pub use unix_socket::{
    BoundUnixListener, is_parent_alive, read_token_file, verify_peer_same_uid,
    verify_token_file_permissions,
};
