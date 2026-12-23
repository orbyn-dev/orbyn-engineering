import { memo } from "react";
import { AlertCircle } from "lucide-react";
import { routeHref, type Route } from "../../../../product/state/route";
import type { CrossProjectAttention } from "./projectDockModel";
import "./projectDock.css";

interface CrossProjectNudgeProps {
  attention: CrossProjectAttention | null;
  onJump: (targetProjectId: string | null) => void;
}

export const CrossProjectNudge = memo(function CrossProjectNudge({
  attention,
  onJump,
}: CrossProjectNudgeProps) {
  if (!attention) return null;

  const href = routeHref(
    attention.targetProjectId
      ? { name: "project", projectId: attention.targetProjectId }
      : { name: "home" },
  );

  return (
    <a
      className="studio-cross-alert"
      href={href}
      data-cross-project-nudge="true"
      aria-label={attention.ariaLabel}
      onClick={(event) => {
        event.preventDefault();
        onJump(attention.targetProjectId);
      }}
    >
      <span className="studio-cross-alert-copy" role="status">
        <AlertCircle size={13} aria-hidden="true" />
        <span className="studio-cross-alert-text">{attention.copy}</span>
      </span>
      <span className="studio-cross-jump">{attention.jumpLabel}</span>
    </a>
  );
});

export const ConnectionsFooterPill = memo(function ConnectionsFooterPill({
  route,
}: {
  route: Route;
}) {
  return (
    <a
      className="studio-connections-pill"
      href={routeHref({ name: "plugins" })}
      data-connections-pill="true"
      data-route="#/plugins"
      aria-label="Connections — open Plugins"
      aria-current={route.name === "plugins" ? "page" : undefined}
    >
      <span className="studio-connections-left">
        <span className="studio-live-dot" aria-hidden="true" />
        <span>Connections</span>
      </span>
      <span className="studio-tool-icons" aria-hidden="true">
        <span className="studio-tool-pill">GH</span>
        <span className="studio-tool-pill">MC</span>
        <span className="studio-tool-pill">CR</span>
      </span>
    </a>
  );
});
