//! Metadata-only context provenance attached to `context.injection` (`schema: 1`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use serde_json::Value;

use crate::conversation::context::ContextProvenance;

fn lock() -> std::sync::MutexGuard<'static, HashMap<String, ContextProvenance>> {
    static PENDING: OnceLock<Mutex<HashMap<String, ContextProvenance>>> = OnceLock::new();
    PENDING
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[must_use]
pub(crate) struct ProvenanceGuard(String);
impl Drop for ProvenanceGuard {
    fn drop(&mut self) {
        let _ = take(&self.0);
    }
}

pub(crate) fn stash(run_id: &str, provenance: ContextProvenance) -> ProvenanceGuard {
    lock().insert(run_id.to_owned(), provenance);
    ProvenanceGuard(run_id.to_owned())
}

pub(crate) fn take(run_id: &str) -> Option<ContextProvenance> {
    lock().remove(run_id)
}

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

#[cfg(test)]
mod tests {
    use super::{ContextProvenance, stash, take};

    #[test]
    fn guard_drop_cleans_up_and_concurrent_runs_stay_isolated() {
        let mk = |n| ContextProvenance {
            total_bytes: n,
            budget_bytes: n * 10,
            contributors: vec![],
        };
        let (pa, pb) = (mk(11), mk(22));
        {
            let _dropped = stash("prov-drop-test", pa.clone());
        }
        assert!(take("prov-drop-test").is_none());
        let _ga = stash("prov-iso-a", pa.clone());
        let _gb = stash("prov-iso-b", pb.clone());
        assert_eq!(take("prov-iso-a"), Some(pa));
        assert_eq!(take("prov-iso-b"), Some(pb));
        assert!(take("prov-iso-a").is_none());
    }
}
