import { isMacClient } from "../../../lib/platform";
import { commandShortcutLabel, quickLauncherShortcutLabel, snapshotShortcutLabel } from "../../../product/shell/shortcutLabels";
import { useShortcuts } from "../../../product/shell/shortcuts";
import { useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { NativeButton } from "../../../ui/native";
import { AccountSection, useAccountGate } from "../../account";
import { MaintenanceSection } from "../maintenance/Maintenance";
import { KeybindingsSection } from "../pages/Keybindings";
import { ProjectsSection } from "../projects/Projects";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { SettingsScopeProvider, useSettingsScope } from "../rows/SettingsScopeContext";
import { DesktopApp } from "../sections/DesktopApp";

const CORE_SHORTCUTS = [
  ["dictate", "Dictate (in composer)", "Push-to-talk or toggle voice dictation from anywhere in a thread", "composer.dictate"],
  ["point-and-chat", "Point & Chat", "Capture any window or region directly into chat", "snapshot"],
  ["quick-launcher", "Quick Launcher", "Search chats or start a new one from anywhere", "quick-launcher"],
  ["sidebar", "Toggle Sidebar", "Show or collapse the workspace rail", "sidebar.toggle"],
  ["diff", "Toggle Diff", "Open or hide the Changes panel", "diff.toggle"],
  ["terminal", "Toggle Terminal", "Open or hide the integrated terminal", "terminal.toggle"],
] as const;

function ProjectsScopeBanner() {
  const route = useRoute(), scope = useSettingsScope();
  if (!scope?.active || route.name !== "settings" || (!route.selection && route.machine === undefined)) return null;
  return <SettingRow title="Filtered to one project" description="Showing project-scoped workspace settings from your current link."><NativeButton size="sm" variant="secondary" onClick={() => scope.select(undefined)}>Back to All projects</NativeButton></SettingRow>;
}

/** Dedicated Projects & workspaces Settings panel (split from System & Shortcuts). */
export function ProjectsSettingsPanel() {
  return (
    <SettingGroup title="Projects & workspaces">
      <SettingsScopeProvider section="projects" forceActive>
        <ProjectsScopeBanner />
        <ProjectsSection hideModelDefaults />
      </SettingsScopeProvider>
    </SettingGroup>
  );
}

/** Dedicated Keybindings Settings panel (split from System & Shortcuts). */
export function KeybindingsSettingsPanel() {
  const mac = isMacClient(), rules = useShortcuts();
  const quickLauncher = useUi((s) => s.quickLauncherShortcut), snapshot = useUi((s) => s.snapshotShortcut);
  const labelFor = (cmd: (typeof CORE_SHORTCUTS)[number][3]) =>
    cmd === "snapshot" ? snapshotShortcutLabel(snapshot, mac)
      : cmd === "quick-launcher" ? quickLauncherShortcutLabel(quickLauncher, mac)
        : (commandShortcutLabel(cmd, rules, mac) ?? "Not set");
  return (
    <>
      <SettingGroup title="Keyboard shortcuts">
        <div id="maintenance-shortcuts" tabIndex={-1} className="settings-shortcuts-summary" data-system-shortcuts="true">
          {CORE_SHORTCUTS.map(([id, label, detail, cmd]) => <SettingRow key={id} title={label} description={detail}><kbd className="settings-shortcut-cap">{labelFor(cmd)}</kbd></SettingRow>)}
        </div>
      </SettingGroup>
      <AdvancedGroup id="system-all-keybindings" label="Customize all keybindings" summary="Quick launcher hotkey, custom chords, and keybindings.json"><KeybindingsSection /></AdvancedGroup>
    </>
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
