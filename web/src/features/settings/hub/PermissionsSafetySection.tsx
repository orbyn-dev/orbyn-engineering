import { useEffect, useId, useState } from "react";
import { Plus, ShieldCheck, Trash2 } from "lucide-react";
import type { PermissionMode } from "../../../api/types";
import { ACCESS } from "../../../product/composer/access";
import { navigate, routeHref, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { LinkButton } from "../../../ui/controls";
import { NativeButton, StatusPill, ToggleSwitch } from "../../../ui/native";
import { computerSafetyConfigure, getComputerUseTccStatus, isComputerSafetyHelperOwned, openComputerUseGrantCompanion, useComputerControlStore } from "../../computer";
import { DEFAULT_CHIEF_WAKE_CEILING, effectiveChiefWakeCeiling, useCrewProfiles } from "../../crew";
import { isPermissionsBridgeAvailable, usePluginsStore } from "../../plugins";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { SettingsBanner } from "../rows/SettingsBanner";
import { settingsLabel } from "../settingsSearch";

const accessDescription = (mode: unknown) => (typeof mode === "string" && mode in ACCESS ? ACCESS[mode as PermissionMode].description : "How much freedom agents get before asking you.");

/** Unified Permissions & Safety hub: access mode, worktrees, Computer Use TCC, protected apps, and guardrails. */
export function PermissionsSafetySection() {
  const route = useRoute(), projectId = route.name === "settings" && route.selection?.kind === "checkout" ? route.selection.project_id : null;
  const excludedApps = useUi((state) => state.snapshotExcludedApps), setPrefs = useUi((state) => state.setPrefs);
  const computerUse = usePluginsStore((state) => state.overview?.computer_use ?? null), permissions = usePluginsStore((state) => state.permissions);
  const savingComputerUse = usePluginsStore((state) => state.savingIds.computer_use === true), pluginsError = usePluginsStore((state) => state.error);
  const loadOverview = usePluginsStore((state) => state.loadOverview), saveComputerConfig = usePluginsStore((state) => state.saveComputerConfig), refreshPermissions = usePluginsStore((state) => state.refreshPermissions);
  const tccStatus = useComputerControlStore((state) => state.tccStatus), applyTccStatus = useComputerControlStore((state) => state.applyTccStatus);
  const globalCrew = useCrewProfiles((state) => state.global), projectsCrew = useCrewProfiles((state) => state.projects);
  const hydrateGlobal = useCrewProfiles((state) => state.hydrateGlobal), hydrateProject = useCrewProfiles((state) => state.hydrateProject), saveProjectProfile = useCrewProfiles((state) => state.saveProjectProfile);
  const [crewReady, setCrewReady] = useState(false), [crewError, setCrewError] = useState<string | null>(null), [crewAttempt, setCrewAttempt] = useState(0);
  const [newApp, setNewApp] = useState(""), [openingGrant, setOpeningGrant] = useState(false), inputId = useId();
  useEffect(() => { if (!computerUse) void loadOverview(); }, [computerUse, loadOverview]);
  useEffect(() => {
    const abort = new AbortController(); setCrewReady(false); setCrewError(null);
    void hydrateGlobal(abort.signal, "require-fresh")
      .then(() => (projectId ? hydrateProject(projectId, abort.signal, "require-fresh") : undefined))
      .then(
        () => { if (!abort.signal.aborted) setCrewReady(true); },
        (err: unknown) => { if (!abort.signal.aborted) setCrewError(err instanceof Error ? err.message : "Could not load Crew settings."); },
      );
    return () => abort.abort();
  }, [projectId, crewAttempt, hydrateGlobal, hydrateProject]);
  useEffect(() => {
    if (!isPermissionsBridgeAvailable()) return;
    let cancelled = false;
    if (usePluginsStore.getState().permissions === null) void refreshPermissions();
    void getComputerUseTccStatus().then((status) => { if (!cancelled && status) applyTccStatus(status); });
    return () => { cancelled = true; };
  }, [applyTccStatus, refreshPermissions]);
  const desktopBridge = permissions?.supported === true || tccStatus?.supported === true || isPermissionsBridgeAvailable();
  const allGranted = tccStatus?.all_granted ?? (permissions !== null && permissions.accessibility && permissions.screen_recording);
  const companionOpen = tccStatus?.open === true && !allGranted;
  const scopedProfile = projectId ? projectsCrew[projectId] : undefined;
  const wakeCeiling = effectiveChiefWakeCeiling(scopedProfile, globalCrew.turnLimit);
  const [wakeDraft, setWakeDraft] = useState(String(wakeCeiling));
  useEffect(() => { setWakeDraft(String(wakeCeiling)); }, [wakeCeiling]);
  const handleGrantComputerAccess = async () => {
    setOpeningGrant(true);
    try {
      const next = await openComputerUseGrantCompanion(permissions?.helper_bundle_path ?? tccStatus?.helper_bundle_path);
      if (next) { applyTccStatus(next); void refreshPermissions(); }
    } finally { setOpeningGrant(false); }
  };
  const go = (next: Parameters<typeof navigate>[0]) => (e: React.MouseEvent<HTMLAnchorElement>) => { if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) { e.preventDefault(); navigate(next); } };
  const handleSafetyToggle = (patch: { pointer_pause?: boolean; double_esc_abort?: boolean }) => {
    const latest = usePluginsStore.getState().overview?.computer_use ?? computerUse;
    if (!latest || usePluginsStore.getState().savingIds.computer_use === true) return;
    void saveComputerConfig({ ...latest, ...patch }).then((saved) => {
      if (!saved) return;
      const perms = usePluginsStore.getState().permissions;
      if (isComputerSafetyHelperOwned()) return;
      if (isPermissionsBridgeAvailable() && perms === null) return;
      if (perms?.helper_installed === true) return;
      void computerSafetyConfigure({
        pointerPause: saved.pointer_pause,
        doubleEscAbort: saved.double_esc_abort,
      });
    });
  };
  const screenRecordingGranted = tccStatus?.screen_recording ?? permissions?.screen_recording ?? false;
  const addProtectedApp = () => {
    const trimmed = newApp.trim().slice(0, 255);
    if (!trimmed || excludedApps.length >= 64) return;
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
      <SettingGroup title="Computer Use & macOS permissions">
        <SettingRow settingId="general-accessibility" title="Computer Use" description="Screen observation, guidance overlays, and macOS Accessibility & Screen Recording permissions.">
          <StatusPill tone={computerUse?.enabled ? "done" : "idle"} label={computerUse?.enabled ? `Enabled (${computerUse.mode})` : "Off by default"} />
          {desktopBridge && !allGranted ? (
            <NativeButton size="sm" variant="primary" busy={openingGrant} disabled={openingGrant || companionOpen} icon={<ShieldCheck size={13} aria-hidden />} onClick={() => void handleGrantComputerAccess()}>
              {companionOpen ? "Companion open" : "Grant Computer Access"}
            </NativeButton>
          ) : desktopBridge && allGranted ? (
            <StatusPill tone="done" label="Access granted" />
          ) : null}
          <LinkButton small href={routeHref({ name: "plugins", plugin: "computer_use" })} onClick={go({ name: "plugins", plugin: "computer_use" })}>Configure</LinkButton>
        </SettingRow>
        <SettingRow settingId="general-screen-recording" title={settingsLabel("general-screen-recording")} description="Required for Snap Shot screen capture, visual observation, and guidance overlays.">
          <StatusPill
            tone={!desktopBridge ? "idle" : screenRecordingGranted ? "done" : "waiting"}
            label={!desktopBridge ? "Desktop app" : screenRecordingGranted ? "Granted" : "Not granted"}
          />
          <LinkButton small href={routeHref({ name: "plugins", plugin: "snap_shot" })} onClick={go({ name: "plugins", plugin: "snap_shot" })}>Snap Shot</LinkButton>
        </SettingRow>
        {computerUse ? <>
          <SettingRow
            title="Auto-pause on pointer movement"
            description="Pause active desktop automation immediately when you move the mouse or press a key."
            note={!computerUse.enabled ? "Active when Computer Use is enabled." : undefined}
            muted={!computerUse.enabled}
            subordinate
          >
            <ToggleSwitch hideLabel label="Auto-pause on pointer movement" checked={computerUse.pointer_pause} disabled={savingComputerUse} onChange={(checked) => handleSafetyToggle({ pointer_pause: checked })} />
          </SettingRow>
          <SettingRow
            title="Double-Esc panic abort"
            description="Press Escape twice to abort any active Computer Use sequence."
            note={!computerUse.enabled ? "Active when Computer Use is enabled." : undefined}
            muted={!computerUse.enabled}
            subordinate
          >
            <ToggleSwitch hideLabel label="Double-Esc panic abort" checked={computerUse.double_esc_abort} disabled={savingComputerUse} onChange={(checked) => handleSafetyToggle({ double_esc_abort: checked })} />
          </SettingRow>
        </> : null}
        {pluginsError ? <SettingsBanner tone="err">{pluginsError.message}</SettingsBanner> : null}
      </SettingGroup>
      <SettingGroup ariaLabel="Protected apps blocklist">
        <SettingRow settingId="safety-protected-apps" title={settingsLabel("safety-protected-apps")} description="Excluded from Snap Shot screen capture (system keychains remain protected; up to 64 apps)." stacked>
          <form className="settings-inline-add" onSubmit={(e) => { e.preventDefault(); addProtectedApp(); }}>
            <input id={inputId} type="text" aria-label="Add protected app" placeholder="e.g. 1Password, com.agilebits.onepassword7" value={newApp} onChange={(e) => setNewApp(e.target.value)} />
            <NativeButton type="submit" size="sm" variant="secondary" icon={<Plus size={13} aria-hidden />}>Add app</NativeButton>
          </form>
          {excludedApps.length > 0 ? <ul className="settings-tag-list" aria-label="Protected apps">{excludedApps.map((app) => <li key={app} className="settings-tag-item"><span>{app}</span><NativeButton size="sm" variant="ghost" aria-label={`Remove protected app ${app}`} icon={<Trash2 size={12} aria-hidden />} onClick={() => setPrefs({ snapshotExcludedApps: excludedApps.filter((x) => x !== app) })} /></li>)}</ul> : <p className="setting-line-desc">No extra apps excluded yet (system keychains remain protected).</p>}
        </SettingRow>
      </SettingGroup>
      <SettingGroup title="Safety guardrails">
        <SettingRow settingId="safety-guardrails" title="Stall & crash-loop protection" description="Continuous watchdog pauses runaway worker loops automatically and preserves your worktree state."><StatusPill tone="done" label="Active" /></SettingRow>
        <SettingRow title="Chief wake ceiling" description={projectId ? (crewError ?? "Maximum consecutive automatic Chief of Staff wakes for this project before pausing for your check-in.") : `Configured per project under Crew & Bots (default ${DEFAULT_CHIEF_WAKE_CEILING} automatic wakes before pausing).`}>
          {projectId ? (crewError ? <><StatusPill tone="failed" label="Load failed" /><NativeButton size="sm" variant="secondary" onClick={() => setCrewAttempt((n) => n + 1)}>Retry</NativeButton></> : <span className="unit-field"><input type="number" min={1} max={200} disabled={!crewReady} aria-label="Chief wake ceiling" value={wakeDraft} onChange={(e) => { const raw = e.target.value; setWakeDraft(raw); const n = Number(raw); if (crewReady && raw.trim() !== "" && Number.isInteger(n) && n >= 1 && n <= 200) saveProjectProfile(projectId, { ...(scopedProfile ?? {}), status: scopedProfile?.status ?? "unconfigured", chiefWakeCeiling: n, useGlobalDefaults: false }); }} onBlur={() => setWakeDraft(String(wakeCeiling))} /><span className="t3">wakes</span></span>) : <StatusPill tone="idle" label={`Default ${DEFAULT_CHIEF_WAKE_CEILING} wakes / project`} />}
        </SettingRow>
      </SettingGroup>
    </>
  );
}
