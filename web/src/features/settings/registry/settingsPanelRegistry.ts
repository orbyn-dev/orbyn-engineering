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

/** Complete compiled fallback map for all 21 Settings sections (direct + rollback). */
export const LEGACY_SETTINGS_VIEWS: Readonly<Record<SettingsSection, SettingsPanelComponent>> =
  Object.freeze({
    general: GeneralSection,
    account: AccountSection,
    connections: ConnectionsSection,
    appearance: AppearanceSection,
    chat: ChatSection,
    diffs: DiffsSection,
    tasks: ScheduledTaskDefaults,
    "source-control": SourceControlSection,
    worktrees: WorktreesSection,
    browser: BrowserProfilesSection,
    crew: CrewSettingsSection,
    secrets: SecretsSection,
    labs: LabsSection,
    about: AboutSection,
    archive: ArchiveSettingsLink,
    keybindings: KeybindingsSection,
    providers: ProvidersSection,
    tools: ToolsConnectorsSection,
    threads: ThreadsSection,
    projects: ProjectsSection,
    maintenance: MaintenanceSection,
  });

/** The 13 low-risk Settings panels registered on the compiled Kernel panel registry. */
export const MIGRATED_SETTINGS_PANELS: readonly CompiledPanelEntry<
  MigratedSettingsSection,
  Record<string, never>
>[] = [
  { id: "general", clientView: "settings.general.v1", Component: GeneralSection },
  { id: "chat", clientView: "settings.chat.v1", Component: ChatSection },
  { id: "diffs", clientView: "settings.diffs.v1", Component: DiffsSection },
  { id: "worktrees", clientView: "settings.worktrees.v1", Component: WorktreesSection },
  { id: "source-control", clientView: "settings.source-control.v1", Component: SourceControlSection },
  { id: "tasks", clientView: "settings.tasks.v1", Component: ScheduledTaskDefaults },
  { id: "threads", clientView: "settings.threads.v1", Component: ThreadsSection },
  { id: "about", clientView: "settings.about.v1", Component: AboutSection },
  { id: "archive", clientView: "settings.archive.v1", Component: ArchiveSettingsLink },
  { id: "keybindings", clientView: "settings.keybindings.v1", Component: KeybindingsSection },
  { id: "browser", clientView: "settings.browser.v1", Component: BrowserProfilesSection },
  { id: "labs", clientView: "settings.labs.v1", Component: LabsSection },
  { id: "tools", clientView: "settings.tools.v1", Component: ToolsConnectorsSection },
];

export const SETTINGS_PANEL_REGISTRY = createCompiledPanelRegistry<
  MigratedSettingsSection,
  Record<string, never>
>(MIGRATED_SETTINGS_PANELS);

let kernelSettingsPanelsOverride: boolean | null = null;

export function isKernelSettingsPanelsEnabled(): boolean {
  return kernelSettingsPanelsOverride ?? true;
}

export function setKernelSettingsPanelsEnabledForTest(enabled: boolean | null): void {
  kernelSettingsPanelsOverride = enabled;
}

export interface ResolvedSettingsPanel {
  readonly Component: SettingsPanelComponent;
  readonly fallback: SettingsPanelComponent;
  readonly isRegistryBacked: boolean;
}

export function resolveSettingsSectionPanel(
  section: SettingsSection,
  options?: { readonly useRegistry?: boolean; readonly clientView?: string | null },
): ResolvedSettingsPanel {
  const fallback = LEGACY_SETTINGS_VIEWS[section];
  const useRegistry = options?.useRegistry ?? isKernelSettingsPanelsEnabled();
  if (!useRegistry || !SETTINGS_PANEL_REGISTRY.resolveById(section)) {
    return { Component: fallback, fallback, isRegistryBacked: false };
  }
  const resolution = SETTINGS_PANEL_REGISTRY.resolve(
    section,
    options?.clientView ? { client_view: options.clientView } : undefined,
  );
  if (resolution.Component) {
    return { Component: resolution.Component, fallback, isRegistryBacked: true };
  }
  return { Component: fallback, fallback, isRegistryBacked: false };
}
