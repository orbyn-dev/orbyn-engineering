import type { ComponentType } from "react";
import type { SettingsSection } from "../../../product/state/route";
import { AccountSection } from "../../account";
import { CrewSettingsSection } from "../../crew";
import { createCompiledPanelRegistry, type CompiledPanelEntry } from "../../plugins";
import { MaintenanceSection } from "../maintenance/Maintenance";
import { AppearanceSection } from "../pages/Appearance";
import { KeybindingsSection } from "../pages/Keybindings";
import { ThreadsSection } from "../pages/Threads";
import { ProjectsSection } from "../projects/Projects";
import { ProvidersSection } from "../providers/Providers";
import { SecretsSection } from "../secrets/SecretsSection";
import { AboutSection } from "../sections/AboutSection";
import { ChatSection } from "../sections/ChatSection";
import { DiffsSection } from "../sections/DiffsSection";
import { GeneralSection } from "../sections/GeneralSection";
import { SourceControlSection } from "../sections/SourceControlSection";
import { WorktreesSection } from "../sections/WorktreesSection";

export type SettingsPanelComponent = ComponentType<Record<string, never>>;

type SettingsPanelEntry = CompiledPanelEntry<SettingsSection, Record<string, never>>;

/** Single compiled table of every Settings section. */
export const SETTINGS_PANELS: readonly SettingsPanelEntry[] = Object.freeze([
  { id: "general", Component: GeneralSection },
  { id: "account", Component: AccountSection },
  { id: "appearance", Component: AppearanceSection },
  { id: "chat", Component: ChatSection },
  { id: "diffs", Component: DiffsSection },
  { id: "source-control", Component: SourceControlSection },
  { id: "worktrees", Component: WorktreesSection },
  { id: "crew", Component: CrewSettingsSection },
  { id: "secrets", Component: SecretsSection },
  { id: "about", Component: AboutSection },
  { id: "keybindings", Component: KeybindingsSection },
  { id: "providers", Component: ProvidersSection },
  { id: "threads", Component: ThreadsSection },
  { id: "projects", Component: ProjectsSection },
  { id: "maintenance", Component: MaintenanceSection },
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
  readonly fallback: SettingsPanelComponent;
  readonly isRegistryBacked: boolean;
}

export function resolveSettingsSectionPanel(section: SettingsSection): ResolvedSettingsPanel {
  const Component = SETTINGS_VIEWS[section];
  return { Component, fallback: Component, isRegistryBacked: true };
}
