//! Antigravity usage history and live quota limits.

pub(crate) mod history;
mod history_proto;
pub(crate) mod limits;
mod limits_parse;
#[cfg(test)]
mod limits_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(super) use history::scan_antigravity_dirs;
pub(super) use history::{CachedAntigravityDb, scan_antigravity};
pub(super) use history_proto::antigravity_rate_model;
pub(super) use limits::{AntigravityLimitsCache, has_managed_runtime};
