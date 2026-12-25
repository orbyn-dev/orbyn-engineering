import type { ComponentType } from "react";
import type { SettingsSection } from "../../../product/state/route";
import { CrewSettingsSection } from "../../crew";
import { createCompiledPanelRegistry, type CompiledPanelEntry } from "../../plugins";
import { ProvidersModelsHub } from "../hub/ProvidersModelsHub";
import { VaultSection } from "../secrets/VaultSection";
import { GeneralSection } from "../sections/GeneralSection";
import { PermissionsSafetySection } from "../hub/PermissionsSafetySection";
import {
  KeybindingsSettingsPanel,
  ProjectsSettingsPanel,
  SystemShortcutsSection,
} from "../hub/SystemShortcutsSection";

export type SettingsPanelComponent = ComponentType<Record<string, never>>;

type SettingsPanelEntry = CompiledPanelEntry<SettingsSection, Record<string, never>>;

/** Single compiled table of the consolidated Settings sections. */
export const SETTINGS_PANELS: readonly SettingsPanelEntry[] = Object.freeze([
  { id: "general", Component: GeneralSection },
  { id: "crew", Component: CrewSettingsSection },
  { id: "providers", Component: ProvidersModelsHub },
  { id: "projects", Component: ProjectsSettingsPanel },
  { id: "keybindings", Component: KeybindingsSettingsPanel },
  { id: "safety", Component: PermissionsSafetySection },
  { id: "secrets", Component: VaultSection },
  { id: "maintenance", Component: SystemShortcutsSection },
] as const);

export const SETTINGS_VIEWS: Readonly<Record<SettingsSection, SettingsPanelComponent>> =
  Object.freeze(
    Object.fromEntries(SETTINGS_PANELS.map((entry) => [entry.id, entry.Component])) as Record<
      SettingsSection,
      SettingsPanelComponent
    >,
  );

export const SETTINGS_PANEL_REGISTRY = createCompiledPanelRegistry<
  SettingsSection,
  Record<string, never>
>(SETTINGS_PANELS);

export interface ResolvedSettingsPanel {
  readonly Component: SettingsPanelComponent;
  readonly isRegistryBacked: boolean;
}

export function resolveSettingsSectionPanel(section: SettingsSection): ResolvedSettingsPanel {
  const Component = SETTINGS_VIEWS[section];
  return { Component, isRegistryBacked: true };
}
