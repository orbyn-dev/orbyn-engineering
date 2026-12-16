//! Latest service-attested skill-inventory change for the selected (Chief) thread. Metadata only:
//! stable `origin:name` identities and omitted counts; never a skill body, description or path.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// The selected thread's latest valid `skill.inventory` change. Identities are `origin:name`; each
/// list is capped at 20 and the leftover count is in the matching `*_omitted` field.
pub struct SessionSkillInventory {
    /// The change event's recorded time.
    pub at: String,
    /// Newly present skill identities (`origin:name`), oldest-recorded order, at most 20.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub added: Vec<String>,
    /// Removed skill identities (`origin:name`), at most 20.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub removed: Vec<String>,
    /// Changed skill identities (`origin:name`), at most 20.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub changed: Vec<String>,
    /// Added identities omitted by the producer or the 20-identity read cap.
    pub added_omitted: u32,
    /// Removed identities omitted by the producer or the 20-identity read cap.
    pub removed_omitted: u32,
    /// Changed identities omitted by the producer or the 20-identity read cap.
    pub changed_omitted: u32,
    /// Whether the inventory scan that produced this change was complete.
    pub inventory_complete: bool,
    /// Honest reading note; incomplete scans may report a missing skill as removed.
    pub note: String,
}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_change_round_trips_metadata_only() {
        let value = SessionSkillInventory {
            at: "2026-12-17T09:30:00Z".into(),
            added: vec!["library:new-skill".into()],
            removed: vec!["device:old-skill".into()],
            changed: vec!["library:orbyn-workflow".into()],
            added_omitted: 2,
            removed_omitted: 0,
            changed_omitted: 4,
            inventory_complete: false,
            note: "Latest recorded skill inventory change on this thread. Identities only; no skill body, description or path is included.".into(),
        };
        let json = serde_json::to_value(&value).unwrap();
        assert_eq!(json["added"][0], "library:new-skill");
        assert_eq!(json["removed"][0], "device:old-skill");
        assert_eq!(json["changed"][0], "library:orbyn-workflow");
        assert_eq!(json["added_omitted"], 2);
        assert_eq!(json["changed_omitted"], 4);
        assert_eq!(json["inventory_complete"], false);
        assert!(
            json["note"]
                .as_str()
                .is_some_and(|note| note.contains("Identities only"))
        );
        let back: SessionSkillInventory = serde_json::from_value(json).unwrap();
        assert_eq!(back, value);
    }
}
