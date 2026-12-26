//! Orbyn product behavior: store, run lifecycle, policy, audit, skills, engines,
//! git, terminal and computer gateway. Transport lives in `orbynd`.

pub mod account;
pub mod agents;
pub mod app;
pub mod browser;
pub mod conversation;
pub mod credentials;
pub mod crew;
pub mod devices;
pub use orbyn_util::error;
pub mod governance;
pub use orbyn_host as host;
pub mod issues;
pub mod library;
pub mod memory;
pub mod operations;
pub mod plugins;
pub mod profiles;
pub mod project;
pub mod redaction;
mod repos;
pub use repos::in_repo;
pub mod settings;
pub mod source_control;
pub use orbyn_store as store;
pub use orbyn_store::{RawThreadEvent, SendAttempt};
pub mod tools;
pub use orbyn_util::util;
pub mod vcs;

#[cfg(test)]
pub(crate) use orbyn_util::testing;

#[cfg(test)]
mod store_tests;

pub use app::{Core, CoreConfig};
pub use error::{CoreError, Result};
