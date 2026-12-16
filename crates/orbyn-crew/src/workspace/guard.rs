//! Re-exports Crew's H1/H2 secret and answer-key guards owned by `orbyn_redaction`.

#[cfg(any(test, feature = "test-support"))]
pub use orbyn_redaction::check_needles;
pub use orbyn_redaction::{
    find_secret, key_labeled, key_needles, redact, refuse_leak, refuse_leak_in, refuse_secret,
    withhold,
};
