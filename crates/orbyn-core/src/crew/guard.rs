//! Re-exports Crew's H1/H2 secret and answer-key guards owned by `crate::redaction`.

pub use crate::redaction::{
    Labeled, check_needles, find_secret, key_labeled, key_needles, redact, refuse_leak,
    refuse_leak_in, refuse_secret, withhold,
};
