use super::*;
use crate::testing::{TempDir, library};
use crate::tools::local_skills::MAX_SKILL_BYTES;
use orbyn_contracts::WorkspaceSetup;
use serde_json::json;

async fn fixture() -> (TempDir, SkillService) {
    let dir = TempDir::new();
    let root = library(&dir.path().join("library"));
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let store = Arc::new(Store::open(&data.join("db"), "e").unwrap());
    let workspace =
        Arc::new(Workspace::new(store.clone(), data.clone(), "u".into(), None).unwrap());
    workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    (dir, SkillService::new(store, workspace, data))
}

#[test]
fn frontmatter_reads_quoted_values_with_colons() {
    assert_eq!(
        parse_frontmatter("---\nname: a\ndescription: \"b: c\"\n---\nbody"),
        Some(("a".into(), "b: c".into()))
    );
    assert_eq!(parse_frontmatter("no frontmatter"), None);
}

#[tokio::test]
async fn identity_is_the_revision_with_a_dirty_flag() {
    let (dir, service) = fixture().await;
    let clean = service.status().await.unwrap();
    assert_eq!(clean.digest.len(), 40);
    assert!(!clean.version.ends_with("-dirty"));
    std::fs::write(dir.path().join("library/AGENTS.md"), "edit").unwrap();
    assert!(service.status().await.unwrap().version.ends_with("-dirty"));
}

#[tokio::test]
async fn each_skill_carries_the_category_the_catalog_gives_it_in_the_catalogs_order() {
    let (_dir, service) = fixture().await;
    let status = service.status().await.unwrap();
    let listed: Vec<(&str, &str)> = status
        .skills
        .iter()
        .map(|skill| (skill.name.as_str(), skill.category.as_str()))
        .collect();
    assert_eq!(
        listed,
        [
            ("how", "Engineering practice"),
            ("social-content", "Social content and visuals"),
        ]
    );
}

#[tokio::test]
async fn default_profile_filters_but_nothing_is_copied() {
    let (dir, service) = fixture().await;
    assert_eq!(service.profiles().unwrap()[0].skills, ["how"]);
    assert!(!dir.path().join("data/skills").exists());
}

#[tokio::test]
async fn local_edits_are_what_the_tools_read() {
    let (dir, service) = fixture().await;
    let allowed = vec!["how".to_owned()];
    std::fs::write(
        dir.path().join("library/skills/how/SKILL.md"),
        "---\nname: how\n---\nedited\n",
    )
    .unwrap();
    assert!(
        service
            .load("how", None, &allowed)
            .unwrap()
            .contains("edited")
    );
}

#[tokio::test]
async fn load_stays_inside_an_allowed_skill() {
    let (_dir, service) = fixture().await;
    let allowed = vec!["how".to_owned()];
    assert!(
        service
            .load("how", None, &allowed)
            .unwrap()
            .contains("# how")
    );
    assert!(service.load("social-content", None, &allowed).is_err());
    assert!(
        service
            .load("how", Some("../../AGENTS.md"), &allowed)
            .is_err()
    );
    assert!(service.load("how", Some("/etc/hosts"), &allowed).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            _dir.path().join("library/AGENTS.md"),
            _dir.path().join("library/skills/how/escape.md"),
        )
        .unwrap();
        assert!(service.load("how", Some("escape.md"), &allowed).is_err());
    }
}

#[tokio::test]
async fn search_stays_inside_the_selection() {
    let (_dir, service) = fixture().await;
    let allowed = vec!["how".to_owned()];
    assert_eq!(service.search("trace", &allowed).unwrap().len(), 1);
    assert!(service.search("posts", &allowed).unwrap().is_empty());
}

#[test]
fn missing_links_fall_back_to_mcp() {
    let native = [
        SkillDelivery::NativeSkillRoot,
        SkillDelivery::McpSkillServer,
    ];
    assert!(route_is_native(&native, true));
    assert!(!route_is_native(&native, false));
    assert!(!route_is_native(&[SkillDelivery::McpSkillServer], true));
}

const LOCAL_SKILL: &str = "---
name: redirect-checks
description: \"Check where a redirect or returnTo link goes.\"
---

# Redirect checks

Read this before changing how a redirect is followed.
";

fn seed_local(dir: &TempDir, name: &str, text: &str) {
    let folder = dir.path().join("data/skills-local").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("SKILL.md"), text).unwrap();
}

fn native_route() -> SkillRoute {
    SkillRoute {
        native: true,
        selection: vec!["how".to_owned()],
        limited: false,
    }
}

fn files(root: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    fn walk(root: &Path, at: &Path, out: &mut Vec<(std::path::PathBuf, Vec<u8>)>) {
        for entry in std::fs::read_dir(at).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let relative = path.strip_prefix(root).unwrap().to_path_buf();
            let file_type = entry.file_type().unwrap();
            if relative.starts_with(".git") || file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                walk(root, &path, out);
            } else {
                out.push((relative, std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut found = Vec::new();
    if root.exists() {
        walk(root, root, &mut found);
    }
    found.sort();
    found
}

#[tokio::test]
async fn a_local_skill_reaches_the_mcp_reads_and_never_the_library() {
    let (dir, service) = fixture().await;
    let before = service.status().await.unwrap();
    let written = service
        .write_local_skill(LocalSkillWrite::create(LOCAL_SKILL))
        .unwrap();
    assert_eq!(written.name, "redirect-checks");
    assert_eq!(written.local_revision, 1);
    let after = service.status().await.unwrap();
    assert_eq!(after.digest, before.digest);
    assert_eq!(after.version, before.version);
    assert!(!after.version.ends_with("-dirty"));
    assert!(
        after
            .skills
            .iter()
            .all(|skill| skill.name != "redirect-checks")
    );
    assert!(
        service
            .catalog()
            .unwrap()
            .iter()
            .all(|skill| skill.name != "redirect-checks")
    );
    assert!(
        dir.path()
            .join("data/skills-local/redirect-checks/SKILL.md")
            .exists()
    );
    assert!(!dir.path().join("library/skills/redirect-checks").exists());

    let route = service
        .route(&[SkillDelivery::McpSkillServer], None)
        .unwrap();
    assert!(!route.limited);
    let allowed = service.tool_selection(&route).unwrap();
    assert!(
        allowed.contains(&"redirect-checks".to_owned()),
        "{allowed:?}"
    );
    assert!(allowed.contains(&"how".to_owned()), "{allowed:?}");
    let found = service.search("redirect returnTo", &allowed).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["name"], "redirect-checks");
    let text = service.load("redirect-checks", None, &allowed).unwrap();
    assert!(text.contains("Read this before changing how a redirect is followed."));
    assert!(text.contains("local_revision: 1"), "{text}");
    // Outside the selection the tools do not answer for it.
    let only_how = vec!["how".to_owned()];
    assert!(service.load("redirect-checks", None, &only_how).is_err());
    assert!(service.search("redirect", &only_how).unwrap().is_empty());
}

#[tokio::test]
async fn a_limited_profile_does_not_get_a_local_skill() {
    let (_dir, service) = fixture().await;
    service
        .write_local_skill(LocalSkillWrite::create(LOCAL_SKILL))
        .unwrap();
    let limited = SkillRoute {
        native: false,
        selection: vec!["how".to_owned()],
        limited: true,
    };
    assert_eq!(service.tool_selection(&limited).unwrap(), ["how"]);
}

#[tokio::test]
async fn a_native_default_run_gets_a_plain_copy_of_each_local_skill() {
    let (dir, service) = fixture().await;
    seed_local(&dir, "redirect-checks", LOCAL_SKILL);
    let release_notes =
        "---\nname: release-notes\ndescription: \"Write release notes.\"\n---\n\n# Release notes\n";
    seed_local(&dir, "release-notes", release_notes);
    let view = dir.path().join("runs/run-1/skills-local-view");
    assert!(service.local_view(&native_route(), &view).unwrap());
    let copied = files(&view);
    let paths: Vec<&Path> = copied.iter().map(|(path, _)| path.as_path()).collect();
    assert_eq!(
        paths,
        [
            Path::new(".claude/skills/redirect-checks/SKILL.md"),
            Path::new(".claude/skills/release-notes/SKILL.md"),
        ]
    );
    assert_eq!(copied[0].1, LOCAL_SKILL.as_bytes().to_vec());
    assert_eq!(copied[1].1, release_notes.as_bytes().to_vec());
    for name in ["redirect-checks", "release-notes"] {
        let copy = view.join(".claude/skills").join(name).join("SKILL.md");
        let kind = std::fs::symlink_metadata(&copy).unwrap().file_type();
        assert!(kind.is_file(), "{name}");
        assert!(!kind.is_symlink(), "{name}");
    }
    // The copy is the run's: changing it never reaches the device area.
    std::fs::write(
        view.join(".claude/skills/redirect-checks/SKILL.md"),
        "changed",
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(
            dir.path()
                .join("data/skills-local/redirect-checks/SKILL.md")
        )
        .unwrap(),
        LOCAL_SKILL
    );
}

#[tokio::test]
async fn a_non_native_or_limited_route_gets_no_local_view() {
    let (dir, service) = fixture().await;
    seed_local(&dir, "redirect-checks", LOCAL_SKILL);
    let view = dir.path().join("runs/run-2/skills-local-view");
    let non_native = SkillRoute {
        native: false,
        ..native_route()
    };
    assert!(!service.local_view(&non_native, &view).unwrap());
    assert!(!view.exists());
    let limited = SkillRoute {
        native: true,
        limited: true,
        ..native_route()
    };
    assert!(!service.local_view(&limited, &view).unwrap());
    assert!(!view.exists());
}

#[tokio::test]
async fn a_local_skill_the_library_names_is_not_copied() {
    let (dir, service) = fixture().await;
    seed_local(
        &dir,
        "how",
        "---\nname: how\ndescription: \"A local copy.\"\n---\n\n# Local how\n",
    );
    seed_local(&dir, "redirect-checks", LOCAL_SKILL);
    let view = dir.path().join("runs/run-3/skills-local-view");
    assert!(service.local_view(&native_route(), &view).unwrap());
    assert!(!view.join(".claude/skills/how").exists());
    assert!(
        view.join(".claude/skills/redirect-checks/SKILL.md")
            .is_file()
    );
}

#[tokio::test]
async fn an_oversize_or_secret_local_skill_is_left_out_while_a_good_one_is_copied() {
    let (dir, service) = fixture().await;
    let big = format!(
        "---\nname: big\ndescription: \"A big one.\"\n---\n{}",
        "x".repeat(MAX_SKILL_BYTES)
    );
    seed_local(&dir, "big", &big);
    let leaky = "---\nname: leaky\ndescription: \"A leaky one.\"\n---\n\nTOKEN: ghp_0123456789abcdefghijklmnopqrstuvwxyz\n";
    seed_local(&dir, "leaky", leaky);
    seed_local(&dir, "redirect-checks", LOCAL_SKILL);
    let view = dir.path().join("runs/run-4/skills-local-view");
    assert!(service.local_view(&native_route(), &view).unwrap());
    let copied = files(&view);
    assert_eq!(copied.len(), 1, "{copied:?}");
    assert_eq!(
        copied[0].0.as_path(),
        Path::new(".claude/skills/redirect-checks/SKILL.md")
    );
    assert_eq!(copied[0].1, LOCAL_SKILL.as_bytes().to_vec());
}

#[tokio::test]
async fn each_local_view_answers_the_current_device_area() {
    let (dir, service) = fixture().await;
    seed_local(&dir, "redirect-checks", LOCAL_SKILL);
    let view = dir.path().join("runs/run-5/skills-local-view");
    assert!(service.local_view(&native_route(), &view).unwrap());
    assert!(
        view.join(".claude/skills/redirect-checks/SKILL.md")
            .is_file()
    );
    // The local skill goes away and another appears: the next run's copy holds only
    // what the device holds now, with no stale file left behind.
    std::fs::remove_dir_all(dir.path().join("data/skills-local/redirect-checks")).unwrap();
    let release_notes =
        "---\nname: release-notes\ndescription: \"Write release notes.\"\n---\n\n# Release notes\n";
    seed_local(&dir, "release-notes", release_notes);
    assert!(service.local_view(&native_route(), &view).unwrap());
    assert!(!view.join(".claude/skills/redirect-checks").exists());
    assert!(view.join(".claude/skills/release-notes/SKILL.md").is_file());
    // No local skill left: no copy, and the folder is gone.
    std::fs::remove_dir_all(dir.path().join("data/skills-local/release-notes")).unwrap();
    assert!(!service.local_view(&native_route(), &view).unwrap());
    assert!(!view.exists());
}

#[tokio::test]
async fn a_local_skill_cannot_shadow_a_library_skill() {
    let (dir, service) = fixture().await;
    let error = service
        .write_local_skill(LocalSkillWrite::create(
            "---\nname: how\ndescription: \"Mine now\"\n---\n",
        ))
        .unwrap_err();
    assert_eq!(error.code(), "name_taken", "{error}");
    assert_eq!(error.status(), 409);
    assert!(!dir.path().join("data/skills-local/how").exists());
    let allowed = vec!["how".to_owned()];
    assert!(
        service
            .load("how", None, &allowed)
            .unwrap()
            .contains("# how")
    );
}

#[tokio::test]
async fn a_local_write_leaves_the_library_and_a_target_repository_untouched() {
    let (dir, service) = fixture().await;
    let library = dir.path().join("library");
    let target = library.join("repo/app");
    std::fs::create_dir_all(target.join("src")).unwrap();
    std::fs::write(target.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(target.join("AGENTS.md"), "target rules\n").unwrap();
    let before_library = files(&library);
    let before_target = files(&target);
    let skill = service
        .write_local_skill(LocalSkillWrite::create(LOCAL_SKILL))
        .unwrap();
    service
        .write_local_skill(LocalSkillWrite::edit(
            "redirect-checks",
            LOCAL_SKILL,
            skill.local_revision,
        ))
        .unwrap();
    assert_eq!(files(&library), before_library);
    assert_eq!(files(&target), before_target);
    assert!(!target.join("skills-local").exists());
}

#[tokio::test]
async fn a_library_skill_added_later_wins_over_the_local_one() {
    let (dir, service) = fixture().await;
    service
        .write_local_skill(LocalSkillWrite::create(LOCAL_SKILL))
        .unwrap();
    // The library gains the same name after the local skill was written.
    let root = dir.path().join("library");
    std::fs::create_dir_all(root.join("skills/redirect-checks")).unwrap();
    std::fs::write(
        root.join("skills/redirect-checks/SKILL.md"),
        "---\nname: redirect-checks\ndescription: \"The library one.\"\n---\n\n# Library checks\n",
    )
    .unwrap();
    let catalog_path = root.join("skills/catalog.json");
    let mut catalog: Value =
        serde_json::from_str(&std::fs::read_to_string(&catalog_path).unwrap()).unwrap();
    catalog["skills"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "name": "redirect-checks", "category": "Engineering practice" }));
    std::fs::write(&catalog_path, serde_json::to_string(&catalog).unwrap()).unwrap();

    let route = service
        .route(&[SkillDelivery::McpSkillServer], None)
        .unwrap();
    let allowed = service.tool_selection(&route).unwrap();
    assert_eq!(
        allowed
            .iter()
            .filter(|name| name.as_str() == "redirect-checks")
            .count(),
        1,
        "{allowed:?}"
    );
    let text = service.load("redirect-checks", None, &allowed).unwrap();
    assert!(text.contains("# Library checks"), "{text}");
    assert!(!text.contains("Read this before changing"));
    let found = service.search("redirect", &allowed).unwrap();
    let entries: Vec<&Value> = found
        .iter()
        .filter(|entry| entry.get("name").and_then(Value::as_str) == Some("redirect-checks"))
        .collect();
    assert_eq!(entries.len(), 1, "{found:?}");
    assert_eq!(
        entries[0].get("description").and_then(Value::as_str),
        Some("The library one.")
    );
}

#[tokio::test]
async fn a_library_skill_that_is_off_by_default_is_not_switched_on_by_a_local_one() {
    let (dir, service) = fixture().await;
    let local = "---\nname: social-checks\ndescription: \"A local one.\"\n---\n\n# Local\n";
    service
        .write_local_skill(LocalSkillWrite::create(local))
        .unwrap();
    // The library gains the same name in a category the default selection leaves out.
    let root = dir.path().join("library");
    std::fs::create_dir_all(root.join("skills/social-checks")).unwrap();
    std::fs::write(root.join("skills/social-checks/SKILL.md"), local).unwrap();
    let catalog_path = root.join("skills/catalog.json");
    let mut catalog: Value =
        serde_json::from_str(&std::fs::read_to_string(&catalog_path).unwrap()).unwrap();
    catalog["skills"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "name": "social-checks", "category": "Social" }));
    std::fs::write(&catalog_path, serde_json::to_string(&catalog).unwrap()).unwrap();

    let route = service
        .route(&[SkillDelivery::McpSkillServer], None)
        .unwrap();
    let allowed = service.tool_selection(&route).unwrap();
    assert!(
        !allowed.contains(&"social-checks".to_owned()),
        "{allowed:?}"
    );
}

#[tokio::test]
async fn a_damaged_skills_local_area_does_not_fail_the_run_selection() {
    let (dir, service) = fixture().await;
    // A plain file where the area folder belongs makes reading the area fail.
    let broken = dir.path().join("broken-data");
    std::fs::write(&broken, b"not a folder").unwrap();
    let broken = SkillService::new(service.store.clone(), service.workspace.clone(), broken);
    let route = broken
        .route(&[SkillDelivery::McpSkillServer], None)
        .unwrap();
    assert_eq!(broken.tool_selection(&route).unwrap(), route.selection);
}

#[tokio::test]
async fn a_damaged_skills_local_area_does_not_fail_skill_search() {
    let (dir, service) = fixture().await;
    let broken = dir.path().join("broken-search-data");
    std::fs::write(&broken, b"not a folder").unwrap();
    let broken = SkillService::new(service.store.clone(), service.workspace.clone(), broken);
    let route = broken
        .route(&[SkillDelivery::McpSkillServer], None)
        .unwrap();
    // The local area cannot be read, so the library results are still served.
    let found = broken.search("trace", &route.selection).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["name"], "how");
    assert!(
        broken
            .search("redirect", &route.selection)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn library_assets_over_64kib_load_via_load_and_load_for_run_while_device_keeps_cap() {
    use crate::app::{Core, CoreConfig};
    use crate::crew::fixtures::{ThreadSeed, admit_run, project, thread};
    use crate::governance::approvals::RunScope;
    use orbyn_contracts::PermissionMode;

    let dir = TempDir::new();
    let root = library(&dir.path().join("library"));
    let core = Core::open(CoreConfig::new(dir.path().join("data"), "u".into())).unwrap();
    let setup = WorkspaceSetup {
        url: None,
        adopt_path: Some(root.to_string_lossy().into_owned()),
    };
    core.workspace.setup(setup).await.unwrap();
    let pad = "x".repeat(MAX_SKILL_BYTES + 4096);
    let body = format!("---\nname: how\ndescription: \"Trace\"\n---\n{pad}");
    std::fs::write(root.join("skills/how/SKILL.md"), &body).unwrap();
    std::fs::create_dir_all(root.join("skills/how/references")).unwrap();
    std::fs::write(root.join("skills/how/references/large.md"), &pad).unwrap();
    let allowed = vec!["how".to_owned(), "big-device".to_owned()];
    let ppath = dir.path().to_str().unwrap();
    let p = project(&core, ppath, "p", false);
    core.store.trust_project(&p.id, "test").unwrap();
    let t = thread(&core, ThreadSeed::new(&p.id, "t", "codex", ppath));
    let r = admit_run(&core, &t.id, "hi", "person");
    let scope = RunScope {
        run_id: r.id,
        thread_id: t.id,
        project_id: p.id,
        engine: "codex".into(),
        family: "codex".into(),
        write_scope: None,
        mode: PermissionMode::Supervised,
    };
    for (file, expected) in [(None, body.len()), (Some("references/large.md"), pad.len())] {
        let loaded = core.skills.load("how", file, &allowed).unwrap();
        let served = core
            .skills
            .load_for_run(&scope, "how", file, None, &allowed)
            .await
            .unwrap();
        assert!(loaded.len() == expected && served.original_bytes == expected as u64);
    }
    let big_dev = format!("---\nname: big-device\ndescription: \"Big\"\n---\n{pad}");
    seed_local(&dir, "big-device", &big_dev);
    assert!(core.skills.load("big-device", None, &allowed).is_err());

    let unconfigured_dir = TempDir::new();
    let mut cfg = CoreConfig::new(
        unconfigured_dir.path().join("data"),
        "http://127.0.0.1:1".into(),
    );
    cfg.engines.lookup_latest = false;
    let empty_status = Core::open(cfg).unwrap().skills.status().await.unwrap();
    assert!(empty_status.source.is_none() && empty_status.skills.is_empty());
}
