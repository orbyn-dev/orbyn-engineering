import { ArrowRight, RefreshCw, SlidersHorizontal } from "lucide-react";
import { useId, useMemo, useState } from "react";
import type { PluginDescriptor, PluginGroup } from "../../../api/types";
import { navigate, routeHref, type Route } from "../../../product/state/route";
import { NarrowBack } from "../../../product/ui/states";
import { Button, LinkButton } from "../../../ui/controls";
import { SearchPill, ToggleSwitch } from "../../../ui/native";
import { tabKeys } from "../../../ui/tabKeys";
import { usePluginsStore } from "../state/pluginsStore";
import { AddPluginDialog } from "../ui/AddPluginDialog";
import { PluginBadge, iconForPlugin } from "../ui/PluginBadge";

type FilterTab = "all" | PluginGroup;

const CORE_PILLAR_IDS = new Set([
  "crew",
  "source_control",
  "worktrees",
  "memory",
  "skills",
  "scheduled_tasks",
  "providers",
]);

/** Retired placeholder entries stay reachable by direct URL but do not clutter the hub catalog. */
const RETIRED_HUB_IDS = new Set(["labs"]);

function detailRouteFor(plugin: PluginDescriptor): Route {
  if (plugin.group !== "installed") {
    return { name: "plugins", plugin: plugin.id };
  }
  if (plugin.source === "mcp" || plugin.id.startsWith("mcp:")) {
    return { name: "plugins", plugin: "mcp" };
  }
  if (plugin.source === "connector" || plugin.id.startsWith("connector:")) {
    return { name: "plugins", plugin: "connectors" };
  }
  return { name: "plugins", plugin: "provider_plugins" };
}

function PluginCard({
  plugin,
  groupedSection,
}: {
  plugin: PluginDescriptor;
  groupedSection?: "builtin" | "beta";
}) {
  const togglePlugin = usePluginsStore((state) => state.togglePlugin);
  const saving = usePluginsStore((state) => state.savingIds[plugin.id] === true);
  const Icon = iconForPlugin(plugin.id, plugin.source);
  const target = detailRouteFor(plugin);
  const href = routeHref(target);
  const badge = plugin.status_badge?.trim().toLowerCase();
  const showBadge =
    !(groupedSection === "builtin" && badge === "built-in") &&
    !(groupedSection === "beta" && badge === "beta");

  return (
    <article className="plugin-card" aria-label={plugin.name}>
      <div className="plugin-card-top">
        <div className="plugin-card-identity">
          <span className="plugin-icon-box" aria-hidden>
            <Icon size={16} />
          </span>
          <div className="plugin-card-headings">
            <div className="plugin-card-title-row">
              <h3>{plugin.name}</h3>
              {showBadge ? <PluginBadge plugin={plugin} /> : null}
            </div>
            <p className="plugin-card-desc">{plugin.description}</p>
          </div>
        </div>
      </div>

      <div className="plugin-card-foot">
        <div className="plugins-grant-actions">
          <ToggleSwitch
            className="plugin-card-toggle"
            hideLabel
            label={`Enable ${plugin.name}`}
            checked={plugin.enabled}
            disabled={saving}
            onChange={(next) => {
              void togglePlugin(plugin.id, next);
            }}
          />
        </div>

        <LinkButton
          small
          tone="quiet"
          href={href}
          onClick={(event) => {
            if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
            event.preventDefault();
            navigate(target);
          }}
        >
          {plugin.configurable ? "Configure" : "Open"}
        </LinkButton>
      </div>
    </article>
  );
}

export function PluginsHubView() {
  const overview = usePluginsStore((state) => state.overview);
  const loading = usePluginsStore((state) => state.loading);
  const error = usePluginsStore((state) => state.error);
  const loadOverview = usePluginsStore((state) => state.loadOverview);

  const [tab, setTab] = useState<FilterTab>("all");
  const [query, setQuery] = useState("");
  const [addOpen, setAddOpen] = useState(false);
  const baseId = useId();
  const panelId = `${baseId}-panel`;

  const catalog = useMemo(
    () =>
      (overview?.plugins ?? []).filter(
        (plugin) => !CORE_PILLAR_IDS.has(plugin.id) && !RETIRED_HUB_IDS.has(plugin.id),
      ),
    [overview?.plugins],
  );

  const counts = useMemo(
    () => ({
      all: catalog.length,
      builtin: catalog.filter((p) => p.group === "builtin").length,
      beta: catalog.filter((p) => p.group === "beta").length,
      installed: catalog.filter((p) => p.group === "installed").length,
    }),
    [catalog],
  );

  const normalizedQuery = query.trim().toLowerCase();
  const filtered = useMemo(() => {
    return catalog.filter((plugin) => {
      if (tab !== "all" && plugin.group !== tab) return false;
      if (!normalizedQuery) return true;
      return `${plugin.name} ${plugin.description} ${plugin.status_badge ?? ""} ${plugin.id}`
        .toLowerCase()
        .includes(normalizedQuery);
    });
  }, [catalog, tab, normalizedQuery]);

  const builtinItems = filtered.filter((p) => p.group === "builtin");
  const betaItems = filtered.filter((p) => p.group === "beta");
  const installedItems = filtered.filter((p) => p.group === "installed");

  const tabs: { id: FilterTab; label: string; count: number }[] = [
    { id: "all", label: "All", count: counts.all },
    { id: "builtin", label: "Built-in", count: counts.builtin },
    { id: "beta", label: "Beta", count: counts.beta },
    { id: "installed", label: "Installed", count: counts.installed },
  ];

  const installedCounts = useMemo(
    () => ({
      mcp: catalog.filter((p) => p.source === "mcp" || p.id.startsWith("mcp:")).length,
      connectors: catalog.filter((p) => p.source === "connector" || p.id.startsWith("connector:"))
        .length,
      providers: catalog.filter(
        (p) =>
          p.source === "antigravity" ||
          p.source === "claude" ||
          p.id.startsWith("antigravity:") ||
          p.id.startsWith("claude:"),
      ).length,
    }),
    [catalog],
  );

  const showInstalledSection =
    installedItems.length > 0 || (Boolean(overview) && tab === "installed" && !normalizedQuery);

  const go = (event: React.MouseEvent<HTMLAnchorElement>, target: Route) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    navigate(target);
  };

  return (
    <>
      <header className="plugins-header">
        <div className="plugins-header-lead">
          <NarrowBack />
          <div className="plugins-title-block">
            <h1 data-page-title tabIndex={-1}>
              Plugins
            </h1>
          </div>
        </div>

        <div className="plugins-header-actions">
          <Button
            small
            icon={<RefreshCw size={13} aria-hidden />}
            disabled={loading}
            onClick={() => void loadOverview()}
          >
            Refresh
          </Button>
          <Button
            small
            tone="primary"
            icon={<SlidersHorizontal size={13} aria-hidden />}
            onClick={() => setAddOpen(true)}
          >
            Manage sources
          </Button>
        </div>
      </header>

      <div className="plugins-toolbar">
        <div
          className="plugins-tabs"
          role="tablist"
          aria-label="Plugin groups"
          onKeyDown={(event) => tabKeys(event, (index) => setTab(tabs[index]?.id ?? "all"))}
        >
          {tabs.map((item) => (
            <button
              key={item.id}
              id={`${baseId}-tab-${item.id}`}
              type="button"
              role="tab"
              className="plugins-tab"
              aria-selected={tab === item.id}
              aria-controls={panelId}
              tabIndex={tab === item.id ? 0 : -1}
              onClick={() => setTab(item.id)}
            >
              <span>{item.label}</span>
              <span className="plugins-tab-count">{item.count}</span>
            </button>
          ))}
        </div>

        <div className="plugins-search-wrap">
          <SearchPill
            ariaLabel="Filter plugins"
            placeholder="Filter plugins…"
            value={query}
            onChange={setQuery}
            onClear={() => setQuery("")}
          />
        </div>
      </div>

      <div
        id={panelId}
        role="tabpanel"
        aria-labelledby={`${baseId}-tab-${tab}`}
        className="plugins-scroll"
      >
        <div className="plugins-stack">
          {error ? (
            <div className="plugins-banner plugins-banner-err" role="alert" data-plugins-error="overview">
              <span>{error.message}</span>
              <Button small onClick={() => void loadOverview()}>
                Retry
              </Button>
            </div>
          ) : null}

          {builtinItems.length > 0 ? (
            <section className="plugins-section" aria-label="Built-in">
              <div className="plugins-section-head">
                <h2>Built-in</h2>
                <span className="plugins-section-count">{builtinItems.length}</span>
              </div>
              <div className="plugins-grid">
                {builtinItems.map((plugin) => (
                  <PluginCard key={plugin.id} plugin={plugin} groupedSection="builtin" />
                ))}
              </div>
            </section>
          ) : null}

          {betaItems.length > 0 ? (
            <section className="plugins-section" aria-label="Beta">
              <div className="plugins-section-head">
                <h2>Beta</h2>
                <span className="plugins-section-count">{betaItems.length}</span>
              </div>
              <div className="plugins-grid">
                {betaItems.map((plugin) => (
                  <PluginCard key={plugin.id} plugin={plugin} groupedSection="beta" />
                ))}
              </div>
            </section>
          ) : null}

          {showInstalledSection ? (
            <section className="plugins-section" aria-label="Installed & External">
              <div className="plugins-section-head">
                <h2>Installed &amp; External</h2>
                <span className="plugins-section-count">{installedItems.length}</span>
              </div>

              <div className="plugins-quick-links">
                <a
                  className="plugin-quick-card"
                  href={routeHref({ name: "plugins", plugin: "mcp" })}
                  onClick={(event) => go(event, { name: "plugins", plugin: "mcp" })}
                >
                  <span className="plugin-quick-copy">
                    <strong>MCP Servers</strong>
                    <span>{installedCounts.mcp} configured · CLI tool servers</span>
                  </span>
                  <ArrowRight size={14} aria-hidden />
                </a>
                <a
                  className="plugin-quick-card"
                  href={routeHref({ name: "plugins", plugin: "connectors" })}
                  onClick={(event) => go(event, { name: "plugins", plugin: "connectors" })}
                >
                  <span className="plugin-quick-copy">
                    <strong>Connectors</strong>
                    <span>{installedCounts.connectors} installed · Account integrations</span>
                  </span>
                  <ArrowRight size={14} aria-hidden />
                </a>
                <a
                  className="plugin-quick-card"
                  href={routeHref({ name: "plugins", plugin: "provider_plugins" })}
                  onClick={(event) =>
                    go(event, { name: "plugins", plugin: "provider_plugins" })
                  }
                >
                  <span className="plugin-quick-copy">
                    <strong>Provider Plugins</strong>
                    <span>{installedCounts.providers} installed · Skill bundles</span>
                  </span>
                  <ArrowRight size={14} aria-hidden />
                </a>
              </div>

              {installedItems.length > 0 ? (
                <div className="plugins-grid">
                  {installedItems.map((plugin) => (
                    <PluginCard key={plugin.id} plugin={plugin} />
                  ))}
                </div>
              ) : null}
            </section>
          ) : null}

          {!overview && !error ? (
            <div className="loading" role="status" aria-busy="true">
              <span className="muted">Loading plugins…</span>
              <div className="skeleton" aria-hidden="true" />
              <div className="skeleton" aria-hidden="true" />
              <div className="skeleton" aria-hidden="true" />
            </div>
          ) : null}

          {overview && !loading && filtered.length === 0 && !showInstalledSection ? (
            <div className="plugins-empty" role="status">
              <strong>No matching plugins</strong>
              <span>
                {normalizedQuery
                  ? "Try clearing your search filter or switching plugin groups."
                  : "No plugins are available in this group."}
              </span>
            </div>
          ) : null}
        </div>
      </div>

      {addOpen ? <AddPluginDialog onClose={() => setAddOpen(false)} /> : null}
    </>
  );
}
