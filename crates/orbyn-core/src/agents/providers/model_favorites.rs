//! Per-account favourite model IDs: a service-owned preference keyed by connection id (base engine
//! or provider instance). Favourites are a UI convenience only: they grant nothing and never change
//! the model list, defaults or provider files. Custom and not-currently-listed IDs are kept as given
//! rather than checked against a live catalog, so a stale favourite is never silently dropped.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{EngineModels, ModelFavorites};
use serde_json::Value;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::Store;

/// Global preference: connection id -> ordered favourite model IDs.
pub(crate) const MODEL_FAVORITES: &str = "provider_model_favorites";
/// Most favourite IDs kept for one account.
pub(crate) const MAX_FAVORITES: usize = 100;
/// Most IDs one request may carry before deduplication.
const MAX_INPUT_IDS: usize = 1000;
/// Longest model ID kept.
pub(crate) const MAX_MODEL_ID_CHARS: usize = 200;

fn unreadable() -> CoreError {
    CoreError::Unreadable("The saved model favourites could not be read.".into())
}

fn decode_map(value: Value) -> Result<BTreeMap<String, Vec<String>>> {
    if value.is_null() {
        return Ok(BTreeMap::new());
    }
    let object = value.as_object().ok_or_else(unreadable)?;
    let mut out = BTreeMap::new();
    for (connection, ids) in object {
        let ids = ids
            .as_array()
            .ok_or_else(unreadable)?
            .iter()
            .map(|id| id.as_str().map(str::to_owned).ok_or_else(unreadable))
            .collect::<Result<Vec<String>>>()?;
        out.insert(connection.clone(), ids);
    }
    Ok(out)
}

/// Every account's saved favourite IDs, keyed by connection id.
pub(crate) fn read_favorites(store: &Store) -> Result<BTreeMap<String, Vec<String>>> {
    let value =
        crate::settings::preferences::stored_preference(store, MODEL_FAVORITES, None)?.clone();
    decode_map(value)
}

/// One account's saved favourite IDs in saved order; empty when none are saved.
pub(crate) fn favorites_for(store: &Store, connection: &str) -> Result<Vec<String>> {
    Ok(read_favorites(store)?
        .remove(connection)
        .unwrap_or_default())
}

/// Trims, rejects unusable IDs, dedupes in order and enforces the per-account cap. Any non-empty
/// string without control characters is accepted: custom and not-currently-listed IDs are allowed.
pub(crate) fn clean_favorites(input: &[String]) -> Result<Vec<String>> {
    if input.len() > MAX_INPUT_IDS {
        return Err(CoreError::Invalid(
            "Too many favourite model IDs were sent.".into(),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for raw in input {
        let id = raw.trim();
        if id.is_empty() {
            return Err(CoreError::Invalid(
                "A favourite model ID cannot be empty.".into(),
            ));
        }
        if id.chars().count() > MAX_MODEL_ID_CHARS {
            return Err(CoreError::Invalid(format!(
                "A favourite model ID can be at most {MAX_MODEL_ID_CHARS} characters."
            )));
        }
        if id.chars().any(char::is_control) {
            return Err(CoreError::Invalid(
                "A favourite model ID cannot contain control characters.".into(),
            ));
        }
        if seen.insert(id.to_owned()) {
            out.push(id.to_owned());
            if out.len() > MAX_FAVORITES {
                return Err(CoreError::Invalid(format!(
                    "Keep at most {MAX_FAVORITES} favourite models for one account."
                )));
            }
        }
    }
    Ok(out)
}

/// Validates and stores one account's favourites; an empty list clears that account. Other
/// accounts' entries (and unknown keys in the stored map) are preserved.
pub(crate) fn save_favorites(
    core: &Core,
    connection: &str,
    favorites: &[String],
) -> Result<Vec<String>> {
    let clean = clean_favorites(favorites)?;
    core.update_service_preference(MODEL_FAVORITES, |value| {
        let mut map = decode_map(value)?;
        if clean.is_empty() {
            map.remove(connection);
        } else {
            map.insert(connection.to_owned(), clean.clone());
        }
        if map.is_empty() {
            Ok(None)
        } else {
            Ok(Some(serde_json::to_value(map)?))
        }
    })?;
    Ok(clean)
}

/// Adds one account's saved favourites to a catalog readback. Reads only: never checks or edits
/// the model list, so custom and stale favourites ride along unchanged.
pub(crate) fn attach_favorites(
    store: &Store,
    connection: &str,
    models: &mut EngineModels,
) -> Result<()> {
    models.favorites = favorites_for(store, connection)?;
    Ok(())
}

impl Core {
    /// One account's saved favourite model IDs; empty means none saved. Does not read the
    /// provider's model list.
    pub fn engine_model_favorites(&self, id: &str) -> Result<ModelFavorites> {
        self.engines.driver(id)?;
        Ok(ModelFavorites {
            engine: id.to_owned(),
            favorites: favorites_for(&self.store, id)?,
        })
    }

    /// Replaces one account's ordered favourite IDs and returns the saved readback. `favorites`
    /// grants nothing and changes no model, default or provider file.
    pub fn set_engine_model_favorites(
        &self,
        id: &str,
        favorites: &[String],
    ) -> Result<ModelFavorites> {
        self.engines.driver(id)?;
        let saved = save_favorites(self, id, favorites)?;
        Ok(ModelFavorites {
            engine: id.to_owned(),
            favorites: saved,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::CoreConfig;
    use crate::testing::TempDir;
    use serde_json::json;

    fn core() -> (TempDir, Core) {
        let dir = TempDir::new();
        let core = Core::open(CoreConfig::new(
            dir.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap();
        (dir, core)
    }

    fn ids(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn ids_are_trimmed_deduped_and_bounded_without_catalog_membership() {
        let clean =
            clean_favorites(&ids(&[" custom-1 ", "gpt-6-astra", "custom-1", "stale-id"])).unwrap();
        assert_eq!(clean, ids(&["custom-1", "gpt-6-astra", "stale-id"]));
        assert!(clean_favorites(&[]).unwrap().is_empty());
        for (bad, expected) in [
            (ids(&["  "]), "A favourite model ID cannot be empty."),
            (
                ids(&["a\nb"]),
                "A favourite model ID cannot contain control characters.",
            ),
        ] {
            let error = clean_favorites(&bad).unwrap_err();
            assert_eq!(error.to_string(), expected);
        }
        let long = "x".repeat(MAX_MODEL_ID_CHARS + 1);
        assert!(
            clean_favorites(&[long])
                .unwrap_err()
                .to_string()
                .contains("at most 200")
        );
        let many: Vec<String> = (0..=MAX_FAVORITES).map(|n| format!("model-{n}")).collect();
        assert!(
            clean_favorites(&many)
                .unwrap_err()
                .to_string()
                .contains("at most 100")
        );
        let many_dupes: Vec<String> = (0..=MAX_FAVORITES).map(|_| "same".to_owned()).collect();
        assert_eq!(clean_favorites(&many_dupes).unwrap(), ids(&["same"]));
    }

    #[test]
    fn concurrent_favorites_keep_every_account() {
        let (_dir, core) = core();
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for index in 0..8 {
                let core = &core;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    save_favorites(core, &format!("account-{index}"), &ids(&["model"])).unwrap();
                });
            }
        });
        let saved = read_favorites(&core.store).unwrap();
        for index in 0..8 {
            assert_eq!(saved[&format!("account-{index}")], ids(&["model"]));
        }
    }

    #[test]
    fn favorites_are_per_account_keep_custom_and_stale_ids_and_clear_honestly() {
        let (_dir, core) = core();
        // Legacy global model preferences are unrelated and stay untouched.
        core.set_preferences(
            None,
            &BTreeMap::from([("favorite_models".into(), json!(["legacy-id"]))]),
        )
        .unwrap();
        assert_eq!(
            save_favorites(&core, "codex", &ids(&["gpt-6-astra", "custom-1"])).unwrap(),
            ids(&["gpt-6-astra", "custom-1"])
        );
        assert_eq!(
            save_favorites(&core, "codex-work", &ids(&["stale-id"])).unwrap(),
            ids(&["stale-id"])
        );
        assert_eq!(
            favorites_for(&core.store, "codex").unwrap(),
            ids(&["gpt-6-astra", "custom-1"])
        );
        assert_eq!(
            favorites_for(&core.store, "codex-work").unwrap(),
            ids(&["stale-id"])
        );
        assert!(
            favorites_for(&core.store, "other").unwrap().is_empty(),
            "honest empty"
        );

        let mut models = EngineModels {
            engine: "codex".into(),
            source: "engine".into(),
            models: Vec::new(),
            favorites: Vec::new(),
            error: None,
            checked_at: String::new(),
            fallback: false,
            options: Vec::new(),
            agents: Vec::new(),
            output_styles: Vec::new(),
            output_style: None,
            remembered: None,
        };
        attach_favorites(&core.store, "codex", &mut models).unwrap();
        assert_eq!(models.favorites, ids(&["gpt-6-astra", "custom-1"]));

        // Clearing one account leaves the other account and the legacy list alone.
        assert!(save_favorites(&core, "codex", &[]).unwrap().is_empty());
        assert!(favorites_for(&core.store, "codex").unwrap().is_empty());
        assert_eq!(
            favorites_for(&core.store, "codex-work").unwrap(),
            ids(&["stale-id"])
        );
        assert_eq!(
            crate::settings::preferences::stored_preference(&core.store, "favorite_models", None)
                .unwrap()
                .clone(),
            json!(["legacy-id"])
        );
        // Clearing the last account removes the stored map entirely, and reads honestly empty.
        save_favorites(&core, "codex-work", &[]).unwrap();
        assert!(read_favorites(&core.store).unwrap().is_empty());
        assert_eq!(
            crate::settings::preferences::stored_preference(&core.store, MODEL_FAVORITES, None)
                .unwrap(),
            json!({}),
            "the removed map resolves to the preference's empty object default"
        );
    }

    #[test]
    fn malformed_stored_favorites_are_reported_unreadable_rather_than_guessed() {
        let (_dir, core) = core();
        core.write_service_preference(MODEL_FAVORITES, None, Some(json!({"codex": "not-a-list"})))
            .unwrap();
        let error = favorites_for(&core.store, "codex").unwrap_err();
        assert_eq!(error.code(), "unreadable");
        assert_eq!(
            error.to_string(),
            "The saved model favourites could not be read."
        );
    }
}
