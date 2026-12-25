import type { Route, SettingsSection } from "../../product/state/route";

const SETTING_ID_PREFIX_RE = /^(?:general|appearance|chat|crew|harness|providers|source-control|projects|safety|secrets|budgets|keybindings|account|maintenance)-/;

/** Extracts the URL row key from a setting search id (e.g. `source-control-branch-prefix` -> `branch-prefix`). */
export function rowKeyForSettingId(id: string): string | undefined {
  const stripped = id.replace(SETTING_ID_PREFIX_RE, "");
  return stripped && stripped !== id ? stripped : undefined;
}

/** Preserve even an unavailable scope. Only a deliberate scope selection can replace it. */
export function settingsLink(route: Route, section: SettingsSection, id?: string) {
  const scope = route.name === "settings" ? { selection: route.selection, machine: route.machine } : {};
  const row = section !== "crew" && id ? rowKeyForSettingId(id) : undefined;
  return { name: "settings" as const, section, ...scope, ...(row ? { row } : {}) };
}
