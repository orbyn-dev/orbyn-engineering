//! Stored provider selection defaults: Orbyn's own default selection per connection, kept as
//! a versioned [`SelectionRecord`]. It lives only in Orbyn's preferences and is never written
//! into a provider's own profile file.

use std::collections::BTreeMap;

use orbyn_contracts::SelectionRecord;

use crate::error::{CoreError, Result};
use crate::store::Store;

/// Global preference: connection id (engine id or provider instance id) -> selection record.
pub(crate) const ACCOUNT_DEFAULTS: &str = "provider_account_defaults";

fn decode_map(value: serde_json::Value, label: &str) -> Result<BTreeMap<String, SelectionRecord>> {
    if value.is_null() {
        return Ok(BTreeMap::new());
    }
    let object = value.as_object().ok_or_else(|| {
        CoreError::Unreadable(format!("The saved {label} could not be read."))
    })?;
    let mut out = BTreeMap::new();
    for (key, item) in object {
        let record: SelectionRecord = serde_json::from_value(item.clone()).map_err(|_| {
            CoreError::Unreadable(format!("The saved {label} could not be read."))
        })?;
        out.insert(key.clone(), record);
    }
    Ok(out)
}

/// Every connection's Orbyn-only default selection, keyed by connection id.
pub(crate) fn read_account_defaults(store: &Store) -> Result<BTreeMap<String, SelectionRecord>> {
    let value = crate::settings::preferences::stored_preference(store, ACCOUNT_DEFAULTS, None)?.clone();
    decode_map(value, "provider account defaults")
}

/// One connection's Orbyn-only default selection, when set.
pub(crate) fn account_default(store: &Store, connection: &str) -> Result<Option<SelectionRecord>> {
    Ok(read_account_defaults(store)?.remove(connection))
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
}
