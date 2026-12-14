//! Re-exports [`Scrub`] owned by `crate::redaction`, plus the Flow display length cap.

/// Longest name, claim or reason a screen is given, in characters.
pub(super) const TEXT_MAX: usize = 300;

pub(crate) use crate::redaction::Scrub;
