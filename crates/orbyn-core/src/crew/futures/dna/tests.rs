use std::{fs, sync::Arc};

use super::*;
use crate::{
    project::workspace::Workspace,
    store::Store,
    testing::{TempDir, library},
};
use orbyn_contracts::{FuturesFixture, SkillProfile, WorkspaceSetup};

async fn setup() -> (TempDir, Arc<Store>, SkillService) {
    let dir = TempDir::new();
    let root = library(&dir.path().join("library"));
    let data = dir.path().join("data");
    fs::create_dir_all(&data).unwrap();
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
    let skills = SkillService::new(store.clone(), workspace, data);
    (dir, store, skills)
}

fn operation() -> FuturesOperation {
    FuturesOperation::Paradox {
        fixture: FuturesFixture::Theme,
    }
}

fn row<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|skill| skill["name"] == name)
        .unwrap()
}

#[tokio::test]
async fn inventory_detects_added_and_edited_skills_without_persisting_prose() {
    let (dir, _store, service) = setup().await;
    let empty = BTreeMap::new();
    let inspect = || {
        inventory(
            &service,
            &operation(),
            DEFAULT_PROFILE,
            &[SkillDelivery::McpSkillServer],
            None,
            &empty,
        )
    };
    let initial = inspect();
    assert_eq!(initial, inspect());
    assert_eq!(initial["catalogCount"], 2);
    assert_eq!(row(&initial, "how")["state"], "selected");
    assert_eq!(row(&initial, "how")["read"], "unobserved");
    assert_eq!(row(&initial, "social-content")["state"], "explicitOnly");
    assert_eq!(
        row(&initial, "orbyn-webapp-testing")["state"],
        "unavailable"
    );
    let root = dir.path().join("library/skills");
    let extra = root.join("orbyn-webapp-testing");
    fs::create_dir_all(&extra).unwrap();
    fs::write(
        extra.join("SKILL.md"),
        "---\nname: orbyn-webapp-testing\ndescription: Test a change\n---\n",
    )
    .unwrap();
    let path = root.join("catalog.json");
    let mut catalog: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    catalog["skills"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"orbyn-webapp-testing","category":"Engineering practice"}));
    fs::write(path, serde_json::to_vec(&catalog).unwrap()).unwrap();
    let added = inspect();
    assert_eq!(added["catalogCount"], 3);
    assert_eq!(row(&added, "orbyn-webapp-testing")["state"], "selected");
    fs::write(
        root.join("how/SKILL.md"),
        "---\nname: how\ndescription: Trace\n---\nprivate fixture text\n",
    )
    .unwrap();
    let edited = inspect();
    assert_ne!(
        row(&added, "how")["revision"],
        row(&edited, "how")["revision"]
    );
    assert!(!edited.to_string().contains("private fixture text"));
    assert_eq!(edited, inspect());
}

#[tokio::test]
async fn a_missing_or_restricted_profile_never_falls_back_to_the_default() {
    let (_dir, store, service) = setup().await;
    let empty = BTreeMap::new();
    let inspect = || {
        inventory(
            &service,
            &operation(),
            "limited",
            &[SkillDelivery::McpSkillServer],
            None,
            &empty,
        )
    };
    let missing = inspect();
    assert_eq!(missing["available"], false);
    assert_eq!(missing["delivery"], "unavailable");
    assert_eq!(row(&missing, "how")["state"], "unavailable");
    store
        .save_profile(&SkillProfile {
            id: "limited".into(),
            name: "Limited".into(),
            skills: vec!["social-content".into()],
        })
        .unwrap();
    let limited = inspect();
    let excluded = row(&limited, "how");
    assert_eq!(excluded["state"], "explicitOnly");
    assert_eq!(excluded["delivery"], "unavailable");
    assert!(excluded["revision"].is_null());
    assert!(excluded["check"].is_string());
    assert_eq!(row(&limited, "social-content")["state"], "eligible");
}

#[tokio::test]
async fn route_follows_host_links_and_falls_back_to_tools() {
    let (dir, _store, service) = setup().await;
    let capabilities = [
        SkillDelivery::NativeSkillRoot,
        SkillDelivery::McpSkillServer,
    ];
    let empty = BTreeMap::new();
    let inspect = || {
        inventory(
            &service,
            &operation(),
            DEFAULT_PROFILE,
            &capabilities,
            None,
            &empty,
        )
    };
    #[cfg(unix)]
    assert_eq!(inspect()["delivery"], "native");
    fs::write(
        dir.path().join("library/.agents/skills/broken"),
        "not a link",
    )
    .unwrap();
    assert_eq!(inspect()["delivery"], "tool");
    assert_eq!(
        delivery(false, &[SkillDelivery::PromptBootstrap]),
        "bootstrap"
    );
    assert_eq!(delivery(false, &[]), "unavailable");
}

#[tokio::test]
async fn a_thread_adds_only_its_own_changed_layers_and_never_persists_paths() {
    use crate::{CoreConfig, crew::fixtures, store::Snapshot};

    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Core::open(config).unwrap();
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "Local", false);
    core.store.trust_project(&project.id, "test").unwrap();
    let seed = || fixtures::ThreadSeed::new(&project.id, "Settings", "codex", &project.path);
    let first = fixtures::thread(&core, seed());
    let second = fixtures::thread(&core, seed());
    let operation = FuturesOperation::Combine {
        fixture: FuturesFixture::Notifications,
        behaviors: vec![
            orbyn_contracts::FuturesBehavior::ExplicitOverride,
            orbyn_contracts::FuturesBehavior::OfflineAccess,
        ],
    };
    let inspect = |id: &str| resolve(&core, &project.id, &operation, Some(id));
    let run = fixtures::admit_run(&core, &first.id, "Revise copy", "person");
    let record = |name: &str| {
        core.store
            .record_change(&run.id, name, Snapshot::Absent, false, (10, 1024))
            .unwrap();
        core.store
            .record_change(&run.id, name, Snapshot::Stored(vec![1]), true, (10, 1024))
            .unwrap();
    };
    record("docs/private-copy.md");
    let copy = inspect(&first.id);
    assert!(copy["changeChecks"]["orbyn-content-design"].is_string());
    assert!(copy["changeChecks"]["orbyn-data-migration"].is_null());
    assert_eq!(copy["changedFileCount"], 1);
    record("db/migrations/private-name.sql");
    let persistence = inspect(&first.id);
    assert_eq!(persistence["changedFileCount"], 2);
    assert!(persistence["changeChecks"]["orbyn-data-migration"].is_string());
    assert!(!persistence.to_string().contains("private-"));
    assert_eq!(inspect(&second.id)["changeChecks"], json!({}));
    assert_ne!(copy, persistence);
}

#[test]
fn dna_uses_shared_manifest_obligations_for_all_operations_and_changes() {
    use crate::crew::skills::{all_skills, lookup_skill};
    use orbyn_contracts::{FuturesBehavior, FuturesFixture};

    assert_eq!(all_skills().count(), 50);
    let operations = [
        FuturesOperation::Paradox {
            fixture: FuturesFixture::Theme,
        },
        FuturesOperation::Rehearse {
            fixture: FuturesFixture::Notifications,
        },
        FuturesOperation::Combine {
            fixture: FuturesFixture::Theme,
            behaviors: vec![
                FuturesBehavior::ExplicitOverride,
                FuturesBehavior::OfflineAccess,
            ],
        },
        FuturesOperation::Stress {
            fixture: FuturesFixture::Permissions,
        },
    ];
    for operation in operations {
        let rows = obligations(&operation);
        assert!(!rows.is_empty(), "{operation:?}");
        for (name, check) in rows {
            let spec = lookup_skill(name).expect("obligation names a manifest skill");
            assert!(
                spec.obligations.contains(&check),
                "{name} check must come from the manifest: {check}"
            );
        }
    }
    let changed = changed_obligations(&[
        "src/mcp/server.rs".into(),
        "docs/readme.md".into(),
        ".github/workflows/ci.yml".into(),
    ]);
    for (name, check) in &changed {
        let spec = lookup_skill(name).expect("changed obligation names a manifest skill");
        assert!(spec.obligations.contains(check), "{name}: {check}");
    }
    assert!(changed.contains_key("orbyn-mcp-builder"));
    assert!(changed.contains_key("orbyn-content-design"));
    assert!(changed.contains_key("orbyn-ci-design"));
}
