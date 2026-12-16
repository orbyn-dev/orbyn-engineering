use std::path::{Path, PathBuf};

use orbyn_contracts::EngineTier;

use super::super::commands::command_folders_for_pi;
use crate::app::Core;
use crate::testing::TempDir;

#[test]
fn pi_command_folders_gate_checkout_prompts_on_trust() {
    let checkout = Path::new("/repo");
    let agent = PathBuf::from("/people/ana/.pi/agent");
    assert_eq!(
        command_folders_for_pi(checkout, true, Some(agent.clone())),
        vec![
            PathBuf::from("/repo/.pi/prompts"),
            PathBuf::from("/people/ana/.pi/agent/prompts"),
        ]
    );
    assert_eq!(
        command_folders_for_pi(checkout, false, Some(agent)),
        vec![PathBuf::from("/people/ana/.pi/agent/prompts")]
    );
    assert!(command_folders_for_pi(checkout, false, None).is_empty());
}

fn write_pi_skill(root: &Path, name: &str, description: &str) {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\n"),
    )
    .unwrap();
}

async fn pi_composer_fixture(trusted: bool) -> (TempDir, Core, String, PathBuf) {
    let dir = TempDir::new();
    let lib = crate::testing::library(&dir.path().join("library"));
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let mut config = crate::app::CoreConfig::new(data, "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.engine_host = crate::agents::driver::host::HostConfig::from_env(
        Some("/nonexistent/orbyn-engine-host".into()),
        Some("0"),
    )
    .map(|host| host.with_pi(Some("1")));
    let core = Core::open(config).unwrap();
    if core.engines.driver("pi").is_err() {
        core.store
            .save_custom_engine(
                &orbyn_contracts::CustomEngine {
                    id: "pi".into(),
                    name: "Pi".into(),
                    tier: EngineTier::Acp,
                    target: "pi".into(),
                    args: Vec::new(),
                },
                "t",
            )
            .unwrap();
    }
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(lib.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let checkout = dir.path().join("checkout");
    std::fs::create_dir_all(&checkout).unwrap();
    let project = core
        .store
        .add_project(crate::store::NewProject {
            path: &checkout.to_string_lossy(),
            name: "checkout",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    if trusted {
        core.store.trust_project(&project.id, "t").unwrap();
    }
    let thread = core
        .store
        .create_thread(crate::store::NewThread {
            project_id: project.id,
            title: "pi-thread".into(),
            engine: "pi".into(),
            model: None,
            cwd: checkout.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    (dir, core, thread.id, checkout)
}

fn seed_pi_checkout_assets(checkout: &Path) {
    // Collides with library skill `how`; library must win without duplicating.
    write_pi_skill(&checkout.join(".pi/skills"), "how", "Repo pi shadow");
    write_pi_skill(
        &checkout.join(".pi/skills"),
        "i48-shared-skill",
        "From repo pi",
    );
    write_pi_skill(
        &checkout.join(".agents/skills"),
        "i48-shared-skill",
        "From repo agents",
    );
    write_pi_skill(
        &checkout.join(".agents/skills"),
        "i48-agent-skill",
        "Only in repo agents",
    );
    let prompts = checkout.join(".pi/prompts");
    std::fs::create_dir_all(&prompts).unwrap();
    std::fs::write(
        prompts.join("i48-review.md"),
        "---\ndescription: Review staged diff\n---\nReview the diff.\n",
    )
    .unwrap();
}

#[tokio::test]
async fn pi_thread_offers_compact_prompts_and_deduped_skills_when_trusted() {
    let (_dir, core, thread, checkout) = pi_composer_fixture(true).await;
    seed_pi_checkout_assets(&checkout);

    let all_mentions = core.mentions(&thread, "").await.unwrap();
    assert_eq!(
        all_mentions
            .skills
            .iter()
            .filter(|name| name.as_str() == "how")
            .count(),
        1,
        "{all_mentions:?}"
    );
    assert_eq!(
        all_mentions
            .skills
            .iter()
            .filter(|name| name.as_str() == "i48-shared-skill")
            .count(),
        1,
        "{all_mentions:?}"
    );
    assert!(
        all_mentions.skills.contains(&"i48-agent-skill".to_owned()),
        "{all_mentions:?}"
    );

    let filtered = core.mentions(&thread, "i48-agent").await.unwrap();
    assert_eq!(filtered.skills, ["i48-agent-skill"]);

    let commands_no_skills = core.slash_commands(&thread, false).await.unwrap();
    assert!(
        commands_no_skills
            .iter()
            .any(|c| c.name == "compact" && c.source == "orbyn"),
        "{commands_no_skills:?}"
    );
    assert!(
        !commands_no_skills.iter().any(|c| c.name == "goal"),
        "{commands_no_skills:?}"
    );
    assert!(
        commands_no_skills.iter().any(|c| c.name == "i48-review"
            && c.source == "engine"
            && c.description == "Review staged diff"),
        "{commands_no_skills:?}"
    );
    assert!(
        !commands_no_skills.iter().any(|c| c.source == "skill"),
        "{commands_no_skills:?}"
    );

    let commands_with_skills = core.slash_commands(&thread, true).await.unwrap();
    let how: Vec<_> = commands_with_skills
        .iter()
        .filter(|c| c.name == "how")
        .collect();
    assert_eq!(how.len(), 1, "{how:?}");
    assert_eq!(how[0].description, "Library skill");
    assert_eq!(how[0].source, "skill");

    let shared: Vec<_> = commands_with_skills
        .iter()
        .filter(|c| c.name == "i48-shared-skill")
        .collect();
    assert_eq!(shared.len(), 1, "{shared:?}");
    assert_eq!(shared[0].description, "From repo pi");
    assert_eq!(shared[0].source, "skill");

    assert!(
        commands_with_skills
            .iter()
            .any(|c| c.name == "i48-agent-skill"
                && c.source == "skill"
                && c.description == "Only in repo agents"),
        "{commands_with_skills:?}"
    );
}

#[tokio::test]
async fn pi_thread_in_untrusted_checkout_omits_repo_skills_and_prompts() {
    let (_dir, core, thread, checkout) = pi_composer_fixture(false).await;
    seed_pi_checkout_assets(&checkout);

    let mentions = core.mentions(&thread, "").await.unwrap();
    assert!(mentions.skills.contains(&"how".to_owned()), "{mentions:?}");
    assert!(
        !mentions.skills.contains(&"i48-shared-skill".to_owned()),
        "{mentions:?}"
    );
    assert!(
        !mentions.skills.contains(&"i48-agent-skill".to_owned()),
        "{mentions:?}"
    );

    let commands = core.slash_commands(&thread, true).await.unwrap();
    assert!(
        commands
            .iter()
            .any(|c| c.name == "compact" && c.source == "orbyn"),
        "{commands:?}"
    );
    assert!(
        commands
            .iter()
            .any(|c| c.name == "how" && c.source == "skill"),
        "{commands:?}"
    );
    assert!(
        !commands.iter().any(|c| c.name == "i48-review"),
        "{commands:?}"
    );
    assert!(
        !commands.iter().any(|c| c.name == "i48-shared-skill"),
        "{commands:?}"
    );
    assert!(
        !commands.iter().any(|c| c.name == "i48-agent-skill"),
        "{commands:?}"
    );
}

#[tokio::test]
async fn slash_commands_advertise_compact_by_engine_family_and_commands() {
    let dir = TempDir::new();
    let lib = crate::testing::library(&dir.path().join("library"));
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let mut config = crate::app::CoreConfig::new(data, "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "/nonexistent/claude".into();
    config.engines.codex_program = "/nonexistent/codex".into();
    config.engines.engine_host = None;
    let core = Core::open(config).unwrap();
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(lib.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let checkout = dir.path().join("checkout");
    std::fs::create_dir_all(&checkout).unwrap();
    let project = core
        .store
        .add_project(crate::store::NewProject {
            path: &checkout.to_string_lossy(),
            name: "checkout",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();

    for id in ["pi", "kiro", "muse", "cursor", "opencode", "fx"] {
        core.store
            .save_custom_engine(
                &orbyn_contracts::CustomEngine {
                    id: id.into(),
                    name: id.into(),
                    tier: EngineTier::Acp,
                    target: format!("/nonexistent/{id}"),
                    args: Vec::new(),
                },
                "t",
            )
            .unwrap();
    }
    let instances = vec![
        orbyn_contracts::ProviderInstance {
            id: "kiro-inst".into(),
            driver: "kiro".into(),
            name: Some("Kiro Inst".into()),
            accent: None,
            enabled: true,
            program: Some("/nonexistent/kiro-inst".into()),
            args: Vec::new(),
            auto_compact_window: None,
            ..Default::default()
        },
        orbyn_contracts::ProviderInstance {
            id: "fx-inst".into(),
            driver: "fx".into(),
            name: Some("FX Inst".into()),
            accent: None,
            enabled: true,
            program: Some("/nonexistent/fx-inst".into()),
            args: Vec::new(),
            auto_compact_window: None,
            ..Default::default()
        },
    ];
    core.store
        .set_setting(
            "pref:provider_instances",
            &serde_json::to_string(&instances).unwrap(),
        )
        .unwrap();

    let make_thread = |engine: &str| {
        core.store
            .create_thread(crate::store::NewThread {
                project_id: project.id.clone(),
                title: engine.into(),
                engine: engine.into(),
                model: None,
                cwd: checkout.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap()
            .id
    };

    // Native and hosted-compact families advertise `compact` with source `"orbyn"`.
    for engine in [
        "claude",
        "codex",
        "pi",
        "kiro",
        "kiro-inst",
        "muse",
        "cursor",
    ] {
        let tid = make_thread(engine);
        let commands = core.slash_commands(&tid, false).await.unwrap();
        assert!(
            commands
                .iter()
                .any(|c| c.name == "compact" && c.source == "orbyn"),
            "expected compact for {engine}: {commands:?}"
        );
    }

    // Generic ACP (opencode) omits `compact` unless engine_commands provides it.
    let opencode_tid = make_thread("opencode");
    let commands = core.slash_commands(&opencode_tid, false).await.unwrap();
    assert!(
        !commands.iter().any(|c| c.name == "compact"),
        "unexpected compact for opencode without command: {commands:?}"
    );
    core.store
        .set_engine_commands("opencode", &[("compact".into(), "Compact session".into())])
        .unwrap();
    let commands = core.slash_commands(&opencode_tid, false).await.unwrap();
    assert!(
        commands
            .iter()
            .any(|c| c.name == "compact" && c.source == "engine"),
        "expected compact for opencode when engine advertises it: {commands:?}"
    );

    // `fx` and its instances never advertise `compact`, even when in engine_commands.
    for engine in ["fx", "fx-inst"] {
        core.store
            .set_engine_commands(
                engine,
                &[
                    ("compact".into(), "Broken compact".into()),
                    ("status".into(), "Show status".into()),
                ],
            )
            .unwrap();
        let tid = make_thread(engine);
        let commands = core.slash_commands(&tid, false).await.unwrap();
        assert!(
            !commands.iter().any(|c| c.name == "compact"),
            "unexpected compact for {engine}: {commands:?}"
        );
        assert!(
            commands.iter().any(|c| c.name == "status"),
            "other commands remain for {engine}: {commands:?}"
        );
    }
}
