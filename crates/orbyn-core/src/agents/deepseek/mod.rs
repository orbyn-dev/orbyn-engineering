//! The bundled DeepSeek Harness runtime: resolution, integrity verification and
//! launch for the built-in DeepSeek provider, plus the profile lifecycle that
//! keeps Orbyn's own DSH_HOME compatible across runtime revisions.
//!
//! DeepSeek is the one engine Orbyn ships itself. Its runtime is never discovered
//! on PATH and never installed from npm; a missing, altered or incompatible copy is
//! reported so the person can repair Orbyn instead.

pub(crate) mod auth;
pub(crate) mod compaction;
pub mod runtime;
