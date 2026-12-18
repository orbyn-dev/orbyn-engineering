use std::collections::BTreeMap;

use serde_json::Value;

use super::*;
use crate::conversation::checkpoints::checkpoint_ref;

mod context_restore_tests;
mod delivery;
mod monitoring_tests;
mod restore_tests;
mod selection_tests;
use crate::store::{Admission, NewProject, NewThread, Store};
use crate::testing::TempDir;
use crate::tools::skills_index::SkillOrigin;
use crate::tools::skills_pin::{PinnedSkill, RunSkills};

struct Fixture {
    store: Store,
    thread_id: String,
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new();
        let checkout = dir.path().join("checkout");
        std::fs::create_dir_all(checkout.join("src")).unwrap();
        let store = Store::open(&dir.path().join("db"), "e").unwrap();
        let project = store
            .add_project(NewProject {
                path: checkout.to_str().unwrap(),
                name: "P",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        store.trust_project(&project.id, "test").unwrap();
        let thread = store
            .create_thread(NewThread {
                project_id: project.id,
                title: "T".into(),
                engine: "codex".into(),
                model: None,
                cwd: checkout.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        Self {
            store,
            thread_id: thread.id,
            dir,
        }
    }

    fn checkout(&self) -> std::path::PathBuf {
        self.dir.path().join("checkout")
    }

    fn admit(&self) -> String {
        // Each injection attempt needs the thread free: close any earlier active run
        // from this test (the event log and durable state are what the test exercises).
        for run in self
            .store
            .active_runs()
            .unwrap_or_default()
            .into_iter()
            .filter(|run| run.thread_id == self.thread_id)
        {
            let _ = self
                .store
                .finish_run(&run.id, orbyn_contracts::RunState::Completed, None);
        }
        self.store
            .admit_run(Admission {
                thread_id: &self.thread_id,
                prompt: "go",
                actor: "person",
            })
            .unwrap()
            .id
    }

    fn record(&self, run_id: &str, brief: &str, context: &str) -> Value {
        let checkout = self.checkout();
        let hints = vec!["src/file.rs".to_owned()];
        record_for_run(
            &self.store,
            run_id,
            &Injection {
                worker: &self.thread_id,
                attempt: run_id,
                task: None,
                engine: "codex",
                sender: "person",
                checkout: &checkout,
                scope_hints: &hints,
                brief,
                context,
                context_sent: true,
                injected: None,
                skills: None,
                explicit_skills: None,
            },
        )
        .unwrap()
    }
}

fn names(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn first_record_lists_sources_and_evidence_levels_without_any_content() {
    let f = Fixture::new();
    let checkout = f.checkout();
    std::fs::write(checkout.join("AGENTS.md"), "root rule body\n").unwrap();
    std::fs::write(checkout.join("src/AGENTS.md"), "nested rule body\n").unwrap();
    let brief = "Implement the thing. TOKEN=ghp_0123456789abcdefghijklmnopqrstuvwxyz";
    let context = "<orbyn_context>private context body</orbyn_context>";
    let run = f.admit();
    let event = f.record(&run, brief, context);

    assert_eq!(event["worker"], f.thread_id);
    assert_eq!(event["attempt"], run);
    assert_eq!(event["schema"], 1);
    assert_eq!(event["provider_confirmation"], "unknown");
    assert_eq!(event["after_compaction"], false);
    assert_eq!(
        event["checkpoint"],
        checkpoint_ref(&f.thread_id, &run, None, "start")
    );
    assert_eq!(
        names(&event["instructions"]["added"]),
        ["AGENTS.md", "src/AGENTS.md"]
    );
    assert!(names(&event["instructions"]["changed"]).is_empty());
    assert!(names(&event["instructions"]["removed"]).is_empty());
    assert_eq!(event["instructions"]["complete"], true);

    let sources = event["sources"].as_array().unwrap();
    for source in sources {
        let level = source["evidence"].as_str().unwrap();
        assert!(
            EvidenceLevel::parse(level).is_some(),
            "evidence must be one of the declared levels, got {level}"
        );
    }
    let instruction = |path: &str| {
        sources
            .iter()
            .find(|source| source["kind"] == "instruction" && source["path"] == path)
            .unwrap_or_else(|| panic!("instruction source {path}: {sources:?}"))
    };
    let root = instruction("AGENTS.md");
    assert_eq!(root["origin"], "checkout");
    assert_eq!(root["evidence"], "available");
    assert_eq!(root["version"], sha256_hex(b"root rule body\n"));
    assert_eq!(root["bytes"], "root rule body\n".len());
    let nested = instruction("src/AGENTS.md");
    assert_eq!(nested["scope"], "src");
    assert_eq!(nested["evidence"], "available");

    let context_source = sources
        .iter()
        .find(|source| source["kind"] == "context")
        .unwrap();
    assert_eq!(context_source["evidence"], "included_by_orbyn");
    assert_eq!(context_source["version"], sha256_hex(context.as_bytes()));
    assert_eq!(context_source["bytes"], context.len());
    let brief_source = sources
        .iter()
        .find(|source| source["kind"] == "brief")
        .unwrap();
    assert_eq!(brief_source["evidence"], "included_by_orbyn");
    assert_eq!(brief_source["origin"], "person");
    assert_eq!(brief_source["version"], sha256_hex(brief.as_bytes()));
    let provider = sources
        .iter()
        .find(|source| source["kind"] == "provider")
        .unwrap();
    assert_eq!(provider["evidence"], "unknown");
    assert_eq!(provider["origin"], "codex");
    // No level may claim provider confirmation on this path.
    assert!(!event.to_string().contains("confirmed_by_provider"));

    // Never store bodies, prompts or credentials in the record.
    let text = event.to_string();
    for secret in [
        "root rule body",
        "nested rule body",
        "private context body",
        "Implement the thing",
        "ghp_0123456789",
    ] {
        assert!(!text.contains(secret), "record leaked {secret}: {text}");
    }
}

#[test]
fn same_size_nested_edit_and_removal_show_only_current_instructions() {
    let f = Fixture::new();
    let checkout = f.checkout();
    std::fs::write(checkout.join("AGENTS.md"), "root rule\n").unwrap();
    std::fs::write(checkout.join("src/AGENTS.md"), "one body\n").unwrap();
    let first = f.record(&f.admit(), "brief", "context");
    let first_digest = first["instructions"]["state"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["path"] == "src/AGENTS.md")
        .unwrap()["version"]
        .as_str()
        .unwrap()
        .to_owned();
    let second_run = f.admit();
    // Same byte length, different content.
    std::fs::write(checkout.join("src/AGENTS.md"), "two body\n").unwrap();
    let second = f.record(&second_run, "brief", "context");
    assert_eq!(names(&second["instructions"]["changed"]), ["src/AGENTS.md"]);
    assert!(names(&second["instructions"]["added"]).is_empty());
    assert!(names(&second["instructions"]["removed"]).is_empty());
    let state = second["instructions"]["state"].as_array().unwrap();
    let nested = state
        .iter()
        .find(|entry| entry["path"] == "src/AGENTS.md")
        .unwrap();
    let second_digest = nested["version"].as_str().unwrap();
    assert_ne!(first_digest, second_digest);
    assert_eq!(second_digest, sha256_hex(b"two body\n").as_str());
    let root_source = second["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["kind"] == "instruction" && source["path"] == "AGENTS.md")
        .unwrap();
    assert_eq!(root_source["unchanged"], true);
    let nested_source = second["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["kind"] == "instruction" && source["path"] == "src/AGENTS.md")
        .unwrap();
    assert_eq!(nested_source["unchanged"], false);
    assert!(!second.to_string().contains("two body"));

    // Removing the nested file shows only the current instructions.
    let third_run = f.admit();
    std::fs::remove_file(checkout.join("src/AGENTS.md")).unwrap();
    let third = f.record(&third_run, "brief", "context");
    assert_eq!(names(&third["instructions"]["removed"]), ["src/AGENTS.md"]);
    assert_eq!(
        third["instructions"]["state"].as_array().unwrap().len(),
        1,
        "only the root instruction remains in the current state: {}",
        third["instructions"]["state"]
    );
}

#[test]
fn a_failed_read_is_omitted_never_delivered_and_a_partial_scan_is_not_a_removal() {
    let f = Fixture::new();
    let checkout = f.checkout();
    std::fs::write(checkout.join("AGENTS.md"), "root rule\n").unwrap();
    std::fs::write(checkout.join("src/AGENTS.md"), "nested rule\n").unwrap();
    f.record(&f.admit(), "brief", "context");

    // The nested file becomes unreadable (a directory), and the root file disappears.
    std::fs::remove_file(checkout.join("src/AGENTS.md")).unwrap();
    std::fs::create_dir_all(checkout.join("src/AGENTS.md")).unwrap();
    std::fs::write(checkout.join("src/AGENTS.md/inner"), "x").unwrap();
    std::fs::remove_file(checkout.join("AGENTS.md")).unwrap();
    let partial_run = f.admit();
    let partial = f.record(&partial_run, "brief", "context");
    assert_eq!(partial["instructions"]["complete"], false);
    assert_eq!(
        names(&partial["instructions"]["omitted"]),
        ["src/AGENTS.md"]
    );
    assert!(
        names(&partial["instructions"]["removed"]).is_empty(),
        "a partial scan must not report the missing root file as removed: {partial}"
    );
    let omitted_source = partial["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["kind"] == "instruction" && source["path"] == "src/AGENTS.md")
        .unwrap();
    assert_eq!(omitted_source["evidence"], "unknown");
    assert_eq!(omitted_source["state"], "omitted");
    assert_eq!(omitted_source["reason"], "unreadable");
    assert!(omitted_source["version"].is_null());
    assert!(
        !names(&partial["instructions"]["added"]).contains(&"src/AGENTS.md".to_owned()),
        "an omitted file never counts as available: {partial}"
    );

    // Once the scan is complete, the removal that happened during the partial scan is
    // reported against the last confirmed-complete state.
    std::fs::remove_dir_all(checkout.join("src/AGENTS.md")).unwrap();
    let recovered_run = f.admit();
    let recovered = f.record(&recovered_run, "brief", "context");
    assert_eq!(recovered["instructions"]["complete"], true);
    assert!(names(&recovered["instructions"]["omitted"]).is_empty());
    let removed = names(&recovered["instructions"]["removed"]);
    assert!(removed.contains(&"AGENTS.md".to_owned()), "{recovered}");
    assert!(removed.contains(&"src/AGENTS.md".to_owned()), "{recovered}");
    assert!(
        recovered["instructions"]["state"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn an_omitted_file_that_disappears_is_not_treated_as_delivered() {
    let f = Fixture::new();
    let checkout = f.checkout();
    std::fs::write(checkout.join("AGENTS.md"), "root rule\n").unwrap();
    // A directory in place of a file: present but unreadable.
    std::fs::create_dir_all(checkout.join("src/CLAUDE.md")).unwrap();
    std::fs::write(checkout.join("src/CLAUDE.md/inner"), "x").unwrap();
    let first = f.record(&f.admit(), "brief", "context");
    assert_eq!(first["instructions"]["complete"], false);
    let source = first["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["kind"] == "instruction" && source["path"] == "src/CLAUDE.md")
        .unwrap();
    assert_eq!(source["evidence"], "unknown");
    assert_eq!(source["state"], "omitted");
    assert_eq!(
        first["instructions"]["omitted"],
        serde_json::json!(["src/CLAUDE.md"])
    );

    std::fs::remove_dir_all(checkout.join("src/CLAUDE.md")).unwrap();
    let second = f.record(&f.admit(), "brief", "context");
    assert_eq!(second["instructions"]["complete"], true);
    let state = second["instructions"]["state"].as_array().unwrap();
    assert!(state.iter().all(|entry| entry["path"] != "src/CLAUDE.md"));
    assert!(names(&second["instructions"]["added"]).is_empty());
}

#[test]
fn a_compaction_restore_lists_required_context_and_replays_no_tool_or_skill_body() {
    let f = Fixture::new();
    let checkout = f.checkout();
    std::fs::write(checkout.join("AGENTS.md"), "root rule\n").unwrap();
    f.record(&f.admit(), "brief", "context");
    f.store
        .note_thread_event(
            &f.thread_id,
            "context.compacted",
            serde_json::json!({ "trigger": "manual" }),
        )
        .unwrap();
    let event = f.record(&f.admit(), "brief", "context");
    assert_eq!(event["after_compaction"], true);
    let restore = &event["restore"];
    assert_eq!(
        restore["required_restored"],
        serde_json::json!(["instructions", "brief", "orbyn_context"])
    );
    assert_eq!(
        restore["instruction_paths"],
        serde_json::json!(["AGENTS.md"])
    );
    assert_eq!(restore["tool_calls_replayed"], 0);
    assert_eq!(restore["skill_bodies_redelivered"], 0);

    // A later ordinary run without a new compaction is not marked as a restore.
    let after = f.record(&f.admit(), "brief", "context");
    assert_eq!(after["after_compaction"], false);
    assert!(after["restore"].is_null());
}

#[test]
fn the_selected_skill_inventory_and_its_explicit_requirements_are_separate_sources() {
    let f = Fixture::new();
    let checkout = f.checkout();
    std::fs::write(checkout.join("AGENTS.md"), "root rule\n").unwrap();
    let pinned = PinnedSkill {
        name: "how".into(),
        origin: SkillOrigin::Library,
        path: "skills/how/SKILL.md".into(),
        folder: "skills/how".into(),
        category: Some("Engineering practice".into()),
        description: "Trace behavior".into(),
        description_digest: "d".repeat(64),
        body_digest: "b".repeat(64),
        body_bytes: 10,
        referenced_files: Vec::new(),
        readiness: crate::tools::skills_pin::SkillReadiness::default(),
    };
    let mut skills = BTreeMap::new();
    skills.insert("how".to_owned(), pinned);
    let allowed = vec!["how".to_owned()];
    let pin = RunSkills::new("run", &allowed, skills, "inventory-digest".into(), true);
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
    let sources = event["sources"].as_array().unwrap();
    let skills_source = sources
        .iter()
        .find(|source| source["kind"] == "skills")
        .unwrap();
    assert_eq!(skills_source["evidence"], "selected");
    assert_eq!(skills_source["version"], "inventory-digest");
    assert_eq!(skills_source["count"], 1);
    assert_eq!(skills_source["required"], serde_json::json!(["how"]));
    assert_eq!(skills_source["required_count"], 1);
    let brief_source = sources
        .iter()
        .find(|source| source["kind"] == "brief")
        .unwrap();
    assert_eq!(brief_source["origin"], "crew");
    assert_eq!(event["task"], "task-1");
    assert_eq!(event["inventory_complete"], true);
    let text = event.to_string();
    assert!(
        !text.contains("Trace behavior"),
        "skill description leaked: {text}"
    );
    assert!(!text.contains("worker brief body"), "brief leaked: {text}");
}

#[test]
fn a_bare_run_kind_never_claims_the_run_context_was_included() {
    let f = Fixture::new();
    let checkout = f.checkout();
    std::fs::write(checkout.join("AGENTS.md"), "root rule\n").unwrap();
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
            scope_hints: &[],
            brief: "/compact",
            context: "<orbyn_context>assembled but not sent</orbyn_context>",
            context_sent: false,
            injected: None,
            skills: None,
            explicit_skills: None,
        },
    )
    .unwrap();
    assert_eq!(event["context_sent"], false);
    let source = event["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["kind"] == "context")
        .unwrap();
    assert_eq!(source["evidence"], "selected");
    assert_eq!(source["included"], false);
    assert!(source["note"].as_str().unwrap().contains("not sent"));

    // Even after a compaction, a bare run does not claim to restore the run context.
    f.store
        .note_thread_event(
            &f.thread_id,
            "context.compacted",
            serde_json::json!({ "trigger": "manual" }),
        )
        .unwrap();
    let bare = f.admit();
    let event = record_for_run(
        &f.store,
        &bare,
        &Injection {
            worker: &f.thread_id,
            attempt: &bare,
            task: None,
            engine: "codex",
            sender: "person",
            checkout: &checkout,
            scope_hints: &[],
            brief: "",
            context: "<orbyn_context>not sent</orbyn_context>",
            context_sent: false,
            injected: None,
            skills: None,
            explicit_skills: None,
        },
    )
    .unwrap();
    assert_eq!(event["after_compaction"], true);
    assert_eq!(
        event["restore"]["required_restored"],
        serde_json::json!(["instructions"])
    );
}
