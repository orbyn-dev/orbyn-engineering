//! Stored provider selection defaults: Orbyn's own default selection per connection and per
//! project role, kept as versioned [`SelectionRecord`]s. They live only in Orbyn's preferences
//! and are never written into a provider's own profile file.

use std::collections::BTreeMap;

use orbyn_contracts::SelectionRecord;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::Store;

/// Global preference: connection id (engine id or provider instance id) -> selection record.
pub(crate) const ACCOUNT_DEFAULTS: &str = "provider_account_defaults";
/// Project preference: role slug -> selection record (the project-role layer).
pub(crate) const ROLE_DEFAULTS: &str = "provider_role_defaults";

fn decode_map(value: serde_json::Value, label: &str) -> Result<BTreeMap<String, SelectionRecord>> {
    if value.is_null() {
        return Ok(BTreeMap::new());
    }
    let object = value
        .as_object()
        .ok_or_else(|| CoreError::Unreadable(format!("The saved {label} could not be read.")))?;
    let mut out = BTreeMap::new();
    for (key, item) in object {
        let record: SelectionRecord = serde_json::from_value(item.clone())
            .map_err(|_| CoreError::Unreadable(format!("The saved {label} could not be read.")))?;
        out.insert(key.clone(), record);
    }
    Ok(out)
}

/// Every connection's Orbyn-only default selection, keyed by connection id.
pub(crate) fn read_account_defaults(store: &Store) -> Result<BTreeMap<String, SelectionRecord>> {
    let value =
        crate::settings::preferences::stored_preference(store, ACCOUNT_DEFAULTS, None)?.clone();
    decode_map(value, "provider account defaults")
}

/// One connection's Orbyn-only default selection, when set.
pub(crate) fn account_default(store: &Store, connection: &str) -> Result<Option<SelectionRecord>> {
    Ok(read_account_defaults(store)?.remove(connection))
}

/// A project's role default selections, keyed by role slug.
pub(crate) fn read_role_defaults(
    store: &Store,
    project_id: &str,
) -> Result<BTreeMap<String, SelectionRecord>> {
    let value =
        crate::settings::preferences::stored_preference(store, ROLE_DEFAULTS, Some(project_id))?
            .clone();
    decode_map(value, "project role defaults")
}

/// Saves one connection's Orbyn-only default selection. Owner-only: validates through the
/// behavior service before calling this, and writes only the service-owned preference.
pub(crate) fn save_account_default(
    core: &Core,
    connection: &str,
    record: &SelectionRecord,
) -> Result<()> {
    let mut map = read_account_defaults(&core.store)?;
    map.insert(connection.to_owned(), record.clone());
    let value = serde_json::to_value(&map)?;
    core.write_service_preference(ACCOUNT_DEFAULTS, None, Some(value))
}

/// Clears one connection's Orbyn-only default selection.
pub(crate) fn clear_account_default(core: &Core, connection: &str) -> Result<()> {
    let mut map = read_account_defaults(&core.store)?;
    map.remove(connection);
    let value = if map.is_empty() {
        None
    } else {
        Some(serde_json::to_value(&map)?)
    };
    core.write_service_preference(ACCOUNT_DEFAULTS, None, value)
}

/// Saves one project role's default selection and returns the project's role map.
pub(crate) fn save_role_default(
    core: &Core,
    project_id: &str,
    role: &str,
    record: &SelectionRecord,
) -> Result<BTreeMap<String, SelectionRecord>> {
    check_role_slug(role)?;
    let mut map = read_role_defaults(&core.store, project_id)?;
    map.insert(role.to_owned(), record.clone());
    let value = serde_json::to_value(&map)?;
    core.write_service_preference(ROLE_DEFAULTS, Some(project_id), Some(value))?;
    Ok(map)
}

/// Clears one project role default and returns the project's role map.
pub(crate) fn clear_role_default(
    core: &Core,
    project_id: &str,
    role: &str,
) -> Result<BTreeMap<String, SelectionRecord>> {
    check_role_slug(role)?;
    let mut map = read_role_defaults(&core.store, project_id)?;
    map.remove(role);
    let value = if map.is_empty() {
        None
    } else {
        Some(serde_json::to_value(&map)?)
    };
    core.write_service_preference(ROLE_DEFAULTS, Some(project_id), value)?;
    Ok(map)
}

/// Whether a role slug names a project role: lowercase letters, digits, `-` or `_`, starting
/// with a letter or digit, at most 32 characters.
pub(crate) fn valid_role_slug(role: &str) -> bool {
    let mut chars = role.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && role.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn check_role_slug(role: &str) -> Result<()> {
    if valid_role_slug(role) {
        Ok(())
    } else {
        Err(CoreError::Invalid(
            "A role is lowercase letters, digits, - or _, at most 32 characters.".into(),
        ))
    }
}

/// Whether a stored record names this provider or connection. Empty provider means the
/// connection's own provider. Used to keep one provider's record from applying to another.
pub(crate) fn provider_matches(record: &SelectionRecord, engine: &str, family: &str) -> bool {
    let provider = record.provider.trim();
    provider.is_empty() || provider == engine || provider == family
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_matches_its_own_provider_or_an_empty_provider() {
        let record = |provider: &str| SelectionRecord {
            version: 2,
            provider: provider.to_owned(),
            model: "m".into(),
            effort: None,
            options: Default::default(),
            identity: None,
            legacy_original: None,
        };
        assert!(provider_matches(&record(""), "work", "claude"));
        assert!(provider_matches(&record("work"), "work", "claude"));
        assert!(provider_matches(&record("claude"), "work", "claude"));
        assert!(!provider_matches(&record("codex"), "work", "claude"));
    }

    #[test]
    fn a_role_slug_is_bounded_lowercase() {
        for good in ["chief", "builder", "reviewer", "u2", "role-1", "a_b"] {
            assert!(valid_role_slug(good), "{good}");
        }
        for bad in ["", "Chief", "a b", "-x", "../x", "a/b", &"a".repeat(33)] {
            assert!(!valid_role_slug(bad), "{bad}");
        }
    }
}
