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
    let answered = core.scoped_preferences(&row_query()).await?;
    let row = row_of(&answered)?;
    let instances = crate::agents::engines::instances::parse(&row.value)?;
    Ok(InstancesRow {
        revision: row.revision.clone(),
        membership_version: answered.catalog.version,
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
    let mut edits = BTreeMap::new();
    edits.insert(
        crate::agents::engines::instances::PREFERENCE.to_owned(),
        PreferenceEdit::Set {
            value: serde_json::to_value(instances)?,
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
    let answered = core.change_scoped_preferences(&change).await?;
    core.engines.instances_changed().await;
    Ok(row_of(&answered)?.revision.clone())
}
