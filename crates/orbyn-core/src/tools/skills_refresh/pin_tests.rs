use std::path::{Path, PathBuf};
use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, PermissionMode, Run, RunState, SkillDelivery, SkillReadState, Thread, WorkspaceSetup,
};
use serde_json::{Value, json};

use super::fetch::copy_tree;
use super::*;
use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::error::CoreError;
use crate::governance::approvals::RunScope;
use crate::source_control::git::{git, text};
use crate::store::NewThread;
use crate::testing::{TempDir, library, run_git};
use crate::tools::mcp::McpBinding;
use crate::util::sha256_hex;

struct Fixture {
    core: Arc<Core>,
    project_id: String,
    project_path: PathBuf,
    lib_root: PathBuf,
    upstream: PathBuf,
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
        "Skills Refresh Project",
        false,
    );
    core.store.trust_project(&project.id, "test").unwrap();
    Fixture {
        core,
        project_id: project.id,
        project_path,
        lib_root: lib_root.clone(),
        upstream: lib_root,
        dir,
    }
}

/// A Core whose workspace is a clone of a real upstream, so workspace updates can
/// fetch and publish revisions through the real update path.
async fn cloned_fixture() -> Fixture {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let mut config = CoreConfig::new(dir.path().to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    core.mcp.bind_host(&core);
    core.workspace
        .setup(WorkspaceSetup {
            url: Some(upstream.to_string_lossy().into_owned()),
            adopt_path: None,
        })
        .await
        .unwrap();
    let project_path = dir.path().join("project");
    std::fs::create_dir_all(&project_path).unwrap();
    let project = fixtures::project(
        &core,
        project_path.to_str().unwrap(),
        "Skills Refresh Update Project",
        false,
    );
    core.store.trust_project(&project.id, "test").unwrap();
    Fixture {
        core,
        project_id: project.id,
        project_path,
        lib_root: upstream.clone(),
        upstream,
        dir,
    }
}

async fn upstream_head(upstream: &Path) -> String {
    text(&git(upstream, &["rev-parse", "HEAD"]).await.unwrap())
        .trim()
        .to_owned()
}

fn append_upstream_marker(upstream: &Path, marker: &str) {
    let skill = upstream.join("skills/how/SKILL.md");
    let mut text = std::fs::read_to_string(&skill).unwrap();
    text.push_str(&format!("\n{marker}\n"));
    std::fs::write(&skill, text).unwrap();
    run_git(upstream, &["add", "."]);
    run_git(upstream, &["commit", "-q", "-m", marker]);
}

fn remove_upstream_skill(upstream: &Path, name: &str) {
    let _ = std::fs::remove_dir_all(upstream.join("skills").join(name));
    for host in [
        ".claude",
        ".agents",
        ".junie",
        ".kiro",
        ".cursor",
        ".gemini",
        ".opencode",
        ".continue",
    ] {
        let _ = std::fs::remove_file(upstream.join(host).join("skills").join(name));
    }
    let catalog_path = upstream.join("skills/catalog.json");
    let mut catalog: Value =
        serde_json::from_str(&std::fs::read_to_string(&catalog_path).unwrap()).unwrap();
    catalog["skills"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry["name"] != name);
    std::fs::write(&catalog_path, serde_json::to_string(&catalog).unwrap()).unwrap();
    run_git(upstream, &["add", "."]);
    run_git(upstream, &["commit", "-q", "-m", "remove-skill"]);
}

async fn thread_and_run(f: &Fixture) -> (Thread, Run) {
    let thread = f
        .core
        .store
        .create_thread(NewThread {
            project_id: f.project_id.clone(),
            title: "Skills refresh".into(),
            engine: "codex".into(),
            model: None,
            cwd: f.project_path.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = fixtures::admit_run(&f.core, &thread.id, "Check skills", "person");
    (thread, run)
}

fn allowed_for(f: &Fixture) -> Vec<String> {
    let route = f
        .core
        .skills
        .route(&[SkillDelivery::McpSkillServer], None)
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

fn remove_library_skill(root: &Path, name: &str) {
    let _ = std::fs::remove_dir_all(root.join("skills").join(name));
    for host in [
        ".claude",
        ".agents",
        ".junie",
        ".kiro",
        ".cursor",
        ".gemini",
        ".opencode",
        ".continue",
    ] {
        let _ = std::fs::remove_file(root.join(host).join("skills").join(name));
    }
    let catalog_path = root.join("skills/catalog.json");
    let mut catalog: Value =
        serde_json::from_str(&std::fs::read_to_string(&catalog_path).unwrap()).unwrap();
    catalog["skills"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry["name"] != name);
    std::fs::write(&catalog_path, serde_json::to_string(&catalog).unwrap()).unwrap();
}

/// A copy of the adopted library with a new marker appended to skills/how/SKILL.md.
fn revision_source(f: &Fixture, name: &str, marker: &str) -> PathBuf {
    let root = f.dir.path().join(name);
    copy_tree(&f.lib_root, &root, true).unwrap();
    let skill = root.join("skills/how/SKILL.md");
    let mut text = std::fs::read_to_string(&skill).unwrap();
    text.push_str(&format!("\n{marker}\n"));
    std::fs::write(&skill, text).unwrap();
    root
}

fn assert_digest(value: &Value, expected: &str) {
    assert_eq!(value.as_str(), Some(expected), "digest mismatch: {value}");
}

#[tokio::test]
async fn an_old_pinned_attempt_keeps_its_revision_while_new_attempts_see_new_ones() {
    let f = fixture().await;
    let (thread_a, run_a) = thread_and_run(&f).await;
    let allowed_a = allowed_for(&f);
    assert!(allowed_a.contains(&"how".to_owned()), "{allowed_a:?}");
    let token_a = register(&f, &run_a, &thread_a, allowed_a.clone());
    let (old_text, failed) = load(&f.core, &token_a, "how", None).await;
    assert!(!failed, "{old_text}");
    assert!(!old_text.contains("REV-2"));

    // Publish revision 2. The old attempt's pin still authorizes revision 0.
    let v2 = revision_source(&f, "source-v2", "REV-2");
    let v2_digest = skill_library_digest(&v2).unwrap();
    let outcome = f
        .core
        .skills
        .refresh_library(
            SkillLibraryRefresh::directory(&v2, "rev-2").with_expected_digest(&v2_digest),
        )
        .await
        .unwrap();
    assert!(outcome.published);
    assert_eq!(outcome.revision, "rev-2");
    assert_eq!(f.core.skills.status().await.unwrap().digest, "rev-2");

    let (again, failed) = load(&f.core, &token_a, "how", None).await;
    assert!(!failed, "{again}");
    assert_eq!(again, old_text, "old pinned attempt keeps its revision");
    assert!(!again.contains("REV-2"));
    assert!(custom_events(&f.core, &thread_a.id, "skill.unavailable").is_empty());
    let old_events = custom_events(&f.core, &thread_a.id, "skill.loaded");
    assert_eq!(old_events.len(), 2);
    assert!(old_events[1]["library_revision"].is_null());
    let old_reads = f.core.run_skill_reads(&run_a.id).unwrap();
    assert_eq!(old_reads.len(), 2);
    assert_eq!(
        old_reads[1].observed_read_state,
        SkillReadState::VerifiedMcp
    );
    assert_digest(
        &json!(old_reads[1].skill_revision),
        &sha256_hex(again.as_bytes()),
    );
    let page = search(&f.core, &token_a, json!({ "query": "trace" })).await;
    assert_eq!(
        page["total"].as_u64(),
        Some(1),
        "old attempt still finds its pin"
    );

    // A new attempt resolves revision 2.
    let (thread_b, run_b) = thread_and_run(&f).await;
    let allowed_b = allowed_for(&f);
    let token_b = register(&f, &run_b, &thread_b, allowed_b);
    let (new_text, failed) = load(&f.core, &token_b, "how", None).await;
    assert!(!failed, "{new_text}");
    assert!(new_text.contains("REV-2"), "{new_text}");
    assert!(!new_text.contains("REV-3"));
    let loaded_b = custom_events(&f.core, &thread_b.id, "skill.loaded");
    assert_eq!(loaded_b.len(), 1);
    assert_eq!(loaded_b[0]["library_revision"], "rev-2");

    // Publish revision 3: the ability to keep an older pin is per assignment, not just
    // "the previous one". The revision-2 attempt still reads 2, the revision-0 one reads 0.
    let v3 = revision_source(&f, "source-v3", "REV-3");
    f.core
        .skills
        .refresh_library(SkillLibraryRefresh::directory(&v3, "rev-3"))
        .await
        .unwrap();
    let (old_after_3, failed) = load(&f.core, &token_a, "how", None).await;
    assert!(!failed, "{old_after_3}");
    assert_eq!(old_after_3, old_text);
    let (b_after_3, failed) = load(&f.core, &token_b, "how", None).await;
    assert!(!failed, "{b_after_3}");
    assert!(
        b_after_3.contains("REV-2") && !b_after_3.contains("REV-3"),
        "{b_after_3}"
    );
    let b_events = custom_events(&f.core, &thread_b.id, "skill.loaded");
    assert_eq!(b_events[1]["library_revision"], "rev-2");

    let (thread_c, run_c) = thread_and_run(&f).await;
    let token_c = register(&f, &run_c, &thread_c, allowed_for(&f));
    let (c_text, failed) = load(&f.core, &token_c, "how", None).await;
    assert!(!failed, "{c_text}");
    assert!(c_text.contains("REV-3"), "{c_text}");
    assert_eq!(f.core.skills.status().await.unwrap().digest, "rev-3");
}

#[tokio::test]
async fn a_removed_skill_is_revoked_for_an_old_pinned_attempt() {
    let f = fixture().await;
    let (thread_a, run_a) = thread_and_run(&f).await;
    let allowed_a = allowed_for(&f);
    assert!(allowed_a.contains(&"how".to_owned()));
    let token_a = register(&f, &run_a, &thread_a, allowed_a);
    let (text, failed) = load(&f.core, &token_a, "how", None).await;
    assert!(!failed, "{text}");

    // Revision 2 removes "how": a complete current catalog no longer lists it.
    let v2 = revision_source(&f, "source-v2", "REV-2");
    remove_library_skill(&v2, "how");
    f.core
        .skills
        .refresh_library(SkillLibraryRefresh::directory(&v2, "rev-2"))
        .await
        .unwrap();
    assert!(!allowed_for(&f).contains(&"how".to_owned()));

    let (refused, failed) = load(&f.core, &token_a, "how", None).await;
    assert!(
        failed,
        "a removed skill must not be served from the old revision: {refused}"
    );
    assert!(
        refused.contains("no longer available") || refused.contains("could not be read"),
        "{refused}"
    );
    let unavailable = custom_events(&f.core, &thread_a.id, "skill.unavailable");
    assert_eq!(unavailable.len(), 1);
    assert_eq!(unavailable[0]["reason"], "missing");
    let page = search(&f.core, &token_a, json!({ "query": "trace" })).await;
    assert_eq!(
        page["total"].as_u64(),
        Some(0),
        "removed pin is not offered either"
    );
    let reads = f.core.run_skill_reads(&run_a.id).unwrap();
    assert_eq!(reads.len(), 1, "the refused load records no verified read");
}

#[tokio::test]
async fn an_active_run_blocks_update_and_a_refresh_revokes_a_removed_skill() {
    let f = cloned_fixture().await;
    // Fallback path before any overlay: the workspace library is read directly.
    let (thread_a, run_a) = thread_and_run(&f).await;
    let allowed_a = allowed_for(&f);
    assert!(allowed_a.contains(&"how".to_owned()), "{allowed_a:?}");
    let token_a = register(&f, &run_a, &thread_a, allowed_a);
    let (old_text, failed) = load(&f.core, &token_a, "how", None).await;
    assert!(!failed, "{old_text}");
    assert!(!old_text.contains("REV-2"));
    let old_revision = f.core.skills.status().await.unwrap().digest;

    // Upstream publishes revision 2. While a run is active the update publishes nothing:
    // the current revision, the root and every pin stay on the old revision.
    append_upstream_marker(&f.upstream, "REV-2");
    let rev2 = upstream_head(&f.upstream).await;
    let error = f.core.workspace.update(true).await.unwrap_err();
    assert!(matches!(error, CoreError::RunsActive), "{error:?}");
    assert_eq!(f.core.skills.status().await.unwrap().digest, old_revision);

    let (old_again, failed) = load(&f.core, &token_a, "how", None).await;
    assert!(!failed, "{old_again}");
    assert_eq!(old_again, old_text);
    assert!(!old_again.contains("REV-2"));
    let old_events = custom_events(&f.core, &thread_a.id, "skill.loaded");
    assert_eq!(old_events.len(), 2);
    assert_eq!(old_events[1]["library_revision"], old_revision.as_str());
    let root = f.core.workspace.root().unwrap();
    assert!(
        !std::fs::read_to_string(root.join("skills/how/SKILL.md"))
            .unwrap()
            .contains("REV-2"),
        "the active run's root fast-forward was refused"
    );

    // A new attempt started while the update is refused still sees the old revision.
    let (thread_b, run_b) = thread_and_run(&f).await;
    let token_b = register(&f, &run_b, &thread_b, allowed_for(&f));
    let (still_old, failed) = load(&f.core, &token_b, "how", None).await;
    assert!(!failed, "{still_old}");
    assert!(
        !still_old.contains("REV-2"),
        "a refused update publishes nothing for new attempts either: {still_old}"
    );

    // Once the runs end the update applies and the root moves; new attempts see revision 2.
    f.core
        .store
        .finish_run(&run_a.id, RunState::Completed, None)
        .unwrap();
    f.core
        .store
        .finish_run(&run_b.id, RunState::Completed, None)
        .unwrap();
    assert!(f.core.workspace.update(true).await.unwrap().applied);
    assert_eq!(f.core.skills.status().await.unwrap().digest, rev2);
    assert!(
        std::fs::read_to_string(root.join("skills/how/SKILL.md"))
            .unwrap()
            .contains("REV-2")
    );
    let (thread_c, run_c) = thread_and_run(&f).await;
    let token_c = register(&f, &run_c, &thread_c, allowed_for(&f));
    let (new_text, failed) = load(&f.core, &token_c, "how", None).await;
    assert!(!failed, "{new_text}");
    assert!(new_text.contains("REV-2"), "{new_text}");
    let new_events = custom_events(&f.core, &thread_c.id, "skill.loaded");
    assert_eq!(new_events.len(), 1);
    assert_eq!(new_events[0]["library_revision"], rev2.as_str());

    // Revision 3 removes "how" from the catalog and the tree. A direct refresh can publish
    // it while the run is active; a complete current scan revokes it for old generations.
    remove_upstream_skill(&f.upstream, "how");
    f.core
        .skills
        .refresh_library(SkillLibraryRefresh::directory(&f.upstream, "rev-3"))
        .await
        .unwrap();
    assert_eq!(f.core.skills.status().await.unwrap().digest, "rev-3");
    let (refused, failed) = load(&f.core, &token_c, "how", None).await;
    assert!(
        failed,
        "a removed skill must not be served from an old revision: {refused}"
    );
    assert!(
        refused.contains("could not be read") || refused.contains("no longer available"),
        "{refused}"
    );
    let unavailable = custom_events(&f.core, &thread_c.id, "skill.unavailable");
    assert_eq!(unavailable.len(), 1);
    assert_eq!(unavailable[0]["reason"], "missing");
    let allowed_d = allowed_for(&f);
    assert!(!allowed_d.contains(&"how".to_owned()), "{allowed_d:?}");
    let (thread_d, run_d) = thread_and_run(&f).await;
    let token_d = register(&f, &run_d, &thread_d, allowed_d);
    let (refused_d, failed) = load(&f.core, &token_d, "how", None).await;
    assert!(
        failed,
        "a new attempt cannot load the removed skill: {refused_d}"
    );
    assert_eq!(f.core.run_skill_reads(&run_a.id).unwrap().len(), 2);
    assert_eq!(f.core.run_skill_reads(&run_c.id).unwrap().len(), 1);
}

#[tokio::test]
async fn active_pin_revisions_survive_pruning_until_the_pin_ends() {
    let f = fixture().await;
    let (thread_a, run_a) = thread_and_run(&f).await;
    let token_a = register(&f, &run_a, &thread_a, allowed_for(&f));
    let (old_text, failed) = load(&f.core, &token_a, "how", None).await;
    assert!(!failed, "{old_text}");
    let revisions = f.dir.path().join("skill-library/revisions");
    let entries = |path: &Path| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(path)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    };

    // Revision 2: the new attempt pins generation 1 (rev-2).
    let v2 = revision_source(&f, "source-v2", "REV-2");
    f.core
        .skills
        .refresh_library(SkillLibraryRefresh::directory(&v2, "rev-2"))
        .await
        .unwrap();
    let (thread_b, run_b) = thread_and_run(&f).await;
    let token_b = register(&f, &run_b, &thread_b, allowed_for(&f));
    let (pinned_text, failed) = load(&f.core, &token_b, "how", None).await;
    assert!(!failed, "{pinned_text}");
    assert!(pinned_text.contains("REV-2"), "{pinned_text}");

    // Revisions 3..7 advance past the three-revision recent window. rev-3 is unpinned
    // and pruned; rev-2 stays because generation 1 is pinned; the generation-0 copy
    // keeps serving the old attempt.
    for number in 3..=7 {
        let source = revision_source(&f, &format!("source-v{number}"), &format!("REV-{number}"));
        let revision = format!("rev-{number}");
        f.core
            .skills
            .refresh_library(SkillLibraryRefresh::directory(&source, &revision))
            .await
            .unwrap();
    }
    let dirs = entries(&revisions);
    let mut expected = ["rev-2", "rev-4", "rev-5", "rev-6", "rev-7"].map(str::to_owned);
    expected.sort();
    assert_eq!(
        dirs, expected,
        "pinned rev-2 + recent rev-4..6 + current rev-7; rev-3 pruned"
    );
    assert!(!dirs.contains(&"rev-3".to_owned()), "rev-3 was pruned");

    let (still_old, failed) = load(&f.core, &token_b, "how", None).await;
    assert!(!failed, "{still_old}");
    assert!(
        still_old.contains("REV-2") && !still_old.contains("REV-7"),
        "{still_old}"
    );
    let (still_old_a, failed) = load(&f.core, &token_a, "how", None).await;
    assert!(!failed, "{still_old_a}");
    assert_eq!(still_old_a, old_text);

    let (thread_c, run_c) = thread_and_run(&f).await;
    let token_c = register(&f, &run_c, &thread_c, allowed_for(&f));
    let (fresh, failed) = load(&f.core, &token_c, "how", None).await;
    assert!(!failed, "{fresh}");
    assert!(fresh.contains("REV-7"), "{fresh}");

    // Ending the pinned attempt releases generation 1; rev-2 then falls outside the
    // recent set and is pruned.
    f.core.skills.forget_run(&run_b.id);
    let dirs = entries(&revisions);
    assert!(!dirs.contains(&"rev-2".to_owned()), "{dirs:?}");
    let mut expected = ["rev-4", "rev-5", "rev-6", "rev-7"].map(str::to_owned);
    expected.sort();
    assert_eq!(dirs, expected);
}

mod archive;
