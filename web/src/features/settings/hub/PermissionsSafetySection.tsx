import { useEffect, useId, useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import type { PermissionMode } from "../../../api/types";
import { ACCESS } from "../../../product/composer/access";
import { navigate, routeHref } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { LinkButton } from "../../../ui/controls";
import { NativeButton, StatusPill, ToggleSwitch } from "../../../ui/native";
import { useCrewProfiles } from "../../crew";
import { usePluginsStore } from "../../plugins";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { settingsLabel } from "../settingsSearch";
import { DesktopApp } from "../sections/DesktopApp";

const accessDescription = (mode: unknown) => (typeof mode === "string" && mode in ACCESS ? ACCESS[mode as PermissionMode].description : "How much freedom agents get before asking you.");

/** Unified Permissions & Safety hub: access mode, worktrees, Computer Use TCC, protected apps, and guardrails. */
export function PermissionsSafetySection() {
  const excludedApps = useUi((state) => state.snapshotExcludedApps);
  const setPrefs = useUi((state) => state.setPrefs);
  const computerUse = usePluginsStore((state) => state.overview?.computer_use ?? null);
  const loadOverview = usePluginsStore((state) => state.loadOverview);
  const saveComputerConfig = usePluginsStore((state) => state.saveComputerConfig);
  const globalCrew = useCrewProfiles((state) => state.global);
  const setGlobalCrew = useCrewProfiles((state) => state.setGlobal);
  const [newApp, setNewApp] = useState("");
  const inputId = useId();
  useEffect(() => { if (!computerUse) void loadOverview(); }, [computerUse, loadOverview]);

  const addProtectedApp = () => {
    const trimmed = newApp.trim();
    if (!trimmed) return;
    if (!excludedApps.some((entry) => entry.toLowerCase() === trimmed.toLowerCase())) setPrefs({ snapshotExcludedApps: [...excludedApps, trimmed] });
    setNewApp("");
  };

  return (
    <>
      <PreferenceGroups groups={[{
        title: "Access & worktree isolation",
        rows: [
          { key: "default_permission_mode", title: settingsLabel("chat-default-access-mode"), describe: (v) => accessDescription(v("default_permission_mode")), options: [{ value: "supervised", label: "Supervised" }, { value: "auto_edits", label: "Auto-accept edits" }, { value: "auto", label: "Auto" }, { value: "full_access", label: "Full access" }] },
          { key: "default_thread_env_mode", title: settingsLabel("chat-new-threads-start-in"), description: "Work in your current folder, or in an isolated copy (worktree).", options: [{ value: "local", label: "Current checkout" }, { value: "worktree", label: "A new worktree" }] },
        ],
      }]} />
      <DesktopApp mode="permissions" />
      <SettingGroup title="Computer Use & macOS permissions">
        <SettingRow title="Computer Use" description="Screen observation, guidance overlays, and macOS Accessibility & Screen Recording permissions.">
          <StatusPill tone={computerUse?.enabled ? "done" : "idle"} label={computerUse?.enabled ? `Enabled (${computerUse.mode})` : "Off by default"} />
          <LinkButton small href={routeHref({ name: "plugins", plugin: "computer_use" })} onClick={(e) => { if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) { e.preventDefault(); navigate({ name: "plugins", plugin: "computer_use" }); } }}>Configure</LinkButton>
        </SettingRow>
        {computerUse ? (
          <>
            <SettingRow title="Auto-pause on pointer movement" description="Pause active desktop automation immediately when you move the mouse or press a key.">
              <ToggleSwitch className="setting-toggle-bare" label="Auto-pause on pointer movement" checked={computerUse.pointer_pause} onChange={(checked) => void saveComputerConfig({ ...computerUse, pointer_pause: checked })} />
            </SettingRow>
            <SettingRow title="Double-Esc panic abort" description="Press Escape twice to abort any active Computer Use sequence.">
              <ToggleSwitch className="setting-toggle-bare" label="Double-Esc panic abort" checked={computerUse.double_esc_abort} onChange={(checked) => void saveComputerConfig({ ...computerUse, double_esc_abort: checked })} />
            </SettingRow>
          </>
        ) : null}
      </SettingGroup>
      <SettingGroup title="Protected apps blocklist">
        <SettingRow settingId="safety-protected-apps" title={settingsLabel("safety-protected-apps")} description="Password managers and keychains are always blocked. Exclude additional apps from screen capture and desktop actions." stacked>
          <form className="settings-inline-add" onSubmit={(e) => { e.preventDefault(); addProtectedApp(); }}>
            <input id={inputId} type="text" aria-label="Add protected app" placeholder="e.g. 1Password, com.agilebits.onepassword7" value={newApp} onChange={(e) => setNewApp(e.target.value)} />
            <NativeButton type="submit" size="sm" variant="secondary" icon={<Plus size={13} aria-hidden />}>Add app</NativeButton>
          </form>
          {excludedApps.length > 0 ? (
            <ul className="settings-tag-list" aria-label="Protected apps">
              {excludedApps.map((app) => <li key={app} className="settings-tag-item"><span>{app}</span><NativeButton size="sm" variant="ghost" aria-label={`Remove protected app ${app}`} icon={<Trash2 size={12} aria-hidden />} onClick={() => setPrefs({ snapshotExcludedApps: excludedApps.filter((x) => x !== app) })} /></li>)}
            </ul>
          ) : <p className="setting-line-desc">No extra apps excluded yet (system keychains remain protected).</p>}
        </SettingRow>
      </SettingGroup>
      <SettingGroup title="Safety guardrails">
        <SettingRow settingId="safety-guardrails" title="Stall & crash-loop protection" description="Continuous watchdog pauses runaway worker loops automatically and preserves your worktree state."><StatusPill tone="done" label="Active" /></SettingRow>
        <SettingRow title="Chief wake ceiling" description="Maximum automatic Chief of Staff wakes before pausing for your check-in. Per-project overrides live in Crew & Bots.">
          <span className="unit-field"><input type="number" min={1} max={200} aria-label="Default Chief wake ceiling" value={globalCrew.turnLimit} onChange={(e) => { const n = Number(e.target.value); if (Number.isInteger(n) && n >= 1 && n <= 200) setGlobalCrew({ turnLimit: n }); }} /><span className="t3">wakes</span></span>
          <LinkButton small href={routeHref({ name: "settings", section: "crew" })} onClick={(e) => { if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) { e.preventDefault(); navigate({ name: "settings", section: "crew" }); } }}>Crew &amp; Bots</LinkButton>
        </SettingRow>
      </SettingGroup>
    </>
  );
}
