//! Metadata-only context provenance attached to `context.injection` (`schema: 1`).

use serde::Serialize;
use serde_json::Value;

use crate::conversation::context::ContextProvenance;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct ContextInjectionProvenance {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) provenance: Option<ContextProvenance>,
}

/// Attach metadata-only provenance; leaves `context.injection` unchanged when `None`.
pub(crate) fn attach(event: &mut Value, provenance: Option<&ContextProvenance>) {
    let envelope = ContextInjectionProvenance {
        provenance: provenance.cloned(),
    };
    if let (Ok(Value::Object(map)), Some(target)) =
        (serde_json::to_value(&envelope), event.as_object_mut())
        && let Some(value) = map.get("provenance")
    {
        target.insert("provenance".to_owned(), value.clone());
    }
}
