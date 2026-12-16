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
      title="Add a plugin or server"
      onClose={onClose}
      footer={
        <Button tone="primary" onClick={onClose} data-dialog-focus>
          Done
        </Button>
      }
    >
      <div className="plugins-stack">
        <p className="plugins-subtitle">
          Orbyn discovers MCP servers, Connectors, and provider plugins from your configured AI
          providers and CLI workspaces.
        </p>
        <div className="plugins-kv-grid">
          <div className="plugins-kv-item">
            <span>MCP Servers</span>
            <strong>Configure via Claude Code or Codex CLI</strong>
          </div>
          <div className="plugins-kv-item">
            <span>Connectors</span>
            <strong>Managed per provider and account</strong>
          </div>
          <div className="plugins-kv-item">
            <span>Provider Plugins</span>
            <strong>Loaded from Antigravity or Claude plugin dirs</strong>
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
