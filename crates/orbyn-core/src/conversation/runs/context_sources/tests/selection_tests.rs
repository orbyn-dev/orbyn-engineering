use std::collections::BTreeMap;

use orbyn_contracts::SkillSelectionBasis;

use super::*;

#[test]
fn the_selected_skills_source_carries_pin_time_bases_and_no_content() {
    let f = Fixture::new();
    let checkout = f.checkout();
    std::fs::write(checkout.join("AGENTS.md"), "root rule\n").unwrap();
    let pinned = |name: &str, origin: SkillOrigin, description: &str| PinnedSkill {
        name: name.into(),
        origin,
        path: format!("skills/{name}/SKILL.md"),
        folder: format!("skills/{name}"),
        category: Some("Engineering practice".into()),
        description: description.into(),
        description_digest: "d".repeat(64),
        body_digest: "b".repeat(64),
        body_bytes: 10,
        referenced_files: Vec::new(),
        readiness: crate::tools::skills_pin::SkillReadiness::default(),
    };
    let mut skills = BTreeMap::new();
    skills.insert(
        "how".into(),
        pinned("how", SkillOrigin::Library, "Trace behavior"),
    );
    skills.insert(
        "local-one".into(),
        pinned("local-one", SkillOrigin::Device, "Device local body text"),
    );
    let allowed = vec!["how".to_owned(), "local-one".to_owned()];
    let mut bases = BTreeMap::new();
    bases.insert("how".to_owned(), SkillSelectionBasis::ExplicitProfile);
    bases.insert("local-one".to_owned(), SkillSelectionBasis::DeviceApproved);
    let pin = RunSkills::new("run", &allowed, skills, "inventory-digest".into(), true)
        .with_selection_bases(bases);
    let explicit = vec!["how".to_owned()];
    let run = f.admit();
    let event = record_for_run(
        &f.store,
        &run,
        &Injection {
            worker: &f.thread_id,
            attempt: &run,
            task: Some("task-1"),
            engine: "codex",
            sender: "crew",
            checkout: &checkout,
            scope_hints: &[],
            brief: "worker brief body\n",
            context: "<orbyn_context>ctx</orbyn_context>",
            context_sent: true,
            injected: None,
            skills: Some(&pin),
            explicit_skills: Some(&explicit),
        },
    )
    .unwrap();
    let source = event["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["kind"] == "skills")
        .unwrap();
    assert_eq!(
        source["selected"],
        serde_json::json!([
            { "name": "how", "origin": "library", "selection_basis": "explicit_profile" },
            { "name": "local-one", "origin": "device", "selection_basis": "device_approved" },
        ])
    );
    assert_eq!(source["selected_count"], 2);
    assert!(source.get("selected_omitted").is_none());
    assert_eq!(source["required"], serde_json::json!(["how"]));
    assert_eq!(source["required_count"], 1);
    let text = event.to_string();
    for forbidden in [
        "Trace behavior",
        "Device local body text",
        "worker brief body",
    ] {
        assert!(!text.contains(forbidden), "leaked {forbidden}: {text}");
    }
}
