use std::sync::Arc;

use orbyn_contracts::{
    CustomEngine, EngineCapabilities, EngineStatus, EngineTier, PermissionMode, ProviderGroup,
    ProviderLabel,
};

use super::install::install_plan_for;
use super::known::known_engine;
use super::vendor_pages::vendor_page;
use super::{EngineConfig, EngineManager};
use crate::agents::permission_modes::offered;
use crate::agents::provider_list;
use crate::host::terminal::TerminalManager;
use crate::store::Store;
use crate::testing::TempDir;

fn manager(dir: &TempDir) -> EngineManager {
    let config = EngineConfig {
        lookup_latest: false,
        ..EngineConfig::default()
    };
    EngineManager::new(
        Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap()),
        Arc::new(TerminalManager::default()),
        reqwest::Client::new(),
        config,
    )
}

#[test]
fn gemini_metadata_modes_install_and_vendor_page_match_contract() {
    let gemini = known_engine("gemini").expect("gemini in KNOWN_ENGINES");
    assert_eq!(gemini.id, "gemini");
    assert_eq!(gemini.name, "Gemini");
    assert_eq!(gemini.programs, ["gemini"]);
    assert_eq!(gemini.args, ["--acp"]);
    assert!(gemini.env.is_empty());
    assert!(gemini.asks);
    assert!(gemini.not_from.is_empty());

    assert_eq!(
        offered("gemini"),
        vec![
            PermissionMode::Supervised,
            PermissionMode::AutoEdits,
            PermissionMode::FullAccess,
        ]
    );

    let page = vendor_page("gemini").expect("gemini vendor page");
    assert_eq!(page.url, "https://geminicli.com/docs/");
    assert_eq!(page.domain, "geminicli.com");

    for windows in [false, true] {
        let plan = install_plan_for("gemini", windows).expect("gemini install plan");
        assert_eq!(plan.program, "npm");
        assert_eq!(
            plan.args,
            ["install", "-g", "--ignore-scripts", "@google/gemini-cli"]
        );
        assert_eq!(
            plan.display_command,
            "npm install -g --ignore-scripts @google/gemini-cli"
        );
    }
}

#[test]
fn gemini_provider_list_row_is_own_row_openable_and_has_acp_note() {
    let status: EngineStatus = serde_json::from_value(serde_json::json!({
        "id": "gemini",
        "name": "Gemini",
        "tier": "acp",
        "capabilities": EngineCapabilities {
            streaming: true,
            approvals: true,
            resume: true,
            mcp: true,
            sandbox: false,
            managed: true,
            skill_delivery: Vec::new(),
            goal_control: false,
            decline_feedback: false,
            permission_modes: offered("gemini"),
        },
        "installed": true,
        "path": "/usr/local/bin/gemini",
        "version": null,
        "auth": "not_applicable",
        "installer": "unknown",
        "latest": null,
        "support": "unknown",
        "compatibility": null,
        "update_command": null,
        "manual_hint": null,
        "sign_in_command": null,
        "updating": false,
        "problem": null
    }))
    .unwrap();

    let listed = provider_list::list(&[status], &[], &[]);
    let entry = listed
        .providers
        .iter()
        .find(|entry| entry.id == "gemini")
        .expect("gemini row");
    assert_eq!(entry.group, ProviderGroup::Found);
    assert_eq!(entry.labels, [ProviderLabel::NotVerified]);
    assert!(entry.registered);
    assert!(entry.openable);
    assert_eq!(
        entry.note.as_deref(),
        Some("Starts over ACP (--acp). Sign in directly with Gemini CLI if prompted.")
    );
}

#[tokio::test]
async fn gemini_probe_status_reads_version_from_cli_flag() {
    let dir = TempDir::new();
    let script = dir.path().join(if cfg!(windows) {
        "gemini.cmd"
    } else {
        "gemini"
    });
    #[cfg(windows)]
    {
        let node = crate::host::process::resolve("node").expect("Node.js for fake gemini shim");
        std::fs::copy(node.program, dir.path().join("node.exe")).unwrap();
        std::fs::create_dir_all(dir.path().join("node_modules/gemini")).unwrap();
        std::fs::write(
            &script,
            "@echo off\r\n\"%~dp0\\node.exe\" \"%~dp0\\node_modules\\gemini\\cli.js\" %*\r\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("node_modules/gemini/cli.js"),
            "if (process.argv[2] !== '--version') process.exit(1); console.log('0.20.0')",
        )
        .unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(
            &script,
            "#!/bin/sh\n[ \"$1\" = --version ] || exit 1\necho 0.20.0\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let engines = manager(&dir);
    let driver = engines
        .custom_driver_for(
            CustomEngine {
                id: "gemini".into(),
                name: "Gemini".into(),
                tier: EngineTier::Acp,
                target: script.to_string_lossy().into_owned(),
                args: vec!["--acp".into()],
            },
            "gemini",
        )
        .unwrap();
    let status = engines.status_of(driver.as_ref(), false).await;
    assert_eq!(status.id, "gemini");
    assert_eq!(status.version.as_deref(), Some("0.20.0"));
}

#[test]
fn all_drivers_skips_duplicate_acp_registry_gemini_when_built_in_is_installed() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    engines
        .store
        .save_custom_engine(
            &CustomEngine {
                id: "acp-gemini".into(),
                name: "Gemini CLI".into(),
                tier: EngineTier::Acp,
                target: "npx".into(),
                args: vec!["-y".into(), "@google/gemini-cli".into(), "--acp".into()],
            },
            "tester",
        )
        .unwrap();
    engines
        .store
        .save_custom_engine(
            &CustomEngine {
                id: "acp-gemini-cli".into(),
                name: "Gemini CLI Alias".into(),
                tier: EngineTier::Acp,
                target: "npx".into(),
                args: vec!["-y".into(), "@google/gemini-cli".into(), "--acp".into()],
            },
            "tester",
        )
        .unwrap();

    let with_builtin = engines
        .all_drivers_with(|known| known.id == "gemini")
        .unwrap();
    let ids_with_builtin: Vec<String> = with_builtin
        .into_iter()
        .map(|driver| driver.descriptor().id)
        .collect();
    assert!(ids_with_builtin.contains(&"gemini".to_owned()));
    assert!(!ids_with_builtin.contains(&"acp-gemini".to_owned()));
    assert!(!ids_with_builtin.contains(&"acp-gemini-cli".to_owned()));

    let without_builtin = engines.all_drivers_with(|_| false).unwrap();
    let ids_without_builtin: Vec<String> = without_builtin
        .into_iter()
        .map(|driver| driver.descriptor().id)
        .collect();
    assert!(!ids_without_builtin.contains(&"gemini".to_owned()));
    assert!(ids_without_builtin.contains(&"acp-gemini".to_owned()));
    assert!(ids_without_builtin.contains(&"acp-gemini-cli".to_owned()));
}
