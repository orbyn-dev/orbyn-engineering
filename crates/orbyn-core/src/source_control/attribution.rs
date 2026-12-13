//! Shared Orbyn co-author attribution constants, formatting, run-context guidance, and
//! preference lookup for git commits, pull requests, and issues.

use crate::app::Core;

pub const PREF_ORBYN_COAUTHOR_ATTRIBUTION: &str = "orbyn_coauthor_attribution";
pub const COMMIT_TRAILER: &str =
    "Co-Authored-By: Orbyn Engineering <368427530+OrbynEngineering@users.noreply.github.com>";
pub const BODY_ATTRIBUTION: &str =
    "Co-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)";

const ORBYN_COAUTHOR_EMAIL: &str = "368427530+orbynengineering@users.noreply.github.com";

fn has_commit_trailer(message: &str) -> bool {
    message.lines().any(|line| {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        trimmed.eq_ignore_ascii_case(COMMIT_TRAILER)
            || (lower.starts_with("co-authored-by:") && lower.contains(ORBYN_COAUTHOR_EMAIL))
    })
}

fn looks_like_git_trailer(line: &str) -> bool {
    let Some((key, value)) = line.trim().split_once(": ") else {
        return false;
    };
    !key.is_empty()
        && !value.trim().is_empty()
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn ends_with_trailer_block(trimmed: &str) -> bool {
    let lines: Vec<&str> = trimmed.lines().collect();
    let Some(last_non_empty) = lines.iter().rposition(|line| !line.trim().is_empty()) else {
        return false;
    };
    let mut start = last_non_empty;
    while start > 0 && !lines[start - 1].trim().is_empty() {
        start -= 1;
    }
    // A single-paragraph message is the subject block, not a trailer block: conventional subjects
    // such as `feat: add login` still require a blank line before the trailer block.
    let has_preceding_paragraph = lines[..start].iter().any(|line| !line.trim().is_empty());
    has_preceding_paragraph
        && lines[start..=last_non_empty]
            .iter()
            .all(|line| looks_like_git_trailer(line))
}

/// Appends [`COMMIT_TRAILER`] to `message`, joining an existing trailing Git trailer block or
/// starting a new trailer paragraph after a blank line, and deduplicating case-insensitively.
pub fn append_commit_trailer(message: &str) -> String {
    if message.trim().is_empty() {
        return message.to_owned();
    }
    let trimmed = message.trim_end();
    if has_commit_trailer(trimmed) {
        return trimmed.to_owned();
    }
    if ends_with_trailer_block(trimmed) {
        format!("{trimmed}\n{COMMIT_TRAILER}")
    } else {
        format!("{trimmed}\n\n{COMMIT_TRAILER}")
    }
}

fn has_body_attribution(body: &str) -> bool {
    body.lines().any(|line| {
        let lower = line.trim().to_ascii_lowercase();
        lower.contains("co-authored with [orbyn engineering](https://orbyn.dev/)")
            || (lower.starts_with("co-authored with ") && lower.contains("orbyn engineering"))
    })
}

/// Appends [`BODY_ATTRIBUTION`] to a pull request or issue body, deduplicating case-insensitively.
pub fn append_body_attribution(body: &str) -> String {
    let trimmed = body.trim_end();
    if has_body_attribution(trimmed) {
        return trimmed.to_owned();
    }
    if trimmed.is_empty() {
        BODY_ATTRIBUTION.to_owned()
    } else {
        format!("{trimmed}\n\n{BODY_ATTRIBUTION}")
    }
}

/// Returns concise run-context instructions reflecting whether Orbyn co-author attribution is
/// enabled for the run's project.
pub fn run_context_guidance(enabled: bool) -> String {
    if enabled {
        format!(
            "Orbyn co-author attribution is enabled (`{PREF_ORBYN_COAUTHOR_ATTRIBUTION}` = true). \
             When creating git commits, end the commit message with a blank line (or join the existing trailer block) and:\n\
             {COMMIT_TRAILER}\n\
             When opening pull requests or creating issues, include:\n\
             {BODY_ATTRIBUTION}"
        )
    } else {
        format!(
            "Orbyn co-author attribution is disabled for this project (`{PREF_ORBYN_COAUTHOR_ATTRIBUTION}` = false). \
             Do NOT add `Co-Authored-By:`, Orbyn attribution lines, or AI credit trailers to commits, pull requests, or issues. \
             Preserve only repo-required non-credit trailers such as `Orbyn-Task:` when instructed."
        )
    }
}

impl Core {
    /// Whether Orbyn co-author attribution is enabled globally or for `project_id`.
    /// Defaults to `true` when missing or when preference resolution fails.
    pub fn orbyn_coauthor_attribution_enabled(&self, project_id: Option<&str>) -> bool {
        let value = match self.preference(PREF_ORBYN_COAUTHOR_ATTRIBUTION, project_id) {
            Ok(value) => Some(value),
            Err(_) if project_id.is_some() => {
                self.preference(PREF_ORBYN_COAUTHOR_ATTRIBUTION, None).ok()
            }
            Err(_) => None,
        };
        value.and_then(|value| value.as_bool()).unwrap_or(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CoreConfig, store::NewProject, testing::TempDir};
    use serde_json::{Value, json};
    use std::collections::BTreeMap;

    #[test]
    fn commit_trailer_starts_new_paragraph_after_subject_or_body() {
        assert_eq!(
            append_commit_trailer("Add login flow"),
            format!("Add login flow\n\n{COMMIT_TRAILER}")
        );
        assert_eq!(
            append_commit_trailer("feat: add login flow\n"),
            format!("feat: add login flow\n\n{COMMIT_TRAILER}")
        );
        assert_eq!(
            append_commit_trailer("feat: add login\n\nHandles OAuth callback.\n\n"),
            format!("feat: add login\n\nHandles OAuth callback.\n\n{COMMIT_TRAILER}")
        );
        assert_eq!(
            append_commit_trailer("feat: add login\n\nProse line\nSigned-off-by: Alice <a@b.c>"),
            format!(
                "feat: add login\n\nProse line\nSigned-off-by: Alice <a@b.c>\n\n{COMMIT_TRAILER}"
            )
        );
    }

    #[test]
    fn commit_trailer_joins_existing_trailer_block() {
        assert_eq!(
            append_commit_trailer(
                "fix: race condition\n\nSigned-off-by: Alice <alice@example.com>"
            ),
            format!(
                "fix: race condition\n\nSigned-off-by: Alice <alice@example.com>\n{COMMIT_TRAILER}"
            )
        );
        assert_eq!(
            append_commit_trailer(
                "fix: crew task\n\nOrbyn-Task: task-42\nSigned-off-by: Bob <bob@example.com>\n"
            ),
            format!(
                "fix: crew task\n\nOrbyn-Task: task-42\nSigned-off-by: Bob <bob@example.com>\n{COMMIT_TRAILER}"
            )
        );
    }

    #[test]
    fn commit_trailer_deduplicates_and_preserves_empty() {
        assert_eq!(append_commit_trailer(""), "");
        assert_eq!(append_commit_trailer("  \n "), "  \n ");

        let exact_lower = format!("feat: x\n\n{}\n", COMMIT_TRAILER.to_ascii_lowercase());
        assert_eq!(append_commit_trailer(&exact_lower), exact_lower.trim_end());

        let email_match = "feat: x\n\nco-authored-by: Custom Name <368427530+orbynengineering@users.noreply.github.com>";
        assert_eq!(append_commit_trailer(email_match), email_match);
    }

    #[test]
    fn body_attribution_formats_empty_nonempty_and_deduplicates() {
        assert_eq!(append_body_attribution(""), BODY_ATTRIBUTION);
        assert_eq!(append_body_attribution("  \n\t "), BODY_ATTRIBUTION);
        assert_eq!(
            append_body_attribution("Fixes issue #10\n\n"),
            format!("Fixes issue #10\n\n{BODY_ATTRIBUTION}")
        );

        let existing = format!("Summary\n\n{}\n", BODY_ATTRIBUTION.to_ascii_uppercase());
        assert_eq!(append_body_attribution(&existing), existing.trim_end());

        let alt = "Summary\n\nCo-authored with Orbyn Engineering (@OrbynEngineering)";
        assert_eq!(append_body_attribution(alt), alt);
    }

    #[test]
    fn run_context_guidance_reflects_enabled_state_without_generated_with() {
        let on = run_context_guidance(true);
        assert!(on.contains(COMMIT_TRAILER));
        assert!(on.contains(BODY_ATTRIBUTION));
        assert!(!on.to_ascii_lowercase().contains("generated with"));
        assert!(!on.to_ascii_lowercase().contains("generated by"));

        let off = run_context_guidance(false);
        assert!(off.contains(PREF_ORBYN_COAUTHOR_ATTRIBUTION));
        assert!(off.contains("Do NOT add `Co-Authored-By:`"));
        assert!(off.contains("Orbyn-Task:"));
        assert!(!off.to_ascii_lowercase().contains("generated with"));
        assert!(!off.to_ascii_lowercase().contains("generated by"));
    }

    #[test]
    fn preference_resolves_global_and_project_overrides_and_defaults_true() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();

        let path = dir.path().join("repo");
        std::fs::create_dir_all(&path).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: path.to_str().unwrap(),
                name: "repo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();

        // Global default is true.
        assert!(core.orbyn_coauthor_attribution_enabled(None));
        assert!(core.orbyn_coauthor_attribution_enabled(Some(&project.id)));
        assert!(core.orbyn_coauthor_attribution_enabled(Some("missing-project")));

        // Global false disables both global and inheriting projects.
        core.set_preferences(
            None,
            &BTreeMap::from([(PREF_ORBYN_COAUTHOR_ATTRIBUTION.into(), json!(false))]),
        )
        .unwrap();
        assert!(!core.orbyn_coauthor_attribution_enabled(None));
        assert!(!core.orbyn_coauthor_attribution_enabled(Some(&project.id)));
        assert!(!core.orbyn_coauthor_attribution_enabled(Some("missing-project")));

        // Per-project true overrides global false.
        core.set_preferences(
            Some(&project.id),
            &BTreeMap::from([(PREF_ORBYN_COAUTHOR_ATTRIBUTION.into(), json!(true))]),
        )
        .unwrap();
        assert!(!core.orbyn_coauthor_attribution_enabled(None));
        assert!(core.orbyn_coauthor_attribution_enabled(Some(&project.id)));

        // Per-project Value::Null clears the override and inherits global false.
        core.set_preferences(
            Some(&project.id),
            &BTreeMap::from([(PREF_ORBYN_COAUTHOR_ATTRIBUTION.into(), Value::Null)]),
        )
        .unwrap();
        assert!(!core.orbyn_coauthor_attribution_enabled(Some(&project.id)));

        // Global true + per-project false.
        core.set_preferences(
            None,
            &BTreeMap::from([(PREF_ORBYN_COAUTHOR_ATTRIBUTION.into(), json!(true))]),
        )
        .unwrap();
        core.set_preferences(
            Some(&project.id),
            &BTreeMap::from([(PREF_ORBYN_COAUTHOR_ATTRIBUTION.into(), json!(false))]),
        )
        .unwrap();
        assert!(core.orbyn_coauthor_attribution_enabled(None));
        assert!(!core.orbyn_coauthor_attribution_enabled(Some(&project.id)));
    }
}
