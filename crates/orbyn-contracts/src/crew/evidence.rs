//! The result of one check run. Written only by the core.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::common::{CrewRole, Verdict, count, envelope, written_by};
use super::text::{CrewCommit, CrewHash, CrewId, CrewShortText};

wire_enum! {
pub enum CheckOutcome {
    Pass,
    Fail,
    Error,
    Skipped,
}
}

wire_enum! {
pub enum ArtifactKind {
    Screenshot,
    Diff,
    Report,
    Log,
}
}

wire! {
#[serde(deny_unknown_fields)]
pub struct EvidenceArtifact {
    pub kind: ArtifactKind,
    pub hash: CrewHash,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<CrewShortText>,
}
}

/// The most bytes a stored page detail takes once serialized.
pub const PAGE_DETAIL_MAX_BYTES: usize = 4096;
/// The most first errors, rule names, and the longest of each, that a page detail keeps.
pub const PAGE_ERRORS_MAX: usize = 3;
pub const PAGE_ERROR_CHARS: usize = 200;
pub const PAGE_RULES_MAX: usize = 10;
pub const PAGE_RULE_CHARS: usize = 64;
pub const PAGE_LABEL_CHARS: usize = 64;

wire! {
/// What one page check observed, capped so the stored row stays small. Numbers are whole: a stored object holds integers
/// only, so a ratio is parts per million. `truncated` says the core cut a list or a text to fit the cap.
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PageDetail {
    Preview {
        /// The page's HTTP status, when the host reported one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        status: Option<u16>,
        console_errors: u32,
        first_errors: Vec<String>,
        #[serde(default)]
        truncated: bool,
    },
    Accessibility {
        violations: u32,
        minor: u32,
        moderate: u32,
        serious: u32,
        critical: u32,
        rules: Vec<String>,
        #[serde(default)]
        truncated: bool,
    },
    Performance {
        metric: String,
        #[ts(type = "number")]
        measured: u64,
        #[ts(type = "number")]
        limit: u64,
        unit: String,
        #[serde(default)]
        truncated: bool,
    },
    Visual {
        #[ts(type = "number")]
        differing_pixels: u64,
        #[ts(type = "number")]
        total_pixels: u64,
        /// The most the check allowed to differ, in parts per million of the pixels.
        limit_ppm: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        baseline: Option<CrewHash>,
        #[serde(default)]
        truncated: bool,
    },
}
}

impl PageDetail {
    /// Checks the caps the core applies before it stores a detail.
    pub fn validate(&self) -> Verdict {
        fn check_texts<'a>(
            what: &str,
            mut items: impl ExactSizeIterator<Item = &'a str>,
            max: usize,
            chars: usize,
        ) -> Verdict {
            if items.len() > max {
                return Err(super::common::CrewError::invalid(format!(
                    "page.{what}: at most {max}"
                )));
            }
            if items.any(|item| item.chars().count() > chars) {
                return Err(super::common::CrewError::invalid(format!(
                    "page.{what}: each at most {chars} characters"
                )));
            }
            Ok(())
        }
        match self {
            Self::Preview { first_errors, .. } => {
                check_texts(
                    "first_errors",
                    first_errors.iter().map(String::as_str),
                    PAGE_ERRORS_MAX,
                    PAGE_ERROR_CHARS,
                )?;
            }
            Self::Accessibility { rules, .. } => {
                check_texts(
                    "rules",
                    rules.iter().map(String::as_str),
                    PAGE_RULES_MAX,
                    PAGE_RULE_CHARS,
                )?;
            }
            Self::Performance { metric, unit, .. } => {
                check_texts(
                    "metric and unit",
                    [metric.as_str(), unit.as_str()].into_iter(),
                    2,
                    PAGE_LABEL_CHARS,
                )?;
            }
            Self::Visual { .. } => {}
        }
        let bytes = serde_json::to_string(self).map_or(usize::MAX, |text| text.len());
        if bytes > PAGE_DETAIL_MAX_BYTES {
            return Err(super::common::CrewError::invalid(format!(
                "page: at most {PAGE_DETAIL_MAX_BYTES} bytes"
            )));
        }
        Ok(())
    }
}

crew_object! {
/// What ran, on which commit, and what it proves and does not prove.
pub struct Evidence {
    pub run_id: CrewId,
    pub check: CrewId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub claim: Option<CrewHash>,
    /// The exact command, or the check's own description when nothing ran.
    pub command: CrewShortText,
    pub outcome: CheckOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub exit_code: Option<u32>,
    #[ts(type = "number")]
    pub duration_ms: u64,
    pub commit: CrewCommit,
    pub log_hash: CrewHash,
    /// Redacted by the core before it is stored; at most 4000 characters.
    pub excerpt: String,
    pub artifacts: Vec<EvidenceArtifact>,
    pub proves: CrewShortText,
    pub does_not_prove: CrewShortText,
    /// What a page check observed, capped. Absent for every other check, and for a row stored before it existed, so those
    /// rows keep their bytes and their id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub page: Option<PageDetail>,
}
}

impl Evidence {
    pub fn validate(&self) -> Verdict {
        envelope(self.v, &self.author)?;
        written_by("evidence", &self.author, &[CrewRole::Core])?;
        if self.excerpt.chars().count() > 4000 {
            return Err(super::common::CrewError::invalid(
                "excerpt: at most 4000 characters",
            ));
        }
        if let Some(page) = &self.page {
            page.validate()?;
        }
        count("artifacts", self.artifacts.len(), 0, 64)
    }
}
