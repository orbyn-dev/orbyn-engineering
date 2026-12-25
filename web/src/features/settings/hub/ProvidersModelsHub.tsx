import { useState } from "react";
import { navigate, routeHref, useRoute } from "../../../product/state/route";
import { LinkButton } from "../../../ui/controls";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { OrbynHarnessPage } from "../harness/OrbynHarnessPage";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { SourceControlSection } from "../sections/SourceControlSection";
import { settingsLabel } from "../settingsSearch";
import { ProvidersSection } from "../providers/Providers";

const GIT_ROW_RE = /^(writing-style|pr-templates|coauthor-attribution|automatic-pull|merge-method|open-pull-request-links-here|poll-pull-requests|review-guides|start-from-origin|submodules|branch-|automatic-worktree-cleanup|delete-settled-worktrees|repository-access|issue-trackers)/;

/** Consolidated Providers & Models tab: single Default model, built-in Orbyn Harness, external providers, and Git & PRs. */
export function ProvidersModelsHub() {
  const route = useRoute();
  const [inSubView, setInSubView] = useState(false);
  const gitTabRequested =
    route.name === "settings"
    && (route.section === "providers" || route.section === "source-control")
    && (route.tab !== undefined || (route.row !== undefined && GIT_ROW_RE.test(route.row)));
  const gitOpenSignal = gitTabRequested && route.name === "settings"
    ? `${route.tab ?? ""}:${route.row ?? ""}`
    : null;
  const go = (next: Parameters<typeof navigate>[0]) => (e: React.MouseEvent<HTMLAnchorElement>) => {
    if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) {
      e.preventDefault();
      navigate(next);
    }
  };

  return (
    <>
      <ProvidersSection onSubViewChange={setInSubView} />
      {!inSubView ? (
        <>
          <OrbynHarnessPage embedded />
          <SettingGroup title="MCP servers">
            <SettingRow settingId="providers-mcp-servers" title={settingsLabel("providers-mcp-servers")} description="Edit provider-owned MCP servers in a provider’s Advanced tab above, or inspect configured servers and tools across providers.">
              <LinkButton small href={routeHref({ name: "plugins", plugin: "mcp" })} onClick={go({ name: "plugins", plugin: "mcp" })}>Inspect MCP &amp; tools</LinkButton>
            </SettingRow>
          </SettingGroup>
          <SettingGroup title="Connect apps">
            <SettingRow settingId="providers-connect-apps" title={settingsLabel("providers-connect-apps")} description="Connect GitHub, Linear, Jira, browser profiles, and built-in tools in Tools & Apps.">
              <LinkButton small href={routeHref({ name: "plugins" })} onClick={go({ name: "plugins" })}>Open Tools &amp; Apps</LinkButton>
            </SettingRow>
          </SettingGroup>
          <AdvancedGroup
            id="providers-git-prs"
            label="Git, Pull Requests & Forges"
            summary="Commit style, PR templates, worktrees, repository access, and issue trackers"
            defaultOpen={gitTabRequested}
            openSignal={gitOpenSignal}
          >
            <SourceControlSection initialTab={route.name === "settings" ? route.tab : undefined} />
          </AdvancedGroup>
        </>
      ) : null}
    </>
  );
}
