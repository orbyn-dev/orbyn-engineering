//! Reading the named provider connections stored in the `provider_instances` preference.
//! One owner for the stored shape so config ownership, connections and executable overrides
//! read the same list the engine manager launches.

use std::collections::BTreeMap;

use orbyn_contracts::{
    PreferenceEdit, ProjectScopesQuery, ProviderInstance, ScopedPreferencesChange,
    ScopedPreferencesQuery,
};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::Store;

/// The saved named connections. A value that no longer parses is an error, never an empty list.
pub(crate) fn list(store: &Store) -> Result<Vec<ProviderInstance>> {
    let value = crate::settings::preferences::stored_preference(
        store,
        crate::agents::engines::instances::PREFERENCE,
        None,
    )?;
    crate::agents::engines::instances::parse(&value)
}

/// The endpoint a named connection declares: Claude's `base_url`, every other provider's
/// `server_url`. Empty means the provider's own default endpoint.
pub(crate) fn declared_endpoint(instance: &ProviderInstance) -> Option<String> {
    let raw = if instance.driver == "claude" {
        instance.base_url.as_deref()
    } else {
        instance.server_url.as_deref()
    };
    raw.map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_owned)
}

/// The declared external server URL for a run's engine: an OpenCode connection's
/// `server_url`; the base OpenCode engine has none (it runs its own local server).
pub(crate) fn run_server_url(store: &Store, engine_id: &str) -> Result<Option<String>> {
    list(store)?
        .into_iter()
        .find(|instance| instance.id == engine_id && instance.driver == "opencode")
        .and_then(|instance| instance.server_url)
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty())
        // A stored value may predate validation; never hand a credential-bearing or
        // otherwise malformed URL to a driver or the engine host.
        .map(|url| {
            if crate::agents::engines::instances::valid_server_url(&url) {
                Ok(url)
            } else {
                Err(CoreError::Invalid(
                    "The OpenCode connection's server URL is not a valid http:// or https:// URL without embedded credentials. Fix or clear it on the connection."
                        .into(),
                ))
            }
        })
        .transpose()
}

/// Refuses a server-URL OpenCode connection for a confined run (a Crew worker) before
/// admission: an external server cannot carry Orbyn's confinement prefix, and failing here
/// gives a plain provider-level explanation instead of a generic host error.
pub(crate) fn refuse_confined_server_url(
    server_url: Option<&str>,
    confined: bool,
) -> Result<()> {
    if confined && server_url.is_some() {
        return Err(CoreError::Unsupported(
            "This OpenCode connection uses a server URL, and an external OpenCode server cannot run as a confined Crew worker. Use a local OpenCode connection or the base OpenCode engine for Crew workers, or clear the server URL on this connection."
                .into(),
        ));
    }
    Ok(())
}

/// The saved connection list with the revision and membership version a write must present.
pub(crate) struct InstancesRow {
    pub revision: String,
    pub membership_version: String,
    pub instances: Vec<ProviderInstance>,
}

fn row_query() -> ScopedPreferencesQuery {
    ScopedPreferencesQuery {
        scope: ProjectScopesQuery::default(),
        keys: vec![crate::agents::engines::instances::PREFERENCE.to_owned()],
    }
}

fn row_of(
    answered: &orbyn_contracts::ScopedPreferencesResult,
) -> Result<&orbyn_contracts::ScopedPreferenceRow> {
    answered
        .rows
        .iter()
        .find(|row| row.key == crate::agents::engines::instances::PREFERENCE)
        .ok_or_else(|| {
            CoreError::Unreadable("The saved provider connections could not be read.".into())
        })
}

/// Reads the connection list with its compare-and-set revision.
pub(crate) async fn read_row(core: &Core) -> Result<InstancesRow> {
    match core.scoped_preferences(&row_query()).await {
        Ok(answered) => {
            let row = row_of(&answered)?;
            let instances = crate::agents::engines::instances::parse(&row.value)?;
            Ok(InstancesRow {
                revision: row.revision.clone(),
                membership_version: answered.catalog.version,
                instances,
            })
        }
        // A service whose workspace is not set up yet can still hold provider connections;
        // the scoped settings API needs a workspace root, so no-workspace uses the direct
        // preference with its own content revision.
        Err(CoreError::WorkspaceRequired) => fallback_row(core),
        Err(error) => Err(error),
    }
}

fn fallback_revision(value: &serde_json::Value) -> String {
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    format!("instances:{}", crate::util::sha256_hex(&bytes))
}

fn fallback_row(core: &Core) -> Result<InstancesRow> {
    let value = crate::settings::preferences::stored_preference(
        &core.store,
        crate::agents::engines::instances::PREFERENCE,
        None,
    )?
    .clone();
    let instances = crate::agents::engines::instances::parse(&value)?;
    Ok(InstancesRow {
        revision: fallback_revision(&value),
        membership_version: String::new(),
        instances,
    })
}

/// Writes the whole connection list under the expected revision, then refreshes engine caches.
pub(crate) async fn write_row(
    core: &Core,
    expected_revision: &str,
    membership_version: &str,
    instances: &[ProviderInstance],
) -> Result<String> {
    let value = serde_json::to_value(instances)?;
    let mut edits = BTreeMap::new();
    edits.insert(
        crate::agents::engines::instances::PREFERENCE.to_owned(),
        PreferenceEdit::Set {
            value: value.clone(),
        },
    );
    let mut if_match = BTreeMap::new();
    if_match.insert(
        crate::agents::engines::instances::PREFERENCE.to_owned(),
        expected_revision.to_owned(),
    );
    let change = ScopedPreferencesChange {
        scope: ProjectScopesQuery::default(),
        membership_version: membership_version.to_owned(),
        if_match,
        edits,
    };
    match core.change_scoped_preferences(&change).await {
        Ok(answered) => {
            core.engines.instances_changed().await;
            Ok(row_of(&answered)?.revision.clone())
        }
        Err(CoreError::WorkspaceRequired) => {
            let current = fallback_row(core)?;
            if current.revision != expected_revision {
                return Err(CoreError::SettingsConflict);
            }
            let mut values = BTreeMap::new();
            values.insert(
                crate::agents::engines::instances::PREFERENCE.to_owned(),
                value.clone(),
            );
            core.set_preferences(None, &values)?;
            core.engines.instances_changed().await;
            let value = crate::settings::preferences::stored_preference(
                &core.store,
                crate::agents::engines::instances::PREFERENCE,
                None,
            )?
            .clone();
            Ok(fallback_revision(&value))
        }
        Err(error) => Err(error),
    }
}
