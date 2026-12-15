//! Re-exports Crew's H1/H2 secret and answer-key guards owned by `crate::redaction`.

#[cfg(test)]
pub use crate::redaction::check_needles;
pub use crate::redaction::{
    find_secret, key_labeled, key_needles, redact, refuse_leak, refuse_leak_in, refuse_secret,
    withhold,
};
