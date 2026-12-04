//! The project policy is separate from environment artifact/log retention.
use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::scoped_settings::SettingsSnapshot;

/// The age rules a Custom policy may carry; each is an integer from 0 through 3650 or null (Off).
const RULE_KEYS: [&str; 3] = [
    "settled_after_days",
    "merged_after_days",
    "unchanged_after_days",
];

/// What a project's worktrees are removed for, and how long after the thread settled. `settled` is
/// the age rule that needs no Git state; `merged` and `unchanged` read the worktree's own Git state.
/// Both new rules are Off unless a Custom policy sets them: they never fall back to the legacy
/// global age.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WorktreeRules {
    pub settled: Option<i64>,
    pub merged: Option<i64>,
    pub unchanged: Option<i64>,
}

impl WorktreeRules {
    pub(crate) fn any(self) -> bool {
        self.settled.is_some() || self.merged.is_some() || self.unchanged.is_some()
    }
}

fn invalid() -> CoreError {
    CoreError::Invalid("That is not a valid value for worktree_cleanup.".into())
}

pub(super) fn validate_patch(value: &Value) -> Result<()> {
    let object = value.as_object().ok_or_else(invalid)?;
    if let Some(mode) = object.get("mode")
        && !matches!(mode.as_str(), Some("off" | "custom"))
    {
        return Err(invalid());
    }
    if let Some(rules) = object.get("rules") {
        let rules = rules.as_object().ok_or_else(invalid)?;
        for key in RULE_KEYS {
            if let Some(days) = rules.get(key)
                && !days.is_null()
                && !days.as_u64().is_some_and(|days| days <= 3650)
            {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

pub(super) fn validate(value: &Value) -> Result<()> {
    validate_patch(value)?;
    match value.get("mode").and_then(Value::as_str) {
        Some("custom") if value.get("rules").is_none() => Err(invalid()),
        None if value.get("rules").is_some() => Err(invalid()),
        _ => Ok(()),
    }
}

pub(super) fn merge(current: &mut Map<String, Value>, patch: &Map<String, Value>) -> Result<()> {
    let mut patch = patch.clone();
    if let Some(rules) = patch.remove("rules") {
        let mut merged = current.get("rules").map_or_else(
            || Ok(Map::new()),
            |value| value.as_object().cloned().ok_or_else(invalid),
        )?;
        merged.extend(rules.as_object().ok_or_else(invalid)?.clone());
        current.insert("rules".into(), Value::Object(merged));
    }
    current.extend(patch);
    Ok(())
}

enum Policy {
    Inherit,
    Explicit(Option<i64>),
}

fn policy(value: &Value) -> Result<Policy> {
    validate(value)?;
    Ok(match value.get("mode").and_then(Value::as_str) {
        Some("off") => Policy::Explicit(None),
        Some("custom") => Policy::Explicit(
            value
                .pointer("/rules/settled_after_days")
                .and_then(Value::as_i64),
        ),
        _ => Policy::Inherit,
    })
}

/// The same snapshot-current precedence owns runtime cleanup and Custom capture.
fn effective_age(snapshot: &SettingsSnapshot, project: Option<&str>) -> Result<Option<i64>> {
    let environment: Value = snapshot
        .globals
        .get("pref:worktree_cleanup")
        .map(|value| serde_json::from_str(value))
        .transpose()?
        .unwrap_or_else(|| json!({}));
    let legacy: Value = snapshot
        .globals
        .get("pref:storage_cleanup")
        .map(|value| serde_json::from_str(value))
        .transpose()?
        .unwrap_or_else(|| json!({}));
    let inherited = match policy(&environment)? {
        Policy::Explicit(days) => days,
        Policy::Inherit => legacy
            .get("worktree_settled_after_days")
            .and_then(Value::as_i64)
            .filter(|days| (0..=3650).contains(days)),
    };
    let local = project
        .and_then(|id| snapshot.overrides.get(id))
        .and_then(|values| values.get("worktree_cleanup"));
    match local {
        Some(value) => match policy(&serde_json::from_str(value)?)? {
            Policy::Explicit(days) => Ok(days),
            Policy::Inherit => Ok(inherited),
        },
        None => Ok(inherited),
    }
}

/// One new rule's age under an explicit policy: `Some` when the policy is Off or Custom, `None` when it inherits.
fn explicit_days(value: &Value, key: &str) -> Result<Option<Option<i64>>> {
    validate(value)?;
    Ok(match value.get("mode").and_then(Value::as_str) {
        Some("off") => Some(None),
        Some("custom") => Some(
            value
                .pointer(&format!("/rules/{key}"))
                .and_then(Value::as_i64),
        ),
        _ => None,
    })
}

/// A rule that has no legacy fallback: the project's own policy, else the environment's, else Off.
fn effective_rule(
    snapshot: &SettingsSnapshot,
    project: Option<&str>,
    key: &str,
) -> Result<Option<i64>> {
    let environment: Value = snapshot
        .globals
        .get("pref:worktree_cleanup")
        .map(|value| serde_json::from_str(value))
        .transpose()?
        .unwrap_or_else(|| json!({}));
    let inherited = explicit_days(&environment, key)?.flatten();
    let local = project
        .and_then(|id| snapshot.overrides.get(id))
        .and_then(|values| values.get("worktree_cleanup"));
    match local {
        Some(value) => Ok(explicit_days(&serde_json::from_str(value)?, key)?.unwrap_or(inherited)),
        None => Ok(inherited),
    }
}

fn effective_rules(snapshot: &SettingsSnapshot, project: Option<&str>) -> Result<WorktreeRules> {
    Ok(WorktreeRules {
        settled: effective_age(snapshot, project)?,
        merged: effective_rule(snapshot, project, "merged_after_days")?,
        unchanged: effective_rule(snapshot, project, "unchanged_after_days")?,
    })
}

pub(super) fn scoped_merge(
    snapshot: &SettingsSnapshot,
    project: Option<&str>,
    current: &mut Map<String, Value>,
    patch: &Map<String, Value>,
) -> Result<()> {
    let mut patch = patch.clone();
    if patch.get("mode").and_then(Value::as_str) == Some("custom") {
        let rules = patch.entry("rules").or_insert_with(|| json!({}));
        let rules = rules.as_object_mut().ok_or_else(invalid)?;
        // Selecting Custom captures this member's effective rule, not an inactive
        // Off rule or another member's first displayed value. Explicit edits win.
        if !rules.contains_key("settled_after_days") {
            rules.insert(
                "settled_after_days".into(),
                json!(effective_age(snapshot, project)?),
            );
        }
    }
    merge(current, &patch)
}

impl Core {
    pub(super) fn cleanup_policy_write<'a>(
        &self,
        keys: impl IntoIterator<Item = &'a str>,
        environment: bool,
    ) -> Result<Option<tokio::sync::RwLockReadGuard<'_, ()>>> {
        if keys
            .into_iter()
            .any(|key| key == "worktree_cleanup" || environment && key == "storage_cleanup")
        {
            return self
                .cleanup_policy_gate
                .try_read()
                .map(Some)
                .map_err(|_| CoreError::SettingsConflict);
        }
        Ok(None)
    }

    /// Resolve every policy before any cleanup effects. Legacy project artifact
    /// objects are deliberately not read, even when their JSON is corrupt.
    pub(crate) fn worktree_retention(&self) -> Result<BTreeMap<String, WorktreeRules>> {
        let snapshot = self.store.settings_snapshot()?;
        // Validate environment policy even before any project is registered.
        effective_rules(&snapshot, None)?;
        snapshot
            .projects
            .iter()
            .map(|project| {
                Ok((
                    project.id.clone(),
                    effective_rules(&snapshot, Some(&project.id))?,
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::CoreConfig;
    use crate::testing::TempDir;

    #[tokio::test]
    async fn cleanup_admission_fences_policy_writers_and_release_allows_current_writer() {
        let dir = TempDir::new();
        let core = Core::open(CoreConfig::new(
            dir.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap();
        let values = BTreeMap::from([("worktree_cleanup".into(), json!({"mode":"off"}))]);
        let guard = core.cleanup_policy_gate.write().await;
        assert!(matches!(
            core.set_preferences(None, &values),
            Err(CoreError::SettingsConflict)
        ));
        assert!(
            core.store
                .setting("pref:worktree_cleanup")
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            core.cleanup_policy_write(["storage_cleanup"], true),
            Err(CoreError::SettingsConflict)
        ));
        assert!(
            core.cleanup_policy_write(["storage_cleanup"], false)
                .unwrap()
                .is_none()
        );
        drop(guard);
        core.set_preferences(None, &values).unwrap();
        assert_eq!(
            core.preference("worktree_cleanup", None).unwrap(),
            json!({"mode":"off"})
        );
    }

    #[tokio::test]
    async fn corrupt_persisted_policy_prevents_even_environment_cleanup_effects() {
        let dir = TempDir::new();
        let core = Core::open(CoreConfig::new(
            dir.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap();
        let logs = core.config.data_dir.join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        let file = logs.join("keep.log");
        std::fs::write(&file, "keep").unwrap();
        core.store
            .set_setting("pref:storage_cleanup", r#"{"logs_after_days":0}"#)
            .unwrap();
        core.store
            .set_setting("pref:worktree_cleanup", r#"{"mode":"corrupt"}"#)
            .unwrap();
        assert!(core.storage_cleanup(false, None).await.is_err());
        assert!(file.exists());
        assert!(core.cleanup_report().unwrap().is_none());
    }

    #[test]
    fn corrupt_known_policy_fails_closed_and_forward_fields_survive_nested_patch() {
        for value in [
            json!({"mode":"future"}),
            json!({"rules":{}}),
            json!({"mode":"custom","rules":null}),
            json!({"mode":"custom","rules":{"settled_after_days":"0"}}),
        ] {
            assert!(policy(&value).is_err());
        }
        let mut current = json!({"mode":"custom","future":7,"rules":{"future_rule":8}})
            .as_object()
            .unwrap()
            .clone();
        merge(
            &mut current,
            json!({"rules":{"settled_after_days":0}})
                .as_object()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            Value::Object(current),
            json!({"mode":"custom","future":7,"rules":{"future_rule":8,"settled_after_days":0}})
        );
    }
}
