use std::path::{Path, PathBuf};
use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, PermissionMode, Run, SkillDelivery, SkillProfile, SkillReadState, Thread,
    WorkspaceSetup,
};
use serde_json::{Value, json};

use super::*;
use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::governance::approvals::RunScope;
use crate::store::NewThread;
use crate::testing::{TempDir, library};
use crate::tools::mcp::{MAX_RESULT_BYTES, McpBinding};
use crate::util::sha256_hex;

struct Fixture {
    core: Arc<Core>,
    project_id: String,
    project_path: PathBuf,
    lib_root: PathBuf,
    // Owns the temp folder until the core above has closed.
    #[allow(dead_code)]
    dir: TempDir,
}

async fn fixture() -> Fixture {
    let dir = TempDir::new();
    let lib_root = library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    core.mcp.bind_host(&core);
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(lib_root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project_path = dir.path().join("project");
    std::fs::create_dir_all(&project_path).unwrap();
    let project = fixtures::project(
        &core,
        project_path.to_str().unwrap(),
        "Skills Project",
        false,
    );
    core.store.trust_project(&project.id, "test").unwrap();
    Fixture {
        core,
        project_id: project.id,
        project_path,
        lib_root,
        dir,
    }
}

async fn thread_and_run(f: &Fixture, profile: Option<&str>) -> (Thread, Run) {
    let thread = f
        .core
        .store
        .create_thread(NewThread {
            project_id: f.project_id.clone(),
            title: "Skills".into(),
            engine: "codex".into(),
            model: None,
            cwd: f.project_path.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: profile.map(str::to_owned),
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = fixtures::admit_run(&f.core, &thread.id, "Check skills", "person");
    (thread, run)
}

fn allowed_for(f: &Fixture, profile: Option<&str>) -> Vec<String> {
    let route = f
        .core
        .skills
        .route(&[SkillDelivery::McpSkillServer], profile)
        .unwrap();
    f.core.skills.tool_selection(&route).unwrap()
}

fn register(f: &Fixture, run: &Run, thread: &Thread, allowed: Vec<String>) -> String {
    f.core
        .mcp
        .register(McpBinding {
            scope: RunScope {
                run_id: run.id.clone(),
                thread_id: thread.id.clone(),
                project_id: f.project_id.clone(),
                engine: "codex".into(),
                family: "codex".into(),
                write_scope: None,
                mode: PermissionMode::Supervised,
            },
            permission_prompt: false,
            skills: allowed,
        })
        .unwrap()
}

async fn load(core: &Core, token: &str, name: &str, file: Option<&str>) -> (String, bool) {
    let mut arguments = json!({ "name": name });
    if let Some(file) = file {
        arguments["file"] = json!(file);
    }
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "skill_load", "arguments": arguments }
    });
    let reply = core.mcp.handle(token, &call).await.unwrap().unwrap();
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    (text, reply["result"]["isError"].as_bool().unwrap_or(false))
}

async fn search(core: &Core, token: &str, arguments: Value) -> Value {
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "skill_search", "arguments": arguments }
    });
    let reply = core.mcp.handle(token, &call).await.unwrap().unwrap();
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    serde_json::from_str(text).unwrap_or_else(|_| json!({ "error": text }))
}

fn custom_events(core: &Core, thread_id: &str, name: &str) -> Vec<Value> {
    core.store
        .events_after(thread_id, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|record| match record.event {
            AgUiEvent::Custom {
                name: event_name,
                value,
            } if event_name == name => Some(value),
            _ => None,
        })
        .collect()
}

fn add_library_skill(root: &Path, name: &str, category: &str, body: &str) {
    let folder = root.join("skills").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("SKILL.md"), body).unwrap();
    let catalog_path = root.join("skills/catalog.json");
    let mut catalog: Value =
        serde_json::from_str(&std::fs::read_to_string(&catalog_path).unwrap()).unwrap();
    let skills = catalog["skills"].as_array_mut().unwrap();
    if !skills.iter().any(|entry| entry["name"] == name) {
        skills.push(json!({ "name": name, "category": category }));
    }
    std::fs::write(&catalog_path, serde_json::to_string(&catalog).unwrap()).unwrap();
}

fn remove_library_skill(root: &Path, name: &str) {
    let _ = std::fs::remove_dir_all(root.join("skills").join(name));
    let catalog_path = root.join("skills/catalog.json");
    let mut catalog: Value =
        serde_json::from_str(&std::fs::read_to_string(&catalog_path).unwrap()).unwrap();
    catalog["skills"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry["name"] != name);
    std::fs::write(&catalog_path, serde_json::to_string(&catalog).unwrap()).unwrap();
}

fn add_device_skill(core: &Core, name: &str, body: &str) {
    let folder = core.config.data_dir.join("skills-local").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("SKILL.md"), body).unwrap();
}

fn assert_digest(value: &Value, expected: &str) {
    assert_eq!(value.as_str(), Some(expected), "digest mismatch: {value}");
}

#[test]
fn relative_file_names_stay_inside_the_skill_folder() {
    assert_eq!(normalize_skill_file(None).as_deref(), Some("SKILL.md"));
    assert_eq!(
        normalize_skill_file(Some("references/guide.md")).as_deref(),
        Some("references/guide.md")
    );
    for refused in [
        "",
        "..",
        "../AGENTS.md",
        "/etc/hosts",
        "a/../../b",
        "./SKILL.md",
    ] {
        assert_eq!(normalize_skill_file(Some(refused)), None, "{refused}");
    }
}

#[tokio::test]
async fn an_oversized_multibyte_skill_records_delivered_and_original_bytes_separately() {
    let f = fixture().await;
    let mut body = format!(
        "---\nname: big-file\ndescription: \"Large skill\"\n---\n\n{}",
        "é".repeat(180_000)
    );
    if body.is_char_boundary(MAX_RESULT_BYTES) {
        body = body.replacen("Large skill", "Large skills", 1);
    }
    assert!(body.len() > MAX_RESULT_BYTES);
    assert!(
        !body.is_char_boundary(MAX_RESULT_BYTES),
        "fixture must put the MCP cap inside a multibyte character"
    );
    add_library_skill(&f.lib_root, "big-file", "Engineering practice", &body);
    let (thread, run) = thread_and_run(&f, None).await;
    let allowed = allowed_for(&f, None);
    assert!(allowed.contains(&"big-file".to_owned()), "{allowed:?}");
    f.core.skills.pin_run(&run.id, &allowed, false).unwrap();
    let token = register(&f, &run, &thread, allowed);

    let (text, failed) = load(&f.core, &token, "big-file", None).await;
    assert!(!failed, "{text}");
    let expected_end = (0..=MAX_RESULT_BYTES)
        .rev()
        .find(|&index| body.is_char_boundary(index))
        .unwrap();
    assert!(expected_end < MAX_RESULT_BYTES);
    let expected = format!(
        "{}\n[cut off at {MAX_RESULT_BYTES} bytes]",
        &body[..expected_end]
    );
    assert_eq!(text, expected);
    assert!(text.contains('é'));

    // A capped root read is partial: the loaded event is reserved for a whole root SKILL.md.
    let events = custom_events(&f.core, &thread.id, "skill.partial");
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(event["skill_id"], "big-file");
    assert_eq!(event["source"], "library");
    assert_eq!(event["file"], "SKILL.md");
    assert_eq!(event["truncated"], true);
    assert_eq!(event["pinned"], true);
    let delivered_digest = sha256_hex(text.as_bytes());
    let original_digest = sha256_hex(body.as_bytes());
    assert_digest(&event["digest"], &delivered_digest);
    assert_digest(&event["original_digest"], &original_digest);
    assert_digest(&event["body_digest"], &original_digest);
    assert_ne!(delivered_digest, original_digest);
    assert_eq!(event["original_bytes"].as_u64(), Some(body.len() as u64));
    assert_eq!(event["delivered_bytes"].as_u64(), Some(text.len() as u64));
    assert!(event["delivered_bytes"].as_u64() < event["original_bytes"].as_u64());

    // The ledger records the exact delivered bytes and a partial state, never a
    // verified full read, so no full-delivery badge can be shown for it.
    let reads = f.core.run_skill_reads(&run.id).unwrap();
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].skill_name, "big-file");
    assert_digest(&json!(reads[0].skill_revision), &delivered_digest);
    assert_eq!(reads[0].observed_read_state, SkillReadState::PartialMcp);
}

#[tokio::test]
async fn a_referenced_file_load_is_pinned_identified_and_not_part_of_a_newer_revision() {
    let f = fixture().await;
    let guide = "guide body\n";
    std::fs::create_dir_all(f.lib_root.join("skills/how/references")).unwrap();
    std::fs::write(f.lib_root.join("skills/how/references/guide.md"), guide).unwrap();
    let (thread, run) = thread_and_run(&f, None).await;
    let allowed = allowed_for(&f, None);
    f.core.skills.pin_run(&run.id, &allowed, false).unwrap();
    let token = register(&f, &run, &thread, allowed);

    let (text, failed) = load(&f.core, &token, "how", Some("references/guide.md")).await;
    assert!(!failed, "{text}");
    assert_eq!(text, guide);
    // A supporting file is not the whole skill: it is a pinned partial read, never verified.
    let events = custom_events(&f.core, &thread.id, "skill.partial");
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(event["file"], "references/guide.md");
    assert_eq!(event["truncated"], false);
    assert_eq!(event["pinned"], true);
    assert_digest(&event["digest"], &sha256_hex(guide.as_bytes()));
    assert_digest(&event["original_digest"], &sha256_hex(guide.as_bytes()));
    assert_digest(&event["body_digest"], &sha256_hex(guide.as_bytes()));
    assert_eq!(event["original_bytes"].as_u64(), Some(guide.len() as u64));
    assert_eq!(event["delivered_bytes"].as_u64(), Some(guide.len() as u64));
    let reads = f.core.run_skill_reads(&run.id).unwrap();
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].skill_name, "how");
    assert_digest(
        &json!(reads[0].skill_revision),
        &sha256_hex(guide.as_bytes()),
    );
    assert_eq!(reads[0].observed_read_state, SkillReadState::PartialMcp);

    // A file that was not part of the pinned revision is refused, not read live.
    std::fs::write(f.lib_root.join("skills/how/extra.md"), "added later\n").unwrap();
    let (refused, failed) = load(&f.core, &token, "how", Some("extra.md")).await;
    assert!(failed);
    assert!(refused.contains("pinned revision"), "{refused}");
    let unavailable = custom_events(&f.core, &thread.id, "skill.unavailable");
    assert_eq!(unavailable.len(), 1);
    assert_eq!(unavailable[0]["reason"], "not_part_of_pinned_revision");
    assert_eq!(unavailable[0]["file"], "extra.md");
    assert!(unavailable[0].get("content").is_none());

    let (_, failed) = load(&f.core, &token, "how", Some("../AGENTS.md")).await;
    assert!(failed);
}

#[tokio::test]
async fn a_pinned_library_skill_never_switches_to_a_same_named_device_skill() {
    let f = fixture().await;
    let library_body = "---\nname: shared\ndescription: \"Library copy\"\n---\n\n# library\n";
    add_library_skill(&f.lib_root, "shared", "Engineering practice", library_body);
    let (thread_a, run_a) = thread_and_run(&f, None).await;
    let allowed_a = allowed_for(&f, None);
    assert!(allowed_a.contains(&"shared".to_owned()), "{allowed_a:?}");
    f.core.skills.pin_run(&run_a.id, &allowed_a, false).unwrap();
    let token_a = register(&f, &run_a, &thread_a, allowed_a);

    // The library entry is removed and a same-named device skill appears.
    remove_library_skill(&f.lib_root, "shared");
    let device_body = "---\nname: shared\ndescription: \"Device copy\"\n---\n\n# device\n";
    add_device_skill(&f.core, "shared", device_body);

    let (text, failed) = load(&f.core, &token_a, "shared", None).await;
    assert!(
        failed,
        "a pinned library skill must not switch source: {text}"
    );
    assert!(text.contains("no longer available"), "{text}");
    let unavailable = custom_events(&f.core, &thread_a.id, "skill.unavailable");
    assert_eq!(unavailable.len(), 1);
    assert_eq!(unavailable[0]["reason"], "source_changed");
    assert!(f.core.run_skill_reads(&run_a.id).unwrap().is_empty());
    // The running attempt's search drops the switched skill too.
    let page = search(&f.core, &token_a, json!({"query": "shared"})).await;
    assert_eq!(page["total"].as_u64(), Some(0), "{page}");

    // A new assignment resolves the latest validated inventory under the device identity.
    let (thread_b, run_b) = thread_and_run(&f, None).await;
    let allowed_b = allowed_for(&f, None);
    assert!(allowed_b.contains(&"shared".to_owned()), "{allowed_b:?}");
    f.core.skills.pin_run(&run_b.id, &allowed_b, false).unwrap();
    let token_b = register(&f, &run_b, &thread_b, allowed_b);
    let (text, failed) = load(&f.core, &token_b, "shared", None).await;
    assert!(!failed, "{text}");
    assert!(text.contains("# device"), "{text}");
    let loaded = custom_events(&f.core, &thread_b.id, "skill.loaded");
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0]["source"], "device");
    assert_digest(&loaded[0]["digest"], &sha256_hex(device_body.as_bytes()));
    let reads = f.core.run_skill_reads(&run_b.id).unwrap();
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].observed_read_state, SkillReadState::VerifiedMcp);
}

#[tokio::test]
async fn a_changed_body_refuses_the_pinned_attempt_and_a_new_attempt_gets_the_new_revision() {
    let f = fixture().await;
    let original_path = f.lib_root.join("skills/how/SKILL.md");
    let original = std::fs::read_to_string(&original_path).unwrap();
    let (thread_a, run_a) = thread_and_run(&f, None).await;
    let allowed_a = allowed_for(&f, None);
    f.core.skills.pin_run(&run_a.id, &allowed_a, false).unwrap();
    let token_a = register(&f, &run_a, &thread_a, allowed_a.clone());

    let changed = format!("{original}\nNew instruction line.\n");
    std::fs::write(&original_path, &changed).unwrap();
    // Re-pinning the same run keeps the assignment's original revision.
    f.core.skills.pin_run(&run_a.id, &allowed_a, false).unwrap();
    let (text, failed) = load(&f.core, &token_a, "how", None).await;
    assert!(failed, "{text}");
    assert!(text.contains("no longer available"), "{text}");
    let unavailable = custom_events(&f.core, &thread_a.id, "skill.unavailable");
    assert_eq!(unavailable.len(), 1);
    assert_eq!(unavailable[0]["reason"], "revision_changed");
    assert!(f.core.run_skill_reads(&run_a.id).unwrap().is_empty());
    let page = search(&f.core, &token_a, json!({"query": "trace"})).await;
    assert_eq!(page["total"].as_u64(), Some(0), "{page}");

    // A new attempt pins the latest validated inventory and serves the new body.
    let (thread_b, run_b) = thread_and_run(&f, None).await;
    let allowed_b = allowed_for(&f, None);
    f.core.skills.pin_run(&run_b.id, &allowed_b, false).unwrap();
    let token_b = register(&f, &run_b, &thread_b, allowed_b);
    let (text, failed) = load(&f.core, &token_b, "how", None).await;
    assert!(!failed, "{text}");
    assert!(text.contains("New instruction line."), "{text}");
    let loaded = custom_events(&f.core, &thread_b.id, "skill.loaded");
    assert_eq!(loaded.len(), 1);
    let digest = sha256_hex(changed.as_bytes());
    assert_digest(&loaded[0]["digest"], &digest);
    assert_digest(&loaded[0]["original_digest"], &digest);
    assert_digest(&loaded[0]["body_digest"], &digest);
    assert_eq!(loaded[0]["truncated"], false);
    let reads = f.core.run_skill_reads(&run_b.id).unwrap();
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].observed_read_state, SkillReadState::VerifiedMcp);
    assert_digest(&json!(reads[0].skill_revision), &digest);
}

#[tokio::test]
async fn an_explicit_profile_requires_every_selected_skill_and_a_revocation_is_immediate() {
    let f = fixture().await;
    f.core
        .store
        .save_profile(&SkillProfile {
            id: "limited".into(),
            name: "Limited".into(),
            skills: vec!["how".into(), "missing-skill".into()],
        })
        .unwrap();
    let (thread, run) = thread_and_run(&f, Some("limited")).await;
    let route = f
        .core
        .skills
        .route(&[SkillDelivery::McpSkillServer], Some("limited"))
        .unwrap();
    let allowed = f.core.skills.tool_selection(&route).unwrap();
    assert_eq!(allowed, ["how", "missing-skill"]);

    let error = f.core.skills.pin_run(&run.id, &allowed, true).unwrap_err();
    assert!(error.to_string().contains("missing-skill"), "{error}");
    // A pin without an explicit requirement still pins what resolved and refuses the rest.
    f.core.skills.pin_run(&run.id, &allowed, false).unwrap();
    let token = register(&f, &run, &thread, allowed);
    let (text, failed) = load(&f.core, &token, "how", None).await;
    assert!(!failed, "{text}");
    let (missing, failed) = load(&f.core, &token, "missing-skill", None).await;
    assert!(failed);
    assert!(missing.contains("not part of this attempt"), "{missing}");

    // The profile drops "how": the running attempt is refused immediately.
    f.core
        .store
        .save_profile(&SkillProfile {
            id: "limited".into(),
            name: "Limited".into(),
            skills: vec!["missing-skill".into()],
        })
        .unwrap();
    let (text, failed) = load(&f.core, &token, "how", None).await;
    assert!(failed, "{text}");
    assert!(text.contains("no longer available"), "{text}");
    let unavailable = custom_events(&f.core, &thread.id, "skill.unavailable");
    assert_eq!(
        unavailable.last().unwrap()["reason"],
        "revoked",
        "{unavailable:?}"
    );
    let page = search(&f.core, &token, json!({"query": "trace"})).await;
    assert_eq!(page["total"].as_u64(), Some(0), "{page}");
}

#[tokio::test]
async fn a_relevant_inventory_change_is_noticed_once_and_never_carries_content() {
    let f = fixture().await;
    assert!(f.core.skills.note_inventory_change("chief").is_none());
    add_library_skill(
        &f.lib_root,
        "added-skill",
        "Engineering practice",
        "---\nname: added-skill\ndescription: \"Added\"\n---\n\nprivate body text\n",
    );
    let added = f
        .core
        .skills
        .note_inventory_change("chief")
        .expect("change");
    assert_eq!(added["added"], json!(["library:added-skill"]));
    assert_eq!(added["removed"], json!([]));
    assert_eq!(added["changed"], json!([]));
    let notice = added.to_string();
    assert!(!notice.contains("private body text"), "{notice}");
    assert!(!notice.contains("name: added-skill"), "{notice}");
    assert!(f.core.skills.note_inventory_change("chief").is_none());

    let path = f.lib_root.join("skills/added-skill/SKILL.md");
    let body = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("{body}\nmore text\n")).unwrap();
    let changed = f
        .core
        .skills
        .note_inventory_change("chief")
        .expect("change");
    assert_eq!(changed["changed"], json!(["library:added-skill"]));
    assert_eq!(changed["added"], json!([]));
    assert!(f.core.skills.note_inventory_change("chief").is_none());

    // Each thread keeps its own baseline.
    assert!(f.core.skills.note_inventory_change("other").is_none());
    remove_library_skill(&f.lib_root, "added-skill");
    let removed = f
        .core
        .skills
        .note_inventory_change("chief")
        .expect("change");
    assert_eq!(removed["removed"], json!(["library:added-skill"]));
}

#[tokio::test]
async fn skill_search_pages_the_bounded_catalog_and_stays_within_the_attempt_pin() {
    let f = fixture().await;
    for i in 0..10 {
        add_library_skill(
            &f.lib_root,
            &format!("page-skill-{i:02}"),
            "Engineering practice",
            &format!(
                "---\nname: page-skill-{i:02}\ndescription: \"Searchable page skill {i}\"\n---\n"
            ),
        );
    }
    let (thread, run) = thread_and_run(&f, None).await;
    let allowed = allowed_for(&f, None);
    f.core.skills.pin_run(&run.id, &allowed, false).unwrap();
    let token = register(&f, &run, &thread, allowed);

    let first = search(&f.core, &token, json!({"query": "page-skill"})).await;
    assert_eq!(first["total"].as_u64(), Some(10), "{first}");
    let first_suggestions = first["suggestions"].as_array().unwrap();
    assert!(!first_suggestions.is_empty() && first_suggestions.len() <= 8);
    let rendered = first.to_string();
    assert!(
        crate::tools::skills_index::token_bound(&rendered) <= 1000,
        "{rendered}"
    );
    let next = first["next_offset"].as_u64().unwrap() as usize;
    assert_eq!(next, first_suggestions.len());
    let second = search(
        &f.core,
        &token,
        json!({"query": "page-skill", "offset": next}),
    )
    .await;
    let second_suggestions = second["suggestions"].as_array().unwrap();
    assert_eq!(
        first_suggestions.len() + second_suggestions.len(),
        10,
        "{first} / {second}"
    );

    // A skill added after assignment is not part of this attempt's inventory.
    add_library_skill(
        &f.lib_root,
        "late-skill",
        "Engineering practice",
        "---\nname: late-skill\ndescription: \"Late\"\n---\n",
    );
    let later = search(&f.core, &token, json!({"query": "late-skill"})).await;
    assert_eq!(later["total"].as_u64(), Some(0), "{later}");

    // A new attempt sees the latest validated inventory.
    let (thread_b, run_b) = thread_and_run(&f, None).await;
    let allowed_b = allowed_for(&f, None);
    f.core.skills.pin_run(&run_b.id, &allowed_b, false).unwrap();
    let token_b = register(&f, &run_b, &thread_b, allowed_b);
    let later_b = search(&f.core, &token_b, json!({"query": "late-skill"})).await;
    assert_eq!(later_b["total"].as_u64(), Some(1), "{later_b}");
}

#[tokio::test]
async fn missing_helper_runtime_isolates_to_the_affected_pinned_skill() {
    let f = fixture().await;
    let body = "---\nname: sibling\ndescription: \"Sibling\"\n---\n";
    add_library_skill(&f.lib_root, "sibling", "Engineering practice", body);
    let scripts = f.lib_root.join("skills/how/scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::write(scripts.join("check.py"), "print('ok')\n").unwrap();
    let (_thread, run) = thread_and_run(&f, None).await;
    let allowed = allowed_for(&f, None);
    let empty = Some(std::ffi::OsStr::new(""));
    f.core
        .skills
        .pin_with_path(&run.id, &allowed, empty)
        .unwrap();
    let pin = f.core.skills.pinned(&run.id).unwrap();
    let (how, sib) = (pin.get("how").unwrap(), pin.get("sibling").unwrap());
    assert_eq!(how.readiness.status, SkillReadinessStatus::RuntimeMissing);
    assert_eq!(how.readiness.missing_runtimes, vec!["python3"]);
    assert_eq!(sib.readiness.status, SkillReadinessStatus::Ready);
    let s = pin.readiness_summary();
    assert_eq!((s.runtime_missing, s.ready), (1, s.total - 1));
}
