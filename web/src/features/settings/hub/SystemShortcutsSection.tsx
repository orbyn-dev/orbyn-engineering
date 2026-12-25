import { useRoute } from "../../../product/state/route";
import { NativeButton } from "../../../ui/native";
import { AccountSection, useAccountGate } from "../../account";
import { MaintenanceSection } from "../maintenance/Maintenance";
import { KeybindingsSection } from "../pages/Keybindings";
import { ProjectsSection } from "../projects/Projects";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { SettingsScopeProvider, useSettingsScope } from "../rows/SettingsScopeContext";
import { DesktopApp } from "../sections/DesktopApp";

function ProjectsScopeBanner() {
  const route = useRoute(), scope = useSettingsScope();
  if (!scope?.active || route.name !== "settings" || (!route.selection && route.machine === undefined)) return null;
  return <SettingRow title="Filtered to one project" description="Showing project-scoped workspace settings from your current link."><NativeButton size="sm" variant="secondary" onClick={() => scope.select(undefined)}>Back to All projects</NativeButton></SettingRow>;
}

/** Dedicated Projects & workspaces Settings panel (split from System & Shortcuts). */
export function ProjectsSettingsPanel() {
  return (
    <SettingsScopeProvider section="projects" forceActive>
      <ProjectsScopeBanner />
      <ProjectsSection hideModelDefaults />
    </SettingsScopeProvider>
  );
}

/** Dedicated Keybindings Settings panel (split from System & Shortcuts). */
export function KeybindingsSettingsPanel() {
  return (
    <div id="maintenance-shortcuts" tabIndex={-1} data-system-shortcuts="true">
      <KeybindingsSection />
    </div>
  );
}

/** System tab: CLI, Account & Sync, Updates, Storage hygiene, Cleanup, Diagnostics & About. */
export function SystemShortcutsSection() {
  const account = useAccountGate();
  return (
    <>
      <DesktopApp mode="cli" />
      {account.on ? <SettingGroup title="Account & sync"><AccountSection /></SettingGroup> : null}
      <MaintenanceSection />
    </>
  );
}
