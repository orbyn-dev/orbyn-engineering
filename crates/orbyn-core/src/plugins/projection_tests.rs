//! Unit tests for compiled Kernel registry -> Plugins catalog projection.

use orbyn_contracts::{ComputerUseConfig, PluginDescriptor, PluginGroup, VoiceConfig};

use super::kernel::{
    Call, HOST_API, KernelPluginDescriptor, QueryHandler, ReadQuery, Registry, RegistryBuilder,
    RequestScope, ScopeKind,
};
use super::{builtin_and_beta_plugins, parse_kernel_projection_flag, project_kernel_catalog};
use crate::CoreConfig;
use crate::app::Core;
use crate::error::Result;
use crate::testing::TempDir;

struct SyntheticSemQuery;

impl ReadQuery for SyntheticSemQuery {
    const KEY: &'static str = "vcs.sem.overview.v1";
    const SCOPE: ScopeKind = ScopeKind::Project;
    type Input = ();
    type Output = ();
    type Reader<'a> = RequestScope<'a>;
}

struct SyntheticSemHandler;

impl QueryHandler<SyntheticSemQuery> for SyntheticSemHandler {
    fn read(&self, _call: Call<'_, SyntheticSemQuery>) -> Result<()> {
        Ok(())
    }
}

fn synthetic_sem_registry(disabled: bool) -> Registry {
    let mut builder = RegistryBuilder::new();
    builder
        .register_query::<SyntheticSemQuery>(
            KernelPluginDescriptor {
                id: "orbyn.vcs.sem",
                version: "1.0.0",
                host_api: HOST_API,
                scope: ScopeKind::Project,
                provides: SyntheticSemQuery::KEY,
                requires: &[],
                client_view: Some("sem.overview"),
            },
            |_deps| Ok(Box::new(SyntheticSemHandler)),
        )
        .unwrap();
    if disabled {
        builder.disable("orbyn.vcs.sem");
    }
    builder.build().unwrap()
}

#[test]
fn project_kernel_catalog_populates_mapped_plugin_and_preserves_unmapped_and_external() {
    let mut plugins =
        builtin_and_beta_plugins(true, &ComputerUseConfig::default(), &VoiceConfig::default());
    plugins.push(PluginDescriptor {
        id: "mcp:context7".into(),
        name: "context7".into(),
        description: "External MCP server configured in Claude.".into(),
        group: PluginGroup::Installed,
        beta: false,
        enabled: true,
        always_enableable: true,
        configurable: false,
        source: "mcp".into(),
        status_badge: Some("MCP".into()),
        settings_route: Some("#/plugins/mcp".into()),
        kernel_plugin_id: None,
        client_view: None,
        availability: None,
        unavailable_reason: None,
    });

    let registry = synthetic_sem_registry(false);
    project_kernel_catalog(&registry, &mut plugins);

    let sem = plugins.iter().find(|p| p.id == "sem").unwrap();
    assert_eq!(sem.kernel_plugin_id.as_deref(), Some("orbyn.vcs.sem"));
    assert_eq!(sem.client_view.as_deref(), Some("sem.overview"));
    assert_eq!(sem.availability.as_deref(), Some("eligible"));
    assert_eq!(sem.unavailable_reason, None);
    assert_eq!(sem.settings_route.as_deref(), Some("#/plugins/sem"));
    assert_eq!(sem.status_badge.as_deref(), Some("Built-in"));
    assert!(sem.enabled);

    for other in plugins.iter().filter(|p| p.id != "sem") {
        assert_eq!(other.kernel_plugin_id, None, "unmapped {}", other.id);
        assert_eq!(other.client_view, None, "unmapped {}", other.id);
        assert_eq!(other.availability, None, "unmapped {}", other.id);
        assert_eq!(other.unavailable_reason, None, "unmapped {}", other.id);
    }

    let disabled_registry = synthetic_sem_registry(true);
    project_kernel_catalog(&disabled_registry, &mut plugins);
    let sem_disabled = plugins.iter().find(|p| p.id == "sem").unwrap();
    assert_eq!(sem_disabled.availability.as_deref(), Some("disabled"));
    assert_eq!(
        sem_disabled.unavailable_reason.as_deref(),
        Some("the plugin is disabled")
    );

    registry.shutdown();
    project_kernel_catalog(&registry, &mut plugins);
    let sem_stopped = plugins.iter().find(|p| p.id == "sem").unwrap();
    assert_eq!(sem_stopped.availability.as_deref(), Some("stopped"));
    assert_eq!(
        sem_stopped.unavailable_reason.as_deref(),
        Some("the Kernel is shut down")
    );
}

#[test]
fn empty_registry_and_kill_switch_leave_projection_fields_none() {
    assert!(parse_kernel_projection_flag(None));
    assert!(parse_kernel_projection_flag(Some("1")));
    assert!(parse_kernel_projection_flag(Some("true")));
    for off in ["0", "false", "OFF", " off "] {
        assert!(!parse_kernel_projection_flag(Some(off)));
    }

    let mut plugins =
        builtin_and_beta_plugins(true, &ComputerUseConfig::default(), &VoiceConfig::default());
    project_kernel_catalog(&Registry::empty(), &mut plugins);
    for plugin in &plugins {
        assert_eq!(plugin.kernel_plugin_id, None);
        assert_eq!(plugin.client_view, None);
        assert_eq!(plugin.availability, None);
        assert_eq!(plugin.unavailable_reason, None);
    }

    let dir = TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    cfg.kernel_reads = Vec::new();
    let overview = Core::open(cfg).unwrap().plugins_overview().unwrap();
    assert_eq!(overview.plugins.len(), 8);
    for plugin in &overview.plugins {
        assert_eq!(plugin.kernel_plugin_id, None);
        assert_eq!(plugin.client_view, None);
        assert_eq!(plugin.availability, None);
        assert_eq!(plugin.unavailable_reason, None);
    }
}
