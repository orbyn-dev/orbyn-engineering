//! Serde field helpers shared across the wire types.

use serde::{Deserialize, Deserializer};

/// A field that must be present but may be null (`"route": null`). Serde would read a
/// missing `Option` as `None`; this keeps a missing field an error.
pub(crate) fn required<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

/// The default for a flag whose absent form is on.
pub(crate) fn default_true() -> bool {
    true
}
