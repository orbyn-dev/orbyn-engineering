//! Opt-in GPUI desktop host shell primitives for Orbyn Engineering ADE <-> IDE mode.
//!
//! Lives beside `desktop/src-tauri` as an independent crate so Tauri builds remain
//! untouched while GPUI / RSCode host integration shares Orbyn's wire contracts,
//! strict origin-guarded bridge allowlist, zero-reload layout state machine,
//! loopback `orbynd` IDE client, and canonical Orbyn themes.

pub mod bridge;
pub mod config;
pub mod layout;
pub mod orbynd_client;
pub mod themes;
