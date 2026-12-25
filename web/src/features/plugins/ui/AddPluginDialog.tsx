import { navigate, routeHref } from "../../../product/state/route";
import { Button, LinkButton } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";

export interface AddPluginDialogProps {
  onClose(): void;
}

/**
 * Explains how external MCP servers, Connectors, and provider plugins are added and links to
 * the relevant inspection & provider pages.
 */
export function AddPluginDialog({ onClose }: AddPluginDialogProps) {
  const go = (event: React.MouseEvent<HTMLAnchorElement>, target: Parameters<typeof routeHref>[0]) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    onClose();
    navigate(target);
  };

  return (
    <Dialog
      title="Plugin sources"
      onClose={onClose}
      footer={
        <Button tone="primary" onClick={onClose} data-dialog-focus>
          Done
        </Button>
      }
    >
      <div className="plugins-stack">
        <p className="plugins-subtitle">
          Orbyn discovers external tools and integrations from three places — open any source below
          to inspect or configure it.
        </p>
        <div className="plugins-kv-grid">
          <div className="plugins-kv-item">
            <span>MCP Servers</span>
            <strong>Local or remote tool servers configured in Claude Code or Codex CLI</strong>
          </div>
          <div className="plugins-kv-item">
            <span>Connectors</span>
            <strong>Account-linked issue trackers and service integrations in Settings → Providers</strong>
          </div>
          <div className="plugins-kv-item">
            <span>Provider Plugins</span>
            <strong>Skill and workflow bundles loaded from Antigravity or Claude plugin dirs</strong>
          </div>
        </div>
        <div className="plugins-form-row">
          <LinkButton
            small
            href={routeHref({ name: "plugins", plugin: "mcp" })}
            onClick={(event) => go(event, { name: "plugins", plugin: "mcp" })}
          >
            Open MCP Servers
          </LinkButton>
          <LinkButton
            small
            href={routeHref({ name: "plugins", plugin: "connectors" })}
            onClick={(event) => go(event, { name: "plugins", plugin: "connectors" })}
          >
            Open Connectors
          </LinkButton>
          <LinkButton
            small
            href={routeHref({ name: "plugins", plugin: "provider_plugins" })}
            onClick={(event) => go(event, { name: "plugins", plugin: "provider_plugins" })}
          >
            Open Provider Plugins
          </LinkButton>
          <LinkButton
            small
            href={routeHref({ name: "settings", section: "providers" })}
            onClick={(event) => go(event, { name: "settings", section: "providers" })}
          >
            Provider Settings
          </LinkButton>
        </div>
      </div>
    </Dialog>
  );
}
