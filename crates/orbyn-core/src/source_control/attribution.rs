//! Shared Orbyn co-author attribution constants, formatting, run-context guidance, and
//! preference lookup for git commits, pull requests, and issues.

pub use orbyn_scm::attribution::{
    BODY_ATTRIBUTION, COMMIT_TRAILER, PREF_ORBYN_COAUTHOR_ATTRIBUTION, append_body_attribution,
    append_commit_trailer, run_context_guidance,
};

use crate::app::Core;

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
