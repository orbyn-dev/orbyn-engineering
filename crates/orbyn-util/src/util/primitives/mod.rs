//! Pure shared primitives, DTOs, constants, and validators owned at the bottom layer
//! (`crate::util`) so both `store` and `host` remain free of upward domain edges.

pub mod account_merge;
pub mod crew_lifecycle;
pub mod crew_types;
pub mod literal_masker;
pub mod project_icon;
pub mod run_types;
pub mod settings_record;

use zeroize::Zeroizing;

use crate::error::{CoreError, Result};

/// The subdirectory under `data_dir` where local personal skills live.
pub const LOCAL_SKILLS_AREA_DIR: &str = "skills-local";

/// Maximum encoded size in bytes for a single project metadata scope update.
pub const MAX_PROJECT_METADATA_BYTES: usize = 4 * 1024 * 1024;

/// Reason code recorded when a Crew worker stops twice and requires a person.
pub const WORKER_STOPPED_TWICE: &str = "worker_stopped_twice";

/// Returns `true` when `value` is a full 40- or 64-character hex commit SHA.
pub fn is_commit(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// An id as the routes take it: plain characters and a sane length, never a path.
pub fn valid_crew_id(id: &str) -> Result<()> {
    let fine = !id.is_empty()
        && id.len() <= 96
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.'))
        && !id.starts_with('.');
    if fine {
        Ok(())
    } else {
        Err(CoreError::Invalid("that id is not valid".into()))
    }
}

/// Only web pages can be opened. `file:`, `chrome:` and `javascript:` cannot.
pub fn normalize_url(input: &str) -> Result<String> {
    let trimmed = input.trim();
    let invalid = || CoreError::Invalid(format!("{trimmed} is not an http or https URL."));
    let (scheme, rest) = trimmed.split_once("://").ok_or_else(invalid)?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(invalid());
    }
    let (host, path) = match rest.find(['/', '?', '#']) {
        Some(end) => rest.split_at(end),
        None => (rest, "/"),
    };
    if host.is_empty() || host.contains(char::is_whitespace) {
        return Err(invalid());
    }
    Ok(format!("{scheme}://{}{path}", host.to_ascii_lowercase()))
}

/// Claude's folder name for a working folder: every character that is not an ASCII
/// letter or digit becomes `-`, so `C:\code\app` is `C--code-app`.
pub fn project_folder_name(dir: &str) -> String {
    dir.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// A value on its way into a workflow run's environment. It prints nothing and zeroizes when dropped.
pub struct EnvSecret {
    pub key: String,
    value: Zeroizing<String>,
}

impl EnvSecret {
    /// Constructs an environment secret from its key and zeroized value.
    pub fn new(key: String, value: Zeroizing<String>) -> Self {
        Self { key, value }
    }

    /// The value, for the child's environment and the run's output mask only.
    pub fn expose(&self) -> &str {
        &self.value
    }
}

impl std::fmt::Debug for EnvSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnvSecret")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}
