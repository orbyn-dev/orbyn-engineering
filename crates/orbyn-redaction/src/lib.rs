//! Secret redaction: recognised formats, custom patterns, per-surface and per-project
//! settings, ledger summaries, and Crew's H1/H2 secret and answer-key guards.

pub mod api;
pub mod builtin;
pub mod changes;
pub mod crew_scrub;
pub mod custom;
pub mod ledger;
mod prefilter;
pub mod redactor;
pub mod settings;

pub use api::{
    change_redaction_format, change_redaction_project, change_redaction_surfaces,
    delete_redaction_pattern, display_redactor, export_redactor, redaction_pattern,
    redaction_settings, redactor_from, save_redaction_pattern, test_redaction_pattern,
};
pub use builtin::{BUILTINS, Builtin};
pub use crew_scrub::{
    CrewNeedlesSource, Labeled, Scrub, check_needles, crew_key_needles, find_secret, key_labeled,
    key_needles, redact, refuse_leak, refuse_leak_in, refuse_secret, withhold,
};
pub use custom::{
    MAX_CONTEXT_LINES, MAX_LINE_CHARS, MAX_NAME_CHARS, MAX_PATTERN_CHARS, MAX_PATTERNS,
    MAX_SAMPLE_CHARS, Problem, compile,
};
pub use ledger::redaction_ledger;
pub use orbyn_util::util::primitives::literal_masker::LiteralMasker;
pub use redactor::{Custom, Redactor, Span, count_hidden_in_value, cut_safely};
pub use settings::{Stored, StoredPattern, Surface};
