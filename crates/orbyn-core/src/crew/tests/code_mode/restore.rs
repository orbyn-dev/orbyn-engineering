//! K9-a Code Mode allowlist: worker scripts may call the two recorded-context tools; the inner
//! calls go through the Crew handler, a lead script cannot call them, and the selection applies once.

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use super::core::run_text;
use crate::crew::tests::review::support::lead_binding;
use crate::crew::workers::allowed;
use crate::tools::mcp::McpBinding;
use crate::tools::mcp::code::{SEARCH_TOOL, fake::Fake, is_inner_tool};

/// K9-a Code Mode allowlist: a worker script may call its own `crew_context_candidates` and
/// `crew_restore_context`; the inner call goes through the Crew tool handler (worker actor,
/// own-thread, trusted project, caps) and applies once. A lead script cannot call them by name.
#[tokio::test]
async fn a_worker_can_read_and_restore_recorded_facts_through_code_mode() {
    use crate::crew::tests::context_restore::{
        compaction, fixture, message, record_approval, record_evidence,
    };
    use crate::crew::{CONTEXT_CANDIDATES_TOOL, RESTORE_CONTEXT_TOOL};
    use crate::governance::approvals::RunScope;
    use orbyn_contracts::CheckOutcome;

    let f = fixture().await;
    let w = &f.w;
    let worker = f.worker.clone();
    let lead = lead_binding(w);
    let active = w
        .core
        .store
        .thread(&worker)
        .unwrap()
        .active_run
        .expect("the fixture worker has an open run");
    let binding = McpBinding {
        scope: RunScope {
            thread_id: worker.clone(),
            run_id: active.id.clone(),
            ..lead.scope.clone()
        },
        ..lead.clone()
    };
    message(w, &worker, "user", "u1", "Restore keyboard facts.");
    let approval = record_approval(w, &worker, "Run keyboard fixture");
    w.core
        .store
        .decide_approval(&approval.id, true, false, "person")
        .unwrap();
    record_evidence(
        w,
        &worker,
        "keyboard",
        "npm test -- keyboard",
        CheckOutcome::Pass,
        "Keyboard tests passed.",
    );
    compaction(w, &worker, None);
    w.core
        .code_runs
        .set_executor(Arc::new(Fake), Duration::from_secs(10));

    assert!(allowed(CONTEXT_CANDIDATES_TOOL));
    assert!(allowed(RESTORE_CONTEXT_TOOL));
    assert!(is_inner_tool(CONTEXT_CANDIDATES_TOOL));
    assert!(is_inner_tool(RESTORE_CONTEXT_TOOL));
    let (found, failed) = w
        .core
        .code_tool_text(
            &binding,
            SEARCH_TOOL,
            &json!({ "query": "recorded", "detail": "name", "limit": 50 }),
        )
        .await;
    assert!(!failed, "{found}");
    assert!(found.contains(CONTEXT_CANDIDATES_TOOL), "{found}");
    assert!(found.contains(RESTORE_CONTEXT_TOOL), "{found}");

    // The worker's script reads candidates through the inner call, then selects approval +
    // verification facts by exact id and digest.
    let list_reply = run_text(
        w,
        &binding,
        json!({ "code": "call crew_context_candidates" }),
    )
    .await;
    assert_eq!(list_reply["status"], "completed", "{list_reply}");
    let listed = &list_reply["result"][0];
    let candidates = listed["candidates"].as_array().expect("candidates");
    let approval = candidates
        .iter()
        .find(|candidate| candidate["kind"] == "approval")
        .expect("approval candidate");
    let verification = candidates
        .iter()
        .find(|candidate| candidate["kind"] == "verification")
        .expect("verification candidate");
    let args = json!({
        "selection_id": "code-mode-sel",
        "items": [
            { "id": approval["id"], "source_digest": approval["source_digest"] },
            { "id": verification["id"], "source_digest": verification["source_digest"] },
        ],
    });
    let script = format!(
        "call crew_restore_context {}",
        serde_json::to_string(&args).unwrap()
    );
    let selected_reply = run_text(w, &binding, json!({ "code": script })).await;
    assert_eq!(selected_reply["status"], "completed", "{selected_reply}");
    let selected = &selected_reply["result"][0];
    assert_eq!(selected["state"], "requested", "{selected_reply}");
    assert_eq!(selected["actor"], "worker", "{selected_reply}");
    assert_eq!(
        selected["selection_id"], "code-mode-sel",
        "{selected_reply}"
    );

    // One-shot apply: the next non-bare run gets both facts once; the next gets none.
    let thread = w.core.store.thread(&worker).unwrap();
    let context = w
        .core
        .crew_turn_context(&thread, "Continue.", &[])
        .expect("restored recorded facts");
    assert!(context.contains("<restored-item kind=\"approval\""));
    assert!(context.contains("<restored-item kind=\"verification\""));
    let second = w
        .core
        .crew_turn_context(&thread, "Continue again.", &[])
        .unwrap_or_default();
    assert!(!second.contains("crew_restored_context"));

    // The lead's script cannot call the worker tools by name, and search never advertises them.
    let lead_code = "try crew_context_candidates\ntry crew_restore_context {\"items\":[]}";
    let lead_reply = run_text(w, &lead, json!({ "code": lead_code })).await;
    assert_eq!(lead_reply["status"], "completed", "{lead_reply}");
    let results = lead_reply["result"].as_array().unwrap();
    assert_eq!(results[0]["code"], "denied", "{lead_reply}");
    assert_eq!(results[1]["code"], "denied", "{lead_reply}");
    let (lead_found, _) = w
        .core
        .code_tool_text(
            &lead,
            SEARCH_TOOL,
            &json!({ "query": "recorded", "detail": "name", "limit": 50 }),
        )
        .await;
    assert!(
        !lead_found.contains(CONTEXT_CANDIDATES_TOOL),
        "{lead_found}"
    );
    assert!(!lead_found.contains(RESTORE_CONTEXT_TOOL), "{lead_found}");
}
