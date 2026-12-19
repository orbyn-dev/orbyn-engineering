import { createElement, type ComponentType } from "react";
import { routeHref, type SettingsSection } from "../../../product/state/route";
import { LinkButton } from "../../../ui/controls";
import { AccountSection } from "../../account";
import { CrewSettingsSection } from "../../crew";
import { createCompiledPanelRegistry, type CompiledPanelEntry } from "../../plugins";
import { BrowserProfilesSection } from "../browser/BrowserProfiles";
import { ConnectionsSection } from "../connections/ConnectionsSection";
import { MaintenanceSection } from "../maintenance/Maintenance";
import { AppearanceSection } from "../pages/Appearance";
import { KeybindingsSection } from "../pages/Keybindings";
import { ThreadsSection } from "../pages/Threads";
import { ProjectsSection } from "../projects/Projects";
import { ProvidersSection } from "../providers/Providers";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { ScheduledTaskDefaults } from "../scheduled-tasks/ScheduledTasks";
import { SecretsSection } from "../secrets/SecretsSection";
import { AboutSection } from "../sections/AboutSection";
import { ChatSection } from "../sections/ChatSection";
import { DiffsSection } from "../sections/DiffsSection";
import { GeneralSection } from "../sections/GeneralSection";
import { LabsSection } from "../sections/LabsSection";
import { SourceControlSection } from "../sections/SourceControlSection";
import { WorktreesSection } from "../sections/WorktreesSection";
import { ToolsConnectorsSection } from "../tools-connectors/ToolsConnectors";

export type SettingsPanelComponent = ComponentType<Record<string, never>>;

export type MigratedSettingsSection =
  | "general"
  | "chat"
  | "diffs"
  | "worktrees"
  | "source-control"
  | "tasks"
  | "threads"
  | "about"
  | "archive"
  | "keybindings"
  | "browser"
  | "labs"
  | "tools";

function ArchiveSettingsLink() {
  return createElement(
    SettingGroup,
    null,
    createElement(
      SettingRow,
      {
        title: "Archived chats",
        description: "View, restore, or permanently delete archived conversations.",
      },
      createElement(LinkButton, { href: routeHref({ name: "archive" }) }, "Open archive"),
    ),
  );
}

type SettingsPanelEntry = CompiledPanelEntry<SettingsSection, Record<string, never>>;

/** Single compiled table of every Settings section and its client view when one exists. */
export const SETTINGS_PANELS: readonly SettingsPanelEntry[] = Object.freeze([
  { id: "general", clientView: "settings.general.v1", Component: GeneralSection },
  { id: "account", Component: AccountSection },
  { id: "connections", Component: ConnectionsSection },
  { id: "appearance", Component: AppearanceSection },
  { id: "chat", clientView: "settings.chat.v1", Component: ChatSection },
  { id: "diffs", clientView: "settings.diffs.v1", Component: DiffsSection },
  { id: "tasks", clientView: "settings.tasks.v1", Component: ScheduledTaskDefaults },
  { id: "source-control", clientView: "settings.source-control.v1", Component: SourceControlSection },
  { id: "worktrees", clientView: "settings.worktrees.v1", Component: WorktreesSection },
  { id: "browser", clientView: "settings.browser.v1", Component: BrowserProfilesSection },
  { id: "crew", Component: CrewSettingsSection },
  { id: "secrets", Component: SecretsSection },
  { id: "labs", clientView: "settings.labs.v1", Component: LabsSection },
  { id: "about", clientView: "settings.about.v1", Component: AboutSection },
  { id: "archive", clientView: "settings.archive.v1", Component: ArchiveSettingsLink },
  { id: "keybindings", clientView: "settings.keybindings.v1", Component: KeybindingsSection },
  { id: "providers", Component: ProvidersSection },
  { id: "tools", clientView: "settings.tools.v1", Component: ToolsConnectorsSection },
  { id: "threads", clientView: "settings.threads.v1", Component: ThreadsSection },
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
