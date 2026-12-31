import { createContext, useContext, type ReactNode } from "react";
import type { PluginDescriptor } from "../../../api/types";
import { navigate, routeHref } from "../../../product/state/route";
import { NarrowBack } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { ToggleSwitch } from "../../../ui/native";
import { PluginBadge, iconForPlugin } from "./PluginBadge";

export type PluginsRetryAction = (trigger: HTMLElement | null, retry: () => void) => void;
export const PluginsRetryContext = createContext<PluginsRetryAction | null>(null);

export interface PluginDetailChromeProps {
  pluginId: string;
  title: string;
  description: string;
  badge?: string;
  beta?: boolean;
  descriptor?: PluginDescriptor | null;
  enabled?: boolean;
  saving?: boolean;
  toggleAriaDisabled?: boolean;
  onToggle?: (enabled: boolean) => void;
  toggleLabel?: string;
  headerExtra?: ReactNode;
  children: ReactNode;
}

const NON_READY_AVAILABILITY = new Set([
  "disabled",
  "unavailable",
  "blocked",
  "failed",
  "stopped",
]);

/**
 * Shared header + breadcrumb + scroll frame for inline plugin detail pages (`#/plugins/:plugin`).
 */
export function PluginDetailChrome({
  pluginId,
  title,
  description,
  badge,
  beta,
  descriptor,
  enabled,
  saving = false,
  toggleAriaDisabled = false,
  onToggle,
  toggleLabel,
  headerExtra,
  children,
}: PluginDetailChromeProps) {
  const Icon = iconForPlugin(pluginId, descriptor?.source);
  const resolvedBadge = badge ?? descriptor?.status_badge;
  const isBeta = beta ?? descriptor?.beta ?? false;
  const backHref = routeHref({ name: "plugins" });
  const availability = descriptor?.availability?.trim().toLowerCase() ?? "";
  const unavailableReason = descriptor?.unavailable_reason?.trim() ?? "";
  const showAvailabilityBanner =
    NON_READY_AVAILABILITY.has(availability) && unavailableReason.length > 0;

  return (
    <>
      <header className="plugins-detail-head">
        <div className="plugins-crumb-bar">
          <NarrowBack to={{ name: "plugins" }} />
          <nav className="plugins-crumbs" aria-label="Breadcrumb">
            <a
              href={backHref}
              onClick={(event) => {
                if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
                event.preventDefault();
                navigate({ name: "plugins" });
              }}
            >
              Plugins
            </a>
            <span aria-hidden>/</span>
            <span aria-current="page">{title}</span>
          </nav>
        </div>

        <div className="plugins-detail-title-row">
          <div className="plugins-detail-title-left">
            <span className="plugin-icon-box" aria-hidden>
              <Icon size={16} />
            </span>
            <div className="plugins-title-block">
              <div className="plugin-card-title-row">
                <h1 data-page-title tabIndex={-1}>
                  {title}
                </h1>
                {resolvedBadge ? (
                  <PluginBadge plugin={{ beta: isBeta, status_badge: resolvedBadge }} />
                ) : null}
              </div>
              <p className="plugins-subtitle">{description}</p>
            </div>
          </div>

          {(onToggle && enabled !== undefined) || headerExtra ? (
            <div className="plugins-detail-actions">
              {onToggle && enabled !== undefined ? (
                <ToggleSwitch
                  label={toggleLabel ?? `Enable ${title}`}
                  checked={enabled}
                  disabled={saving && !toggleAriaDisabled}
                  ariaDisabled={toggleAriaDisabled}
                  onChange={onToggle}
                />
              ) : null}
              {headerExtra}
            </div>
          ) : null}
        </div>
      </header>

      <div className="plugins-scroll">
        <div className="plugins-stack">
          {showAvailabilityBanner ? (
            <div className="plugins-banner" role="status" data-plugin-availability={availability}>
              <span>{unavailableReason}</span>
            </div>
          ) : null}
          {children}
        </div>
      </div>
    </>
  );
}

export function PluginErrorBanner({
  message,
  onRetry,
}: {
  message?: string | null;
  onRetry: () => void;
}) {
  const retryWithFocus = useContext(PluginsRetryContext);
  if (!message) return null;
  return (
    <div className="plugins-banner plugins-banner-err" role="alert" data-plugins-error="detail">
      <span>{message}</span>
      <Button
        small
        onClick={(event) => {
          if (retryWithFocus) retryWithFocus(event.currentTarget, onRetry);
          else onRetry();
        }}
      >
        Retry
      </Button>
    </div>
  );
}
