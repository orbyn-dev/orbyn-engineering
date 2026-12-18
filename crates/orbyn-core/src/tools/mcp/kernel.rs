//! Compiled Kernel read query (`mcp.catalog_tools.read.v1`) and app tool-info adapter
//! (`mcp.app_tool_info.adapter.v1`).
//!
//! Pure projection only: zero token writes, zero driver spawns, and zero ownership of
//! `McpService` token dispatch, `ApprovalGate`, `FlightGate`, or driver process supervision.

use std::sync::{Once, Weak};

use orbyn_contracts::{ComputerUseConfig, McpAppToolInfo};
use serde_json::Value;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, HOST_API, IntegrationDescriptor, KernelPluginDescriptor, QueryHandler,
    ReadQuery, RegistryBuilder, RequestScope, ScopeKind, ScopedReader,
};

use super::{McpBinding, McpService, apps, code, computer, tool_list};

pub(crate) const CATALOG_TOOLS_QUERY_KEY: &str = "mcp.catalog_tools.read.v1";
pub(crate) const APP_TOOL_INFO_INTEGRATION_KEY: &str = "mcp.app_tool_info.adapter.v1";

pub(crate) const CATALOG_TOOLS_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.mcp.catalog-tools",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Device,
    provides: CATALOG_TOOLS_QUERY_KEY,
    requires: &[],
    client_view: None,
};

pub(crate) const APP_TOOL_INFO_INTEGRATION: IntegrationDescriptor = IntegrationDescriptor {
    id: "orbyn.mcp.app-tool-info",
    key: APP_TOOL_INFO_INTEGRATION_KEY,
    domain: "mcp",
};

fn cancelled() -> CoreError {
    CoreError::Internal("the mcp catalog read was cancelled before completion".into())
}

/// Narrow, read-only snapshot of MCP tool catalog capabilities for `ScopeKind::Device`.
/// Holds zero token maps, zero store handles, and zero driver handles.
pub(crate) struct McpCatalogReader<'a> {
    scope: RequestScope<'a>,
    permission_prompt: bool,
    devices_available: bool,
    crew_enabled: bool,
    crew_tools: Vec<Value>,
    code_mode_enabled: bool,
    computer_config: ComputerUseConfig,
}

impl<'a> McpCatalogReader<'a> {
    pub(crate) fn new(
        permission_prompt: bool,
        devices_available: bool,
        crew_enabled: bool,
        crew_tools: Vec<Value>,
        code_mode_enabled: bool,
        computer_config: ComputerUseConfig,
    ) -> Self {
        Self {
            scope: RequestScope::device(),
            permission_prompt,
            devices_available,
            crew_enabled,
            crew_tools,
            code_mode_enabled,
            computer_config,
        }
    }
}

impl<'a> ScopedReader<'a> for McpCatalogReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}

pub(crate) struct McpCatalogToolsReadQuery;

impl ReadQuery for McpCatalogToolsReadQuery {
    const KEY: &'static str = CATALOG_TOOLS_QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Device;
    type Input = ();
    type Output = Vec<Value>;
    type Reader<'a> = McpCatalogReader<'a>;
}

struct McpCatalogToolsHandler;

impl QueryHandler<McpCatalogToolsReadQuery> for McpCatalogToolsHandler {
    fn read(&self, call: Call<'_, McpCatalogToolsReadQuery>) -> Result<Vec<Value>> {
        if call.cancel.is_cancelled() {
            return Err(cancelled());
        }
        let mut tools = tool_list(call.reader.permission_prompt, call.reader.devices_available);
        if call.cancel.is_cancelled() {
            return Err(cancelled());
        }
        if call.reader.crew_enabled {
            tools.extend(call.reader.crew_tools.iter().cloned());
        }
        if call.reader.code_mode_enabled {
            tools.extend(code::specs());
        }
        if call.cancel.is_cancelled() {
            return Err(cancelled());
        }
        tools.extend(computer::computer_tool_specs(&call.reader.computer_config));
        Ok(tools)
    }
}

pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<McpCatalogToolsReadQuery>(CATALOG_TOOLS_PLUGIN, |_| {
        Ok(Box::new(McpCatalogToolsHandler) as Box<dyn QueryHandler<McpCatalogToolsReadQuery>>)
    })
}

/// Routes `tools/list` through `mcp.catalog_tools.read.v1` only when opted in via
/// `ORBYN_KERNEL_READS`, falling back to `tool_list_original` otherwise.
pub(super) fn list_tools(service: &McpService, binding: &McpBinding) -> Vec<Value> {
    static WARNED: Once = Once::new();
    if let Some(core) = service.host.get().and_then(Weak::upgrade)
        && core.kernel_read_selected(CATALOG_TOOLS_QUERY_KEY)
    {
        let crew_enabled = service.crew_enabled();
        let crew_tools = if crew_enabled {
            let mut specs = core.crew_tool_specs_for_thread(&binding.scope.thread_id);
            specs.extend(core.crew_accept_step_spec(binding));
            specs
        } else {
            Vec::new()
        };
        let reader = McpCatalogReader::new(
            binding.permission_prompt,
            service.devices_available(),
            crew_enabled,
            crew_tools,
            service.code_mode_enabled(&binding.scope.engine),
            service.computer.config(),
        );
        if let Ok(tools) =
            core.invoke_or_original::<McpCatalogToolsReadQuery>(reader, (), &WARNED, || {
                Ok(tool_list_original(service, binding))
            })
        {
            return tools;
        }
    }
    tool_list_original(service, binding)
}

pub(super) fn tool_list_original(service: &McpService, binding: &McpBinding) -> Vec<Value> {
    let mut tools = tool_list(binding.permission_prompt, service.devices_available());
    if service.crew_enabled() {
        if let Some(core) = service.host.get().and_then(Weak::upgrade) {
            tools.extend(core.crew_tool_specs_for_thread(&binding.scope.thread_id));
            tools.extend(core.crew_accept_step_spec(binding));
        } else {
            tools.extend(crate::crew::tool_specs_for_thread(true));
        }
    }
    if service.code_mode_enabled(&binding.scope.engine) {
        tools.extend(code::specs());
    }
    tools.extend(computer::computer_tool_specs(&service.computer.config()));
    tools
}

impl Core {
    /// Projects advertised MCP App tool info, routing through `mcp.app_tool_info.adapter.v1`
    /// only when opted in via `ORBYN_KERNEL_INTEGRATIONS`. `tool_info_gate`, `FlightGate`, and
    /// `driver.mcp_app_tool_info` remain 100% host-owned.
    pub(crate) fn project_app_tool_info(
        &self,
        descriptor: &Value,
        tool: &str,
    ) -> Result<McpAppToolInfo> {
        if self.kernel_integration_selected(APP_TOOL_INFO_INTEGRATION_KEY) {
            project_app_tool_info_adapter(descriptor, tool)
        } else {
            apps::advertised_tool_info(descriptor, tool)
        }
    }
}

fn project_app_tool_info_adapter(descriptor: &Value, tool: &str) -> Result<McpAppToolInfo> {
    apps::advertised_tool_info(descriptor, tool)
}
