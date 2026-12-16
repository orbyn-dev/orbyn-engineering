//! Reading the named provider connections stored in the `provider_instances` preference.
//! One owner for the stored shape so config ownership, connections and executable overrides
//! read the same list the engine manager launches.

use orbyn_contracts::ProviderInstance;

use crate::error::Result;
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
