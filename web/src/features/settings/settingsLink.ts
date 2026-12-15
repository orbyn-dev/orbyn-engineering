import type { Route, SettingsSection } from "../../product/state/route";

/** Preserve even an unavailable scope. Only a deliberate scope selection can replace it. */
export function settingsLink(route: Route, section: SettingsSection, id?: string) {
  const scope = route.name === "settings" ? { selection: route.selection, machine: route.machine } : {};
  const row = section !== "crew" && id?.startsWith(section + "-") ? id.slice(section.length + 1) : undefined;
  return { name: "settings" as const, section, ...scope, ...(row ? { row } : {}) };
}
