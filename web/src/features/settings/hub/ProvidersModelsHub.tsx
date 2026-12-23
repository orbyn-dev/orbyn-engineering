import { Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { navigate, routeHref, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { LinkButton } from "../../../ui/controls";
import { NativeButton, StatusPill, ToggleSwitch } from "../../../ui/native";
import { FallbackModel, ProjectModelDefaults } from "../projects/ProjectModelDefaults";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { useSettingsScope } from "../rows/SettingsScopeContext";
import { SourceControlSection } from "../sections/SourceControlSection";
import { settingsLabel } from "../settingsSearch";
import { AddMcpServerModal } from "./AddMcpServerModal";
import { ProvidersSection } from "../providers/Providers";

const GIT_ROW_RE = /^(writing-style|pr-templates|coauthor-attribution|automatic-pull|merge-method|open-pull-request-links-here|poll-pull-requests|review-guides|start-from-origin|submodules|branch-|automatic-worktree-cleanup|delete-settled-worktrees|repository-access|issue-trackers)/;

/** Consolidated Providers & Models tab: providers, default/fallback models, MCP servers, Connect Apps, and Git & PRs. */
export function ProvidersModelsHub() {
  const route = useRoute();
  const scope = useSettingsScope();
  const customMcpServers = useUi((state) => state.customMcpServers);
  const setPrefs = useUi((state) => state.setPrefs);
  const [addingMcp, setAddingMcp] = useState(false);
  const blocked = Boolean(scope?.loading || scope?.error);
  const gitTabRequested = route.name === "settings" && (route.section === "providers" || route.section === "source-control") && (route.tab !== undefined || (route.row !== undefined && GIT_ROW_RE.test(route.row)));
  const go = (next: Parameters<typeof navigate>[0]) => (e: React.MouseEvent<HTMLAnchorElement>) => { if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) { e.preventDefault(); navigate(next); } };

  return (
    <>
      <ProvidersSection />
      <div className="settings-hub-block" aria-label="Default and fallback models">
        <ProjectModelDefaults query={scope?.query ?? {}} disabled={blocked} />
        <FallbackModel disabled={blocked} />
      </div>
      <SettingGroup title="MCP servers">
        <SettingRow settingId="providers-mcp-servers" title={settingsLabel("providers-mcp-servers")} description="Save local stdio or HTTP MCP server definitions with vault://KEY syntax (applied on daemon reload).">
          <LinkButton small href={routeHref({ name: "plugins", plugin: "mcp" })} onClick={go({ name: "plugins", plugin: "mcp" })}>Inspect tools</LinkButton>
          <NativeButton size="sm" variant="primary" icon={<Plus size={14} aria-hidden />} data-add-mcp-trigger="true" onClick={() => setAddingMcp(true)}>Add MCP Server</NativeButton>
        </SettingRow>
        {customMcpServers.length > 0 ? (
          <div className="settings-mcp-list" aria-label="Added MCP servers">
            {customMcpServers.map((server) => (
              <div key={server.id} className="settings-mcp-row">
                <div className="settings-mcp-meta">
                  <div className="settings-mcp-head">
                    <strong>{server.name}</strong><StatusPill tone="idle" label={server.transport === "http" ? "HTTP" : "stdio"} />
                    {server.env.some((entry) => entry.valueRef.startsWith("vault://")) ? <StatusPill tone="done" label="vault:// ref" /> : null}
                  </div>
                  <span className="setting-line-desc mono">{server.transport === "stdio" ? server.command : server.url}</span>
                </div>
                <div className="settings-mcp-actions">
                  <ToggleSwitch className="setting-toggle-bare" label={`Enable MCP server ${server.name}`} checked={server.enabled} onChange={(checked) => setPrefs({ customMcpServers: customMcpServers.map((s) => (s.id === server.id ? { ...s, enabled: checked } : s)) })} />
                  <NativeButton size="sm" variant="ghost" aria-label={`Remove MCP server ${server.name}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => setPrefs({ customMcpServers: customMcpServers.filter((s) => s.id !== server.id) })} />
                </div>
              </div>
            ))}
          </div>
        ) : null}
      </SettingGroup>
      <SettingGroup title="Connect apps">
        <SettingRow settingId="providers-connect-apps" title={settingsLabel("providers-connect-apps")} description="Connect GitHub, Linear, Jira, browser profiles, and built-in tools in Tools & Apps.">
          <LinkButton small href={routeHref({ name: "plugins" })} onClick={go({ name: "plugins" })}>Open Tools &amp; Apps</LinkButton>
        </SettingRow>
      </SettingGroup>
      <AdvancedGroup id="providers-git-prs" label="Git, Pull Requests & Forges" summary="Commit style, PR templates, worktrees, repository access, and issue trackers" defaultOpen={gitTabRequested}>
        <SourceControlSection initialTab={route.name === "settings" ? route.tab : undefined} />
      </AdvancedGroup>
      {addingMcp ? <AddMcpServerModal existingNames={customMcpServers.map((server) => server.name)} onClose={() => setAddingMcp(false)} /> : null}
    </>
  );
}
