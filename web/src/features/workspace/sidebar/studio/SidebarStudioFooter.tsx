import { memo } from "react";
import { AlertCircle, ChevronRight, Plug } from "lucide-react";
import { routeHref, type Route } from "../../../../product/state/route";
import type { CrossProjectAttention } from "./projectDockModel";
import { attentionTargetRoute } from "./useSidebarStudio";
import "./projectDock.css";

interface CrossProjectNudgeProps {
  attention: CrossProjectAttention | null;
  crewPreview: boolean;
  onJump: (attention: CrossProjectAttention) => void;
}

export const CrossProjectNudge = memo(function CrossProjectNudge({
  attention,
  crewPreview,
  onJump,
}: CrossProjectNudgeProps) {
  if (!attention) return null;

  const href = routeHref(attentionTargetRoute(attention, crewPreview));

  return (
    <>
      <span className="sr-only" role="status">
        {attention.copy}
      </span>
      <a
        className="studio-cross-alert"
        href={href}
        data-cross-project-nudge="true"
        aria-label={attention.ariaLabel}
        onClick={(event) => {
          if (
            event.button !== 0 ||
            event.metaKey ||
            event.ctrlKey ||
            event.shiftKey ||
            event.altKey
          ) {
            return;
          }
          event.preventDefault();
          onJump(attention);
        }}
      >
        <span className="studio-cross-alert-copy" aria-hidden="true">
          <AlertCircle size={13} aria-hidden="true" />
          <span className="studio-cross-alert-text">{attention.copy}</span>
        </span>
        <span className="studio-cross-jump" aria-hidden="true">
          {attention.jumpLabel}
        </span>
      </a>
    </>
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
        <Plug size={14} aria-hidden="true" />
        <span className="studio-connections-label">Connections</span>
      </span>
      <ChevronRight size={13} className="studio-connections-chev" aria-hidden="true" />
    </a>
  );
});
