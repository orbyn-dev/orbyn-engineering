import { ArrowRight } from "lucide-react";
import { navigate, routeHref, type Route } from "../../../product/state/route";
import "./plugins.css";

export interface PluginAliasBannerProps {
  route: Route;
  label: string;
  prefix?: string;
}

/**
 * Compact 1-line link banner shown on legacy Settings alias pages so users can jump
 * straight to the primary configuration surface in the Plugins hub.
 */
export function PluginAliasBanner({
  route,
  label,
  prefix = "Manage in Plugins",
}: PluginAliasBannerProps) {
  const href = routeHref(route);
  return (
    <div className="plugin-alias-banner">
      <span>Configured in the Plugins hub.</span>
      <a
        href={href}
        onClick={(event) => {
          if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
          event.preventDefault();
          navigate(route);
        }}
      >
        {prefix} → {label}
        <ArrowRight size={13} aria-hidden />
      </a>
    </div>
  );
}
