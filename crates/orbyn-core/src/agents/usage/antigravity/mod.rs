//! Antigravity usage history and live quota limits.

pub(crate) mod history;
mod history_proto;
pub(crate) mod limits;
mod limits_parse;
#[cfg(test)]
mod limits_tests;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub(super) use history::{
    CachedAntigravityDb, antigravity_roots, scan_antigravity, scan_antigravity_dirs,
};
pub(super) use history_proto::antigravity_rate_model;
pub(super) use limits::{AntigravityLimitsCache, has_managed_runtime};
