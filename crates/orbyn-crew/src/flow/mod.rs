pub mod helpers;

/// Re-exports [`Scrub`] owned by `orbyn_redaction`, plus the Flow display length cap.
pub mod scrub {
    /// Longest name, claim or reason a screen is given, in characters.
    pub const TEXT_MAX: usize = 300;

    pub use orbyn_redaction::Scrub;
}
