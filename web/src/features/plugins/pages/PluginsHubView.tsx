import { ArrowRight, RefreshCw, SlidersHorizontal } from "lucide-react";
import { useContext, useId, useMemo, useState } from "react";
import type { PluginDescriptor, PluginGroup } from "../../../api/types";
import { navigate, routeHref, type Route } from "../../../product/state/route";
import { NarrowBack } from "../../../product/ui/states";
import { Button, LinkButton } from "../../../ui/controls";
import { SearchPill, ToggleSwitch } from "../../../ui/native";
import { tabKeys } from "../../../ui/tabKeys";
import { useSnapshot } from "../../snapshot";
import { usePluginsStore } from "../state/pluginsStore";
import { AddPluginDialog } from "../ui/AddPluginDialog";
import { PluginBadge, iconForPlugin } from "../ui/PluginBadge";
import { PluginsRetryContext } from "../ui/PluginDetailChrome";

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
  const snapshotStatus = useSnapshot((state) => state.status);
  const snapshotState = useSnapshot((state) => state.state);
  const snapshotUnavailable =
    plugin.id === "snap_shot" &&
    (snapshotStatus === "hidden" || (snapshotStatus === "ready" && !snapshotState?.supported));
  const statusNoteId = useId();
  const statusNote = snapshotUnavailable
    ? { state: "unavailable" as const, text: "Desktop app required" }
    : saving
      ? { state: "saving" as const, text: "Saving…" }
      : null;
  const Icon = iconForPlugin(plugin.id, plugin.source);
  const target = detailRouteFor(plugin);
  const href = routeHref(target);
  const actionLabel = plugin.configurable ? "Configure" : "Open";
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
            ariaDescribedBy={statusNote ? statusNoteId : undefined}
            checked={snapshotUnavailable ? false : plugin.enabled}
            disabled={saving || snapshotUnavailable}
            onChange={(next) => {
              void togglePlugin(plugin.id, next);
            }}
          />
          {statusNote ? (
            <span
              id={statusNoteId}
              className="plugin-card-status-note"
              role={statusNote.state === "saving" ? "status" : undefined}
              data-plugin-switch-state={statusNote.state}
            >
              {statusNote.text}
            </span>
          ) : null}
        </div>

        <LinkButton
          small
          tone="quiet"
          href={href}
          aria-label={`${actionLabel} ${plugin.name}`}
          onClick={(event) => {
            if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
            event.preventDefault();
            navigate(target);
          }}
        >
          {actionLabel}
        </LinkButton>
      </div>
    </article>
  );
}

export function PluginsHubView() {
  const overview = usePluginsStore((state) => state.overview);
  const overviewStale = usePluginsStore((state) => state.overviewStale);
  const loading = usePluginsStore((state) => state.loading);
  const error = usePluginsStore((state) => state.error);
  const loadOverview = usePluginsStore((state) => state.loadOverview);
  const retryWithFocus = useContext(PluginsRetryContext);

  const [tab, setTab] = useState<FilterTab>("all");
  const [query, setQuery] = useState("");
  const [addOpen, setAddOpen] = useState(false);
  const baseId = useId();
  const panelId = `${baseId}-panel`;

  const hasOverview = overview !== null;
  const isCatalogStale = hasOverview && overviewStale;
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

  const tabs: { id: FilterTab; label: string; count: number | null }[] = [
    { id: "all", label: "All", count: hasOverview ? counts.all : null },
    { id: "builtin", label: "Built-in", count: hasOverview ? counts.builtin : null },
    { id: "beta", label: "Beta", count: hasOverview ? counts.beta : null },
    { id: "installed", label: "Installed", count: hasOverview ? counts.installed : null },
  ];

  const installedGroups = useMemo(() => {
    const mcp = installedItems.filter((p) => p.source === "mcp" || p.id.startsWith("mcp:"));
    const connectors = installedItems.filter(
      (p) => p.source === "connector" || p.id.startsWith("connector:"),
    );
    const providers = installedItems.filter(
      (p) =>
        p.source === "antigravity" ||
        p.source === "claude" ||
        p.id.startsWith("antigravity:") ||
        p.id.startsWith("claude:"),
    );
    const knownIds = new Set([...mcp, ...connectors, ...providers].map((p) => p.id));
    const other = installedItems.filter((p) => !knownIds.has(p.id));
    return [
      {
        id: "mcp",
        label: "MCP Servers",
        emptyNote: "CLI tool servers",
        route: { name: "plugins", plugin: "mcp" } as Route,
        items: mcp,
      },
      {
        id: "connectors",
        label: "Connectors",
        emptyNote: "Account integrations",
        route: { name: "plugins", plugin: "connectors" } as Route,
        items: connectors,
      },
      {
        id: "provider_plugins",
        label: "Provider Plugins",
        emptyNote: "Skill bundles",
        route: { name: "plugins", plugin: "provider_plugins" } as Route,
        items: [...providers, ...other],
      },
    ];
  }, [installedItems]);

  const showInstalledSection =
    installedItems.length > 0 || (hasOverview && tab === "installed" && !normalizedQuery);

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
            aria-disabled={loading || undefined}
            aria-busy={loading || undefined}
            onClick={() => {
              if (!loading) void loadOverview();
            }}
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
              {item.count !== null ? (
                <>
                  {" "}
                  <span className="plugins-tab-count">{item.count}</span>
                </>
              ) : null}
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
            <div
              className="plugins-banner plugins-banner-err"
              role="alert"
              data-plugins-error="overview"
              data-plugins-stale={isCatalogStale ? "true" : undefined}
            >
              <div className="plugins-banner-copy">
                <span>{error.message}</span>
                {isCatalogStale ? (
                  <span className="plugins-banner-note">
                    Showing last loaded catalog — counts may be stale.
                  </span>
                ) : null}
              </div>
              <Button
                small
                onClick={(event) => {
                  const retry = () => void loadOverview();
                  if (retryWithFocus) retryWithFocus(event.currentTarget, retry);
                  else retry();
                }}
              >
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

              {installedItems.length === 0 ? (
                <div className="plugins-quick-links">
                  {installedGroups.map((group) => (
                    <a
                      key={group.id}
                      className="plugin-quick-card"
                      href={routeHref(group.route)}
                      onClick={(event) => go(event, group.route)}
                    >
                      <span className="plugin-quick-copy">
                        <strong>{group.label}</strong>
                        <span>0 installed · {group.emptyNote}</span>
                      </span>
                      <ArrowRight size={14} aria-hidden />
                    </a>
                  ))}
                </div>
              ) : (
                <div className="plugins-subsections">
                  {installedGroups
                    .filter((group) => group.items.length > 0)
                    .map((group) => (
                      <div key={group.id} className="plugins-subsection">
                        <div className="plugins-subsection-head">
                          <div className="plugins-subsection-title">
                            <h3>{group.label}</h3>
                            <span className="plugins-section-count">{group.items.length}</span>
                          </div>
                          <a
                            className="plugins-subsection-manage"
                            href={routeHref(group.route)}
                            aria-label={`Manage ${group.label}`}
                            onClick={(event) => go(event, group.route)}
                          >
                            <span>Manage</span>
                            <ArrowRight size={13} aria-hidden />
                          </a>
                        </div>
                        <div className="plugins-grid">
                          {group.items.map((plugin) => (
                            <PluginCard key={plugin.id} plugin={plugin} />
                          ))}
                        </div>
                      </div>
                    ))}
                </div>
              )}
            </section>
          ) : null}

          {!hasOverview && !error ? (
            <div className="loading" role="status" aria-busy="true">
              <span className="muted">Loading plugins…</span>
              <div className="skeleton" aria-hidden="true" />
              <div className="skeleton" aria-hidden="true" />
              <div className="skeleton" aria-hidden="true" />
            </div>
          ) : null}

          {hasOverview && filtered.length === 0 && !showInstalledSection ? (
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
