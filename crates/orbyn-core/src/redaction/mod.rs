//! Secret redaction: thin `Core` delegation facade over [`orbyn_redaction`]. See [README](README.md).

pub use orbyn_redaction::changes;
pub use orbyn_redaction::custom;
pub use orbyn_redaction::redactor_from;
pub use orbyn_redaction::{
    BUILTINS, Builtin, Custom, Labeled, LiteralMasker, MAX_CONTEXT_LINES, MAX_LINE_CHARS,
    MAX_NAME_CHARS, MAX_PATTERN_CHARS, MAX_PATTERNS, MAX_SAMPLE_CHARS, Problem, Redactor, Scrub,
    Span, Stored, StoredPattern, Surface, check_needles, compile, count_hidden_in_value,
    cut_safely, find_secret, key_labeled, key_needles, redact, refuse_leak, refuse_leak_in,
    refuse_secret, withhold,
};

use std::sync::Arc;

use orbyn_contracts::{
    CrewError, RedactionLedger, RedactionPatternDetail, RedactionPatternInput,
    RedactionPatternTest, RedactionPatternTestInput, RedactionSettings, RedactionSurfaceChange,
};

use crate::app::Core;
use crate::error::Result;
use crate::store::Store;

impl orbyn_redaction::CrewNeedlesSource for Core {
    fn store(&self) -> &Store {
        &self.store
    }
}

impl Core {
    /// What the answer keys of a crew's tasks must never share with a worker (H1).
    pub(crate) fn crew_key_needles(
        &self,
        crew_id: &str,
    ) -> std::result::Result<Vec<String>, CrewError> {
        orbyn_redaction::crew_key_needles(&self.store, crew_id)
    }

    /// The detectors for a surface, from the settings as saved. Crew does not come through here:
    /// it uses `Redactor::locked`, which no setting reaches.
    pub fn redactor(&self, surface: Surface, project_id: Option<&str>) -> Result<Arc<Redactor>> {
        orbyn_redaction::redactor_from(&self.store, surface, project_id)
    }

    /// The person's own patterns alone, for text shown back to them: the ledger and its rows are
    /// stored as they are and masked on the way out.
    pub fn display_redactor(&self) -> Result<Arc<Redactor>> {
        orbyn_redaction::display_redactor(&self.store)
    }

    /// The detectors for a transcript file.
    pub fn export_redactor(&self) -> Result<Arc<Redactor>> {
        orbyn_redaction::export_redactor(&self.store)
    }

    pub fn redaction_settings(&self) -> Result<RedactionSettings> {
        orbyn_redaction::redaction_settings(&self.store)
    }

    pub fn change_redaction_surfaces(
        &self,
        actor: &str,
        change: &RedactionSurfaceChange,
    ) -> Result<RedactionSettings> {
        orbyn_redaction::change_redaction_surfaces(&self.store, actor, change)
    }

    pub fn change_redaction_format(
        &self,
        actor: &str,
        id: &str,
        enabled: bool,
    ) -> Result<RedactionSettings> {
        orbyn_redaction::change_redaction_format(&self.store, actor, id, enabled)
    }

    pub fn change_redaction_project(
        &self,
        actor: &str,
        project_id: &str,
        redaction: bool,
    ) -> Result<RedactionSettings> {
        orbyn_redaction::change_redaction_project(&self.store, actor, project_id, redaction)
    }

    pub fn save_redaction_pattern(
        &self,
        actor: &str,
        editing: Option<&str>,
        input: &RedactionPatternInput,
    ) -> Result<RedactionSettings> {
        orbyn_redaction::save_redaction_pattern(&self.store, actor, editing, input)
    }

    pub fn redaction_pattern(&self, id: &str) -> Result<RedactionPatternDetail> {
        orbyn_redaction::redaction_pattern(&self.store, id)
    }

    pub fn delete_redaction_pattern(&self, actor: &str, id: &str) -> Result<RedactionSettings> {
        orbyn_redaction::delete_redaction_pattern(&self.store, actor, id)
    }

    pub fn test_redaction_pattern(
        &self,
        input: &RedactionPatternTestInput,
    ) -> RedactionPatternTest {
        orbyn_redaction::test_redaction_pattern(input)
    }

    pub fn redaction_ledger(
        &self,
        thread_id: Option<&str>,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<RedactionLedger> {
        orbyn_redaction::redaction_ledger(&self.store, thread_id, limit, offset)
    }
}

#[cfg(test)]
mod tests;
