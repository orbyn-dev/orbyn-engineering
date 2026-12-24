import { isMacClient } from "../../../lib/platform";
import { commandShortcutLabel, quickLauncherShortcutLabel } from "../../../product/shell/shortcutLabels";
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
  ["point-and-chat", "Point & Chat", "Screen overlay and quick launcher", null],
  ["sidebar", "Toggle Sidebar", "Show or collapse the workspace rail", "sidebar.toggle"],
  ["diff", "Toggle Diff", "Open or hide the Changes panel", "diff.toggle"],
  ["terminal", "Toggle Terminal", "Open or hide the integrated terminal", "terminal.toggle"],
] as const;

function ProjectsScopeBanner() {
  const route = useRoute(), scope = useSettingsScope();
  if (!scope?.active || route.name !== "settings" || (!route.selection && route.machine === undefined)) return null;
  return <SettingRow title="Filtered to one project" description="Showing project-scoped workspace settings from your current link."><NativeButton size="sm" variant="secondary" onClick={() => scope.select(undefined)}>Back to All projects</NativeButton></SettingRow>;
}

/** Consolidated System & Shortcuts tab: unified shortcuts, CLI, Projects & Workspaces, Account & Sync, and Updates & About. */
export function SystemShortcutsSection() {
  const mac = isMacClient(), account = useAccountGate(), rules = useShortcuts(), quickLauncher = useUi((s) => s.quickLauncherShortcut);
  return (
    <>
      <SettingGroup title="Keyboard shortcuts">
        <div id="maintenance-shortcuts" tabIndex={-1} className="settings-shortcuts-summary" data-system-shortcuts="true">
          {CORE_SHORTCUTS.map(([id, label, detail, cmd]) => <SettingRow key={id} title={label} description={detail}><kbd className="settings-shortcut-cap">{cmd ? (commandShortcutLabel(cmd, rules, mac) ?? "Not set") : quickLauncherShortcutLabel(quickLauncher, mac)}</kbd></SettingRow>)}
        </div>
      </SettingGroup>
      <AdvancedGroup id="system-all-keybindings" label="Customize all keybindings" summary="Quick launcher hotkey, custom chords, and keybindings.json"><KeybindingsSection /></AdvancedGroup>
      <DesktopApp mode="cli" />
      <SettingGroup title="Projects & workspaces"><SettingsScopeProvider section="maintenance" forceActive><ProjectsScopeBanner /><ProjectsSection hideModelDefaults /></SettingsScopeProvider></SettingGroup>
      {account.on ? <SettingGroup title="Account & sync"><AccountSection /></SettingGroup> : null}
      <MaintenanceSection />
    </>
  );
}
