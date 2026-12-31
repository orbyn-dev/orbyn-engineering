import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { Loading } from "../../product/ui/states";
import { usePluginsStore } from "./state/pluginsStore";
import { PluginDetailRouter } from "./pages/PluginDetailRouter";
import { resolvePluginDisplayName } from "./pages/pluginPanelRegistry";
import { PluginsHubView } from "./pages/PluginsHubView";
import { PluginsRetryContext } from "./ui/PluginDetailChrome";
import "./ui/plugins.css";
import "./ui/plugins-surfaces.css";

const isFocusLost = (active: Element | null) =>
  !active || active === document.body || active === document.documentElement || !active.isConnected;

export function PluginsPage({ plugin }: { plugin?: string }) {
  const overview = usePluginsStore((state) => state.overview);
  const loading = usePluginsStore((state) => state.loading);
  const error = usePluginsStore((state) => state.error);
  const loadOverview = usePluginsStore((state) => state.loadOverview);
  const pageRef = useRef<HTMLElement>(null);
  const pendingRetryRef = useRef<{ plugin?: string; trigger: HTMLElement | null; seenLoading: boolean } | null>(null);
  const [recoveryNotice, setRecoveryNotice] = useState("");

  useEffect(() => {
    void loadOverview();
  }, [loadOverview]);

  useEffect(() => {
    if (pendingRetryRef.current && pendingRetryRef.current.plugin !== plugin) pendingRetryRef.current = null;
    setRecoveryNotice("");
  }, [plugin]);

  const waitingInitial = Boolean(plugin) && !overview && (loading || !error);
  const descriptor = plugin ? (overview?.plugins.find((entry) => entry.id === plugin) ?? null) : null;
  const displayName = plugin ? resolvePluginDisplayName(plugin, descriptor) : null;
  const regionLabel = !plugin ? "Plugins" : displayName ? `Plugin: ${displayName}` : waitingInitial ? "Plugin" : "Plugin not found";

  const retryWithFocus = useCallback((trigger: HTMLElement | null, retry: () => void) => {
    setRecoveryNotice("");
    const active = document.activeElement;
    if (isFocusLost(active) || active === trigger || Boolean(trigger?.contains(active))) {
      pendingRetryRef.current = { plugin, trigger, seenLoading: false };
    }
    retry();
  }, [plugin]);

  useLayoutEffect(() => {
    const pending = pendingRetryRef.current;
    if (!pending) return;
    if (pending.plugin !== plugin) { pendingRetryRef.current = null; return; }
    if (loading || waitingInitial) { pending.seenLoading = true; return; }
    const triggerGone = !pending.trigger || !pending.trigger.isConnected;
    if (!pending.seenLoading && !triggerGone) return;
    pendingRetryRef.current = null;
    const lost = isFocusLost(document.activeElement);
    if (error) {
      if (lost) pageRef.current?.querySelector<HTMLElement>("[data-plugins-error] button")?.focus();
      return;
    }
    setRecoveryNotice(displayName ? `${displayName} reloaded.` : "Plugins reloaded.");
    if (lost) {
      (pageRef.current?.querySelector<HTMLElement>("[data-page-title]") ??
        pageRef.current?.querySelector<HTMLElement>("button:not(:disabled)"))?.focus();
    }
  }, [plugin, loading, waitingInitial, error, displayName]);

  return (
    <PluginsRetryContext.Provider value={retryWithFocus}>
      <section ref={pageRef} className="plugins-page" aria-label={regionLabel}>
        {recoveryNotice ? <span className="sr-only" role="status" aria-live="polite">{recoveryNotice}</span> : null}
        {waitingInitial ? (
          <div className="plugins-scroll">
            <Loading label="Loading plugins" rows={4} />
          </div>
        ) : plugin ? (
          <PluginDetailRouter pluginId={plugin} />
        ) : (
          <PluginsHubView />
        )}
      </section>
    </PluginsRetryContext.Provider>
  );
}
