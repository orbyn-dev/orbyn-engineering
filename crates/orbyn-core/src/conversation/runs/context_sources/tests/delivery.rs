use super::*;

use crate::project::instructions;

#[test]
fn injected_instruction_evidence_is_included_by_orbyn_and_budget_omissions_are_listed() {
    let f = Fixture::new();
    let checkout = f.checkout();
    std::fs::write(checkout.join("AGENTS.md"), "root rule\n").unwrap();
    std::fs::write(checkout.join("src/AGENTS.md"), "nested rule\n").unwrap();
    let hints = vec!["src/file.rs".to_owned()];
    let discovery = instructions::discover(&checkout, &hints);
    let full = instructions::render_injected(
        &checkout,
        &discovery,
        instructions::MAX_INJECTED_INSTRUCTION_BYTES,
    );
    let run = f.admit();
    let event = record_for_run(
        &f.store,
        &run,
        &Injection {
            worker: &f.thread_id,
            attempt: &run,
            task: None,
            engine: "codex",
            sender: "person",
            checkout: &checkout,
            scope_hints: &hints,
            brief: "brief",
            context: "<orbyn_context>ctx plus instructions</orbyn_context>",
            context_sent: true,
            skills: None,
            explicit_skills: None,
            injected: Some(&full),
        },
    )
    .unwrap();
    let sources = event["sources"].as_array().unwrap();
    for path in ["AGENTS.md", "src/AGENTS.md"] {
        let source = sources
            .iter()
            .find(|source| source["kind"] == "instruction" && source["path"] == path)
            .unwrap_or_else(|| panic!("instruction source {path}: {sources:?}"));
        assert_eq!(source["evidence"], "included_by_orbyn", "{path}");
        assert_eq!(source["included"], true, "{path}");
    }
    assert!(names(&event["instructions"]["omitted"]).is_empty());
    assert_eq!(
        names(&event["instructions"]["added"]),
        ["AGENTS.md", "src/AGENTS.md"]
    );
    assert_eq!(
        event["instructions"]["scope_hints"],
        serde_json::json!(["src/file.rs"]),
        "the exact hint list used for discovery is recorded"
    );
    assert!(!event.to_string().contains("root rule"));
    assert!(!event.to_string().contains("nested rule"));

    // A tight budget includes the root file and omits the nested one, listed for the
    // engine to read directly. It is available, not included, and not reported as added.
    let f2 = Fixture::new();
    let checkout2 = f2.checkout();
    std::fs::write(checkout2.join("AGENTS.md"), "root rule\n").unwrap();
    std::fs::write(checkout2.join("src/AGENTS.md"), "nested rule\n").unwrap();
    let discovery2 = instructions::discover(&checkout2, &hints);
    let full2 = instructions::render_injected(
        &checkout2,
        &discovery2,
        instructions::MAX_INJECTED_INSTRUCTION_BYTES,
    );
    let tight = instructions::render_injected(&checkout2, &discovery2, full2.bytes - 10);
    let run2 = f2.admit();
    let event2 = record_for_run(
        &f2.store,
        &run2,
        &Injection {
            worker: &f2.thread_id,
            attempt: &run2,
            task: None,
            engine: "codex",
            sender: "person",
            checkout: &checkout2,
            scope_hints: &hints,
            brief: "brief",
            context: "<orbyn_context>ctx plus instructions</orbyn_context>",
            context_sent: true,
            skills: None,
            explicit_skills: None,
            injected: Some(&tight),
        },
    )
    .unwrap();
    let sources2 = event2["sources"].as_array().unwrap();
    let nested = sources2
        .iter()
        .find(|source| source["kind"] == "instruction" && source["path"] == "src/AGENTS.md")
        .unwrap();
    assert_eq!(nested["evidence"], "available");
    assert_eq!(nested["included"], false);
    assert_eq!(nested["reason"], "budget");
    assert_eq!(names(&event2["instructions"]["omitted"]), ["src/AGENTS.md"]);
    assert_eq!(names(&event2["instructions"]["added"]), ["AGENTS.md"]);
}
