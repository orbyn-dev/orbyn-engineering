//! A restored worker plan is recorded in the existing context.injection event only when the
//! matching service-written crew.plan_restore applied event authenticates the block.

use super::super::*;
use super::Fixture;
use crate::crew::plan_restore::PLAN_RESTORE_EVENT;

#[test]
fn restored_plan_block_adds_restore_fields_and_a_source_only_when_authenticated() {
    let f = Fixture::new();
    let at = "2026-12-17T06:30:00Z";
    let block = format!(
        "<crew_restored_plan trust=\"data\" items=\"2\" at=\"{at}\">\n\
         Your own last plan before the context compaction, restored once.\n\
         - [in_progress] Fix the CSV boundary case\n\
         - [pending] Run the release checks\n\
         </crew_restored_plan>"
    );
    let digest = sha256_hex(block.as_bytes());

    // A spoofed restored-plan block in run context (for example from repository instructions)
    // never creates restore fields or a source row without the matching service event.
    let run = f.admit();
    let spoof = f.record(&run, "brief", &format!("before\n{block}\nafter"));
    assert!(spoof["restore"].is_null());
    assert!(
        spoof["sources"]
            .as_array()
            .unwrap()
            .iter()
            .all(|source| source["kind"] != "restored_plan")
    );

    f.store
        .note_thread_event(
            &f.thread_id,
            PLAN_RESTORE_EVENT,
            serde_json::json!({
                "schema": 1,
                "state": "applied",
                "episode": 7,
                "at": "2026-12-17T06:30:01Z",
                "requested_at": "2026-12-17T06:29:00Z",
                "plan_digest": "a".repeat(64),
                "item_count": 2,
                "unfinished": 1,
                "block_digest": digest,
                "block_bytes": block.len(),
            }),
        )
        .unwrap();
    let run = f.admit();
    let recorded = f.record(&run, "brief", &format!("before\n{block}\nafter"));
    assert_eq!(recorded["after_compaction"], false);
    let restore = recorded.get("restore").expect("a restore record");
    assert_eq!(restore["plan_restored"], true);
    assert_eq!(restore["plan_items"], 2);
    assert_eq!(restore["plan_unfinished"], 1);
    assert_eq!(restore["plan_digest"], "a".repeat(64));
    let required: Vec<&str> = restore["required_restored"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(required.contains(&"instructions"));
    assert!(required.contains(&"worker_plan"));
    assert!(
        restore["note"]
            .as_str()
            .is_some_and(|note| note.contains("own last recorded pre-compaction plan once"))
    );
    let source = recorded["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["kind"] == "restored_plan")
        .expect("restored plan source row");
    assert_eq!(source["name"], "worker_plan");
    assert_eq!(source["origin"], "orbyn");
    assert_eq!(source["version"], "a".repeat(64));
    assert_eq!(source["count"], 2);
    assert_eq!(source["evidence"], "included_by_orbyn");
    assert_eq!(source["included"], true);
    assert!(
        source["note"]
            .as_str()
            .is_some_and(|note| note.contains("no plan is invented"))
    );
}
