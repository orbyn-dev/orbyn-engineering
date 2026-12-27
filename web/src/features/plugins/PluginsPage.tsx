import { useEffect } from "react";
import { Loading } from "../../product/ui/states";
import { usePluginsStore } from "./state/pluginsStore";
import { PluginDetailRouter } from "./pages/PluginDetailRouter";
import { resolvePluginDisplayName } from "./pages/pluginPanelRegistry";
import { PluginsHubView } from "./pages/PluginsHubView";
import "./ui/plugins.css";
import "./ui/plugins-surfaces.css";

export function PluginsPage({ plugin }: { plugin?: string }) {
  const overview = usePluginsStore((state) => state.overview);
  const loading = usePluginsStore((state) => state.loading);
  const error = usePluginsStore((state) => state.error);
  const loadOverview = usePluginsStore((state) => state.loadOverview);

  useEffect(() => {
    void loadOverview();
  }, [loadOverview]);

  const waitingInitial = !overview && (loading || !error);
  const descriptor = plugin
    ? (overview?.plugins.find((entry) => entry.id === plugin) ?? null)
    : null;
  const displayName = plugin ? resolvePluginDisplayName(plugin, descriptor) : null;
  const regionLabel = !plugin
    ? "Plugins"
    : displayName
      ? `Plugin: ${displayName}`
      : waitingInitial
        ? "Plugin"
        : "Plugin not found";

  return (
    <section className="plugins-page" aria-label={regionLabel}>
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
  );
}
