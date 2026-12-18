use std::sync::Arc;

use orbyn_contracts::{
    ActionKind, ComputerUseConfig, CreatePolicyRule, McpAppToolInfo, PermissionMode, PolicyEffect,
    WorkspaceSetup,
};
use serde_json::{Value, json};

use crate::app::{Core, CoreConfig};
use crate::conversation::renders::{publish_app_page, renders_root};
use crate::crew::fixtures::{self, ThreadSeed};
use crate::error::CoreError;
use crate::governance::approvals::RunScope;
use crate::plugins::kernel::{AvailabilityState, CallOptions, CancelToken, KernelError, Outcome};
use crate::testing::{TempDir, library};

use super::kernel::{
    APP_TOOL_INFO_INTEGRATION_KEY as INFO_KEY, CATALOG_TOOLS_QUERY_KEY as CATALOG_KEY,
    McpCatalogReader, McpCatalogToolsReadQuery,
};
use super::{McpBinding, tool_list};

fn open_core(dir: &TempDir, crew: bool, reads: &[&str], integrations: &[&str]) -> Arc<Core> {
    let mut cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    cfg.engines.claude_program = "orbyn-test-no-such-claude".into();
    cfg.engines.codex_program = "orbyn-test-no-such-codex".into();
    cfg.engines.known_engine_ids = Some(Vec::new());
    cfg.crew_preview = crew;
    cfg.crew_confine_workers = false;
    cfg.kernel_reads = reads.iter().map(|s| (*s).to_owned()).collect();
    cfg.kernel_integrations = integrations.iter().map(|s| (*s).to_owned()).collect();
    let core = Arc::new(Core::open(cfg).unwrap());
    core.mcp.bind_host(&core);
    core
}

async fn tools_list_for(core: &Core, permission_prompt: bool) -> Vec<Value> {
    let scope = RunScope {
        run_id: "run-k".into(),
        thread_id: "thread-k".into(),
        project_id: "project-k".into(),
        engine: "claude".into(),
        family: "claude".into(),
        write_scope: None,
        mode: PermissionMode::FullAccess,
    };
    let binding = McpBinding {
        scope,
        permission_prompt,
        skills: Vec::new(),
    };
    let token = core.mcp.register(binding).unwrap();
    let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let resp = core.mcp.handle(&token, &msg).await.unwrap().unwrap();
    core.mcp.revoke(&token);
    resp["result"]["tools"].as_array().unwrap().clone()
}

fn names(tools: &[Value]) -> Vec<&str> {
    tools.iter().filter_map(|t| t["name"].as_str()).collect()
}

#[tokio::test]
async fn catalog_tools_query_defaults_off_and_matches_legacy_including_gating() {
    let d_def = TempDir::new();
    let def_cfg = CoreConfig::new(d_def.path().join("data"), "http://127.0.0.1:1".into());
    assert!(!def_cfg.kernel_reads.iter().any(|k| k == CATALOG_KEY));
    assert!(!def_cfg.kernel_integrations.iter().any(|k| k == INFO_KEY));

    for (crew_preview, permission_prompt) in [(false, false), (false, true), (true, false)] {
        let (d_leg, d_opt) = (TempDir::new(), TempDir::new());
        let legacy = open_core(&d_leg, crew_preview, &[], &[]);
        let opt_in = open_core(&d_opt, crew_preview, &[CATALOG_KEY], &[]);

        let leg_tools = tools_list_for(&legacy, permission_prompt).await;
        let opt_tools = tools_list_for(&opt_in, permission_prompt).await;
        assert_eq!(opt_tools, leg_tools);

        let tool_names = names(&opt_tools);
        let has_crew = tool_names.iter().any(|n| n.starts_with("crew_"));
        assert_eq!(has_crew, crew_preview);
        assert_eq!(tool_names.contains(&"approve"), permission_prompt);
        assert!(legacy.kernel.observations().is_empty());
        let obs = opt_in.kernel.observations();
        assert_eq!(obs.len(), 1);
        assert_eq!(obs[0].query_key, CATALOG_KEY);
        assert_eq!(obs[0].outcome, Outcome::Ok);

        legacy.shutdown().await;
        opt_in.shutdown().await;
    }

    // Narrow reader gating: crew_enabled=false and devices_available=false hide both groups.
    let d_gate = TempDir::new();
    let core = open_core(&d_gate, false, &[CATALOG_KEY], &[]);
    let hidden = vec![json!({ "name": "crew_hidden" })];
    let cfg = ComputerUseConfig::default();
    let reader = McpCatalogReader::new(false, false, false, hidden, false, cfg);
    let gated = core.kernel.invoke::<McpCatalogToolsReadQuery>(reader, ());
    let gated = gated.unwrap();
    let gated_names = names(&gated);
    assert!(!gated_names.contains(&"crew_hidden"));
    assert!(!gated_names.iter().any(|n| n.starts_with("orbyn_device_")));
    assert_eq!(gated, tool_list(false, false));
    core.shutdown().await;
}

#[tokio::test]
async fn app_tool_info_adapter_parity_and_policy_deny_without_fallback() {
    let descriptor = json!({
        "name": "show_widget",
        "description": "Shows a widget",
        "inputSchema": { "type": "object" },
        "_meta": { "secret": "NEVER-LEAK" },
    });
    let expected = McpAppToolInfo {
        name: "show_widget".into(),
        description: Some("Shows a widget".into()),
        input_schema: json!({ "type": "object" }),
    };

    for keys in [&[][..], &[INFO_KEY][..]] {
        let dir = TempDir::new();
        let core = open_core(&dir, false, &[], keys);
        assert_eq!(core.kernel_integration_selected(INFO_KEY), !keys.is_empty());
        let projected = core.project_app_tool_info(&descriptor, "show_widget");
        assert_eq!(projected.unwrap(), expected);
        let wrong = core.project_app_tool_info(&descriptor, "other_tool");
        assert!(wrong.is_err());

        let lib = library(&dir.path().join("library"));
        let setup = WorkspaceSetup {
            url: None,
            adopt_path: Some(lib.to_string_lossy().into_owned()),
        };
        core.workspace.setup(setup).await.unwrap();
        let repo_dir = dir.path().join("repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let path_str = repo_dir.to_string_lossy();
        let project = fixtures::project(&core, &path_str, "McpApp", false);
        core.store.trust_project(&project.id, "tester").unwrap();
        let seed = ThreadSeed::new(&project.id, "AppThread", "codex", &path_str);
        let thread = fixtures::thread(&core, seed);
        let app = json!({ "server": "demo", "tool": "show_widget" });
        let root = renders_root(&core.config.data_dir);
        let render = publish_app_page(&root, &thread.id, "<p>w</p>", &app).unwrap();
        let rule = CreatePolicyRule {
            effect: PolicyEffect::Deny,
            kind: ActionKind::Tool,
            pattern: "mcp_app:demo:tool_info".into(),
            engine: None,
            note: None,
        };
        core.store.add_rule(&rule, "tester").unwrap();

        let denied = core
            .mcp_app_tool_info(&thread.id, &render.id, "person")
            .await;
        assert!(
            matches!(denied, Err(CoreError::PolicyDenied(_))),
            "{denied:?}"
        );
        core.shutdown().await;
    }
}

#[tokio::test]
async fn cancel_shutdown_drain_and_independent_per_key_rollback() {
    let other_key = crate::crew::reality::kernel::REALITY_COMPARE_KEY;
    let dir = TempDir::new();
    let core = open_core(&dir, false, &[CATALOG_KEY], &[INFO_KEY, other_key]);

    // Pre-cancelled CallCancel stops the ReadQuery immediately.
    let cancel = CancelToken::new();
    cancel.cancel();
    let cfg = ComputerUseConfig::default();
    let reader = McpCatalogReader::new(false, false, false, Vec::new(), false, cfg);
    let opts = CallOptions {
        cancel: Some(&cancel),
        deadline: None,
    };
    let kernel = &core.kernel;
    let res = kernel.invoke_with::<McpCatalogToolsReadQuery>(reader, (), opts);
    assert!(matches!(
        res,
        Err(KernelError::Cancelled {
            plugin: "orbyn.mcp.catalog-tools"
        })
    ));

    // Independent per-key rollback leaves other integrations active.
    assert!(core.kernel_integration_selected(INFO_KEY));
    assert!(core.kernel_integration_selected(other_key));
    core.integration_registry().force_legacy(INFO_KEY);
    assert!(!core.kernel_integration_selected(INFO_KEY));
    assert!(core.kernel_integration_selected(other_key));
    let desc = json!({ "name": "w", "inputSchema": { "type": "object" } });
    assert_eq!(core.project_app_tool_info(&desc, "w").unwrap().name, "w");

    // Core::shutdown() drains both registries and tools/list falls back cleanly to legacy.
    core.shutdown().await;
    let avail = core.kernel.read_availability::<McpCatalogToolsReadQuery>();
    assert_eq!(avail.state, AvailabilityState::Stopped);
    assert!(core.integration_registry().is_shutdown());
    assert!(!core.kernel_integration_selected(other_key));
    assert!(!tools_list_for(&core, false).await.is_empty());
}
