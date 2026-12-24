import { createContext, useCallback, useContext, type ReactNode } from "react";
import { queryProjectScopes, type ApiFailure } from "../api";
import type { ProjectScopesQuery } from "../../../generated/ProjectScopesQuery";
import type { ProjectScopeCatalog } from "../../../generated/ProjectScopeCatalog";
import type { ProjectSettingsSelection } from "../../../generated/ProjectSettingsSelection";
import { useAsync, toFailure } from "../../../lib/useAsync";
import { navigate, useRoute, type AnySettingsSection, type SettingsSection } from "../../../product/state/route";

// Device and global-only pages deliberately edit this client's/environment's defaults and ignore project selection.
export const DEVICE_SETTINGS_SECTIONS: ReadonlySet<AnySettingsSection> = new Set([
  "general", "appearance", "keybindings", "account", "crew", "safety", "secrets", "budgets", "maintenance",
]);

/** Pages that show the scope line under the title (Applying settings for a project on a device). */
export const SCOPE_LINE_SECTIONS: ReadonlySet<SettingsSection> = new Set([
  "harness",
  "providers",
]);
/** Pages that hold project-scoped keys; a row shows where its value comes from only when the service scopes its key per project. */
export const INHERITANCE_SECTIONS: ReadonlySet<AnySettingsSection> = new Set(["harness", "providers", "chat", "projects", "source-control", "maintenance"]);

export interface SettingsScopeContextValue {
  inheritance: boolean;
  query: ProjectScopesQuery;
  catalog: ProjectScopeCatalog | null;
  loading: boolean;
  error: ApiFailure | null;
  active: boolean;
  select(next: ProjectSettingsSelection | undefined): void;
  reload(): void;
}

const DEVICE_SCOPE_CATALOG: ProjectScopeCatalog = {
  version: "",
  groups: [],
  metadata_complete: true,
  selection: { kind: "all_projects" },
};

const SettingsScopeContext = createContext<SettingsScopeContextValue | null>(null);

export function SettingsScopeProvider({ section, forceActive = false, children }: { section: AnySettingsSection; forceActive?: boolean; children: ReactNode }) {
  const route = useRoute();
  const active = forceActive || !DEVICE_SETTINGS_SECTIONS.has(section);
  const selection = route.name !== "settings" ? undefined : route.machine !== undefined
    // This app has no remote axis. Preserve its URL, but make scoped writes unavailable.
    ? { kind: "project_group" as const, group_key: `unavailable:machine:${route.machine}` } : route.selection;
  const query: ProjectScopesQuery = active && selection ? { selection } : {};
  const key = JSON.stringify(query);
  const result = useAsync(`settings-scope:${key}`, async (signal) => {
    try {
      return { key, catalog: await queryProjectScopes(query, signal), error: null };
    } catch (error) {
      return { key, catalog: null, error: toFailure(error) };
    }
  }, { keep: true, enabled: active });
  // Never expose the preceding selection while its replacement request starts.
  const current = active && result.data?.key === key;
  const row = route.name === "settings" && route.section === section ? route.row : undefined;
  const tab = route.name === "settings" && route.section === section ? route.tab : undefined;
  const select = useCallback((next: ProjectSettingsSelection | undefined) => {
    navigate({ name: "settings", section, row, ...(tab ? { tab } : {}), selection: next, machine: undefined });
  }, [section, row, tab]);
  const { reload: reloadScope } = result;
  const reload = useCallback(() => {
    if (active) void reloadScope();
  }, [active, reloadScope]);
  const value: SettingsScopeContextValue = {
    inheritance: INHERITANCE_SECTIONS.has(section),
    query,
    catalog: active ? (current ? result.data!.catalog : null) : DEVICE_SCOPE_CATALOG,
    loading: active ? (!current || result.refreshing) : false,
    error: active && current ? result.data!.error : null,
    active,
    select,
    reload,
  };
  return <SettingsScopeContext.Provider value={value}>{children}</SettingsScopeContext.Provider>;
}

/** Null keeps existing standalone project dialogs under their explicit project owner. */
export function useSettingsScope(): SettingsScopeContextValue | null {
  return useContext(SettingsScopeContext);
}
