import { useEffect, useId, useRef, useState } from "react";
import { Plus, ShieldCheck, Trash2 } from "lucide-react";
import type { PermissionMode } from "../../../api/types";
import { ACCESS } from "../../../product/composer/access";
import { navigate, routeHref, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { LinkButton } from "../../../ui/controls";
import { NativeButton, StatusPill } from "../../../ui/native";
import { closeComputerUseGrantCompanion, getComputerUseTccStatus, openComputerUseGrantCompanion, tccStatusError, useComputerControlStore } from "../../computer";
import { DEFAULT_CHIEF_WAKE_CEILING, effectiveChiefWakeCeiling, useCrewProfiles } from "../../crew";
import { NETWORK_ERROR, isPermissionsBridgeAvailable, usePluginsStore } from "../../plugins";
import { MAX_EXCLUDED_APPS, MAX_EXCLUDED_APP_LENGTH } from "../../snapshot";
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
  const pluginsError = usePluginsStore((state) => state.error);
  const loadOverview = usePluginsStore((state) => state.loadOverview), refreshPermissions = usePluginsStore((state) => state.refreshPermissions);
  const tccStatus = useComputerControlStore((state) => state.tccStatus), applyTccStatus = useComputerControlStore((state) => state.applyTccStatus), clearTccError = useComputerControlStore((state) => state.clearTccError);
  const globalCrew = useCrewProfiles((state) => state.global), projectsCrew = useCrewProfiles((state) => state.projects);
  const hydrateGlobal = useCrewProfiles((state) => state.hydrateGlobal), hydrateProject = useCrewProfiles((state) => state.hydrateProject), saveProjectProfile = useCrewProfiles((state) => state.saveProjectProfile);
  const [crewReady, setCrewReady] = useState(false), [crewError, setCrewError] = useState<string | null>(null), [crewAttempt, setCrewAttempt] = useState(0);
  const [newApp, setNewApp] = useState(""), [appError, setAppError] = useState<string | null>(null), [openingGrant, setOpeningGrant] = useState(false), [grantError, setGrantError] = useState<string | null>(null), inputId = useId();
  const addAppInputRef = useRef<HTMLInputElement>(null);
  const removeBtnRefs = useRef<Map<string, HTMLButtonElement>>(new Map());
  const pendingRemoveFocus = useRef<{ app: string; index: number } | null>(null);
  const wakeInputRef = useRef<HTMLInputElement>(null);
  const pendingCrewRetryFocus = useRef(false);
  const grantButtonRef = useRef<HTMLButtonElement>(null);
  const dismissButtonRef = useRef<HTMLButtonElement>(null);
  const pendingGuideActionRef = useRef<"open" | "dismiss" | null>(null);
  useEffect(() => {
    const pending = pendingRemoveFocus.current;
    if (!pending || excludedApps.includes(pending.app)) return;
    pendingRemoveFocus.current = null;
    const active = document.activeElement;
    if (active !== null && active !== document.body && active !== document.documentElement) return;
    const nextApp = excludedApps[Math.min(pending.index, excludedApps.length - 1)];
    if (nextApp) removeBtnRefs.current.get(nextApp)?.focus({ preventScroll: true });
    else addAppInputRef.current?.focus({ preventScroll: true });
  }, [excludedApps]);
  useEffect(() => {
    if (!pendingCrewRetryFocus.current) return;
    if (crewError) { pendingCrewRetryFocus.current = false; return; }
    if (!crewReady) return;
    pendingCrewRetryFocus.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      wakeInputRef.current?.focus({ preventScroll: true });
    }
  }, [crewReady, crewError]);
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
  const tccUnsupported = desktopBridge && tccStatus?.supported === false;
  const accessibilityGranted = tccStatus?.accessibility ?? permissions?.accessibility ?? false;
  const screenRecordingGranted = tccStatus?.screen_recording ?? permissions?.screen_recording ?? false;
  const allGranted = tccStatus?.all_granted ?? (permissions !== null && permissions.accessibility && permissions.screen_recording);
  const companionOpen = !tccUnsupported && tccStatus?.open === true && !allGranted;
  const statusError = tccStatusError(tccStatus);
  const displayedGrantError = statusError ?? grantError;
  const canRetryPane = desktopBridge && !tccUnsupported && !allGranted && Boolean(tccStatus?.pane_open_error);
  const showTccStep = desktopBridge && !allGranted && !tccUnsupported;
  const tccStepLabel = !accessibilityGranted ? "1/2 Accessibility → 2/2 Screen Recording" : "✓ Accessibility → 2/2 Screen Recording";
  const manualPath = !accessibilityGranted ? "System Settings → Privacy & Security → Accessibility" : "System Settings → Privacy & Security → Screen & System Audio Recording";
  const scopedProfile = projectId ? projectsCrew[projectId] : undefined;
  const wakeCeiling = effectiveChiefWakeCeiling(scopedProfile, globalCrew.turnLimit);
  const [wakeDraft, setWakeDraft] = useState(String(wakeCeiling));
  useEffect(() => { setWakeDraft(String(wakeCeiling)); }, [wakeCeiling]);
  useEffect(() => { if (allGranted || companionOpen || statusError) setGrantError(null); }, [allGranted, companionOpen, statusError]);
  const handleGrantComputerAccess = async () => {
    const openError = "Couldn’t open the Computer Access guide. Try again or grant Accessibility and Screen Recording in System Settings.";
    pendingGuideActionRef.current = "open"; clearTccError(); setOpeningGrant(true); setGrantError(null);
    try {
      const next = await openComputerUseGrantCompanion(permissions?.helper_bundle_path ?? tccStatus?.helper_bundle_path);
      if (!next) { if (!tccStatusError(useComputerControlStore.getState().tccStatus)) setGrantError(openError); return; }
      applyTccStatus(next); void refreshPermissions();
      if (!next.supported) setGrantError("The Computer Access guide isn’t supported on this device. Grant permissions in System Settings if needed.");
      else if (!tccStatusError(next) && !next.all_granted && !next.open) setGrantError(openError);
    } catch { if (!tccStatusError(useComputerControlStore.getState().tccStatus)) setGrantError(openError); } finally { setOpeningGrant(false); }
  };
  const handleDismissGuide = async () => {
    pendingGuideActionRef.current = "dismiss";
    try {
      const next = await closeComputerUseGrantCompanion();
      if (!next || next.open) pendingGuideActionRef.current = null;
      if (next) { applyTccStatus(next); void refreshPermissions(); }
    } catch { pendingGuideActionRef.current = null; }
  };
  useEffect(() => {
    const action = pendingGuideActionRef.current;
    if (!action || openingGrant) return;
    const active = document.activeElement;
    const dropped = !active || active === document.body || active === document.documentElement || active === grantButtonRef.current || active === dismissButtonRef.current;
    if (action === "open") {
      pendingGuideActionRef.current = null;
      if (!dropped) return;
      const target = companionOpen ? dismissButtonRef.current : grantButtonRef.current;
      if (target && !target.disabled) target.focus({ preventScroll: true });
    } else if (action === "dismiss" && !companionOpen) {
      pendingGuideActionRef.current = null;
      if (dropped && grantButtonRef.current && !grantButtonRef.current.disabled) grantButtonRef.current.focus({ preventScroll: true });
    }
  }, [openingGrant, companionOpen, allGranted, desktopBridge]);
  const go = (next: Parameters<typeof navigate>[0]) => (e: React.MouseEvent<HTMLAnchorElement>) => { if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) { e.preventDefault(); navigate(next); } };
  const addProtectedApp = () => {
    const trimmed = newApp.trim();
    if (!trimmed) {
      setAppError("Enter an app name or bundle ID.");
      return;
    }
    if (trimmed.length > MAX_EXCLUDED_APP_LENGTH) {
      setAppError(`Protected app identifiers can be at most ${MAX_EXCLUDED_APP_LENGTH} characters (entered ${trimmed.length}).`);
      return;
    }
    if (excludedApps.some((entry) => entry.toLowerCase() === trimmed.toLowerCase())) {
      setAppError("That app is already on the protected list.");
      return;
    }
    if (excludedApps.length >= MAX_EXCLUDED_APPS) {
      setAppError(`You can add at most ${MAX_EXCLUDED_APPS} protected apps. Remove an app before adding another.`);
      return;
    }
    setPrefs({ snapshotExcludedApps: [...excludedApps, trimmed] });
    setNewApp("");
    setAppError(null);
  };

  return (
    <>
      <PreferenceGroups groups={[{
        title: "Access and workspace for new threads",
        rows: [
          { key: "default_permission_mode", title: settingsLabel("chat-default-access-mode"), describe: (v) => accessDescription(v("default_permission_mode")), options: [{ value: "supervised", label: "Supervised" }, { value: "auto_edits", label: "Auto-accept edits" }, { value: "auto", label: "Auto" }, { value: "full_access", label: "Full access" }] },
          { key: "default_thread_env_mode", title: settingsLabel("chat-new-threads-start-in"), description: "Use the current checkout to edit files in place. A new worktree keeps changes separate.", options: [{ value: "local", label: "Current checkout" }, { value: "worktree", label: "A new worktree" }] },
        ],
      }]} />
      <SettingGroup title="Computer Use & macOS permissions">
        <SettingRow settingId="general-accessibility" title="Computer Use" description={showTccStep ? <span className="bots-computer-tcc-steps" data-testid="safety-computer-tcc-steps"><span className="bots-computer-step-dot" data-done={String(accessibilityGranted)} data-active={String(!accessibilityGranted)} aria-hidden="true" /><span className="bots-computer-step-dot" data-done={String(screenRecordingGranted)} data-active={String(accessibilityGranted && !screenRecordingGranted)} aria-hidden="true" /><span>{tccStepLabel}</span></span> : "Screen observation, guidance overlays, and macOS Accessibility & Screen Recording permissions."} note={showTccStep ? "Screen observation, guidance overlays, and macOS Accessibility & Screen Recording permissions." : undefined}>
          <StatusPill tone={computerUse?.enabled ? "done" : "idle"} label={computerUse?.enabled ? `Enabled (${computerUse.mode})` : "Off by default"} />
          {showTccStep ? (
            <>
              <NativeButton ref={grantButtonRef} size="sm" variant="primary" busy={openingGrant} disabled={openingGrant || (companionOpen && !canRetryPane)} icon={<ShieldCheck size={13} aria-hidden />} onClick={() => void handleGrantComputerAccess()}>
                {canRetryPane ? "Retry System Settings" : companionOpen ? "Companion open" : "Grant Computer Access"}
              </NativeButton>
              {companionOpen ? <NativeButton ref={dismissButtonRef} size="sm" variant="ghost" disabled={openingGrant} onClick={() => void handleDismissGuide()}>Dismiss guide</NativeButton> : null}
            </>
          ) : desktopBridge && allGranted ? (
            <StatusPill tone="done" label="Access granted" />
          ) : tccUnsupported ? (
            <StatusPill tone="idle" label="Unsupported on this OS" />
          ) : null}
          <LinkButton small href={routeHref({ name: "plugins", plugin: "computer_use" })} onClick={go({ name: "plugins", plugin: "computer_use" })}>Configure</LinkButton>
        </SettingRow>
        <SettingRow settingId="general-screen-recording" title={settingsLabel("general-screen-recording")} description="Required for Point and Chat, visual observation, and guidance overlays.">
          <StatusPill
            tone={!desktopBridge ? "idle" : screenRecordingGranted ? "done" : "waiting"}
            label={!desktopBridge ? "Desktop app" : screenRecordingGranted ? "Granted" : "Not granted"}
          />
          <LinkButton small href={routeHref({ name: "plugins", plugin: "snap_shot" })} onClick={go({ name: "plugins", plugin: "snap_shot" })}>Point and Chat</LinkButton>
        </SettingRow>
        {displayedGrantError ? (
          <SettingsBanner tone="err" actions={<LinkButton small href={routeHref({ name: "plugins", plugin: "computer_use" })} onClick={go({ name: "plugins", plugin: "computer_use" })}>Configure Computer Use</LinkButton>}>
            {displayedGrantError}
            {!tccUnsupported && pluginsError?.code !== NETWORK_ERROR ? <> <span className="setting-line-desc" data-testid="safety-computer-manual-path">Manual path: {manualPath}.</span></> : null}
          </SettingsBanner>
        ) : null}
        {pluginsError ? <SettingsBanner tone="err">{pluginsError.message}</SettingsBanner> : null}
      </SettingGroup>
      <SettingGroup ariaLabel="Protected apps blocklist">
        <SettingRow settingId="safety-protected-apps" title={settingsLabel("safety-protected-apps")} description={`Excluded from Point and Chat screen capture (system keychains remain protected; up to ${MAX_EXCLUDED_APPS} apps).`} stacked>
          <form className="settings-inline-add" onSubmit={(e) => { e.preventDefault(); addProtectedApp(); }}>
            <input ref={addAppInputRef} id={inputId} type="text" aria-label="Add protected app" aria-invalid={appError ? true : undefined} aria-describedby={appError ? `${inputId}-error ${inputId}-hint` : `${inputId}-hint`} placeholder="e.g. 1Password" value={newApp} onChange={(e) => { setNewApp(e.target.value); setAppError(null); }} />
            <NativeButton type="submit" size="sm" variant="secondary" icon={<Plus size={13} aria-hidden />}>Add app</NativeButton>
          </form>
          {appError ? <p id={`${inputId}-error`} className="field-error" role="alert">{appError}</p> : null}
          <p id={`${inputId}-hint`} className="setting-line-desc">Enter an app name or full bundle ID, e.g. 1Password or <code>com.agilebits.onepassword7</code>. {excludedApps.length} of {MAX_EXCLUDED_APPS} added.</p>
          {excludedApps.length > 0 ? <ul className="settings-tag-list" aria-label="Protected apps">{excludedApps.map((app, index) => <li key={app} className="settings-tag-item"><span>{app}</span><NativeButton ref={(el) => { if (el) removeBtnRefs.current.set(app, el); else removeBtnRefs.current.delete(app); }} size="sm" variant="ghost" aria-label={`Remove protected app ${app}`} icon={<Trash2 size={12} aria-hidden />} onClick={(event) => { if (event.currentTarget.contains(document.activeElement)) pendingRemoveFocus.current = { app, index }; setAppError(null); setPrefs({ snapshotExcludedApps: excludedApps.filter((x) => x !== app) }); }} /></li>)}</ul> : <p className="setting-line-desc">No extra apps excluded yet (system keychains remain protected).</p>}
        </SettingRow>
      </SettingGroup>
      <SettingGroup title="Safety guardrails">
        <SettingRow settingId="safety-guardrails" title="Stall & crash-loop protection" description="Orbyn pauses workers that get stuck or repeatedly crash. Your worktree stays intact."><StatusPill tone="done" label="Active" /></SettingRow>
        <SettingRow title="Chief wake ceiling" description={projectId ? (crewError ?? "After this many automatic wakes in a row, the Chief of Staff pauses for your input. Applies to this project only.") : `Configured per project under Crew & Bots (default ${DEFAULT_CHIEF_WAKE_CEILING} automatic wakes before pausing).`}>
          {projectId ? (crewError ? <><StatusPill tone="failed" label="Load failed" /><NativeButton size="sm" variant="secondary" onClick={(event) => { pendingCrewRetryFocus.current = event.currentTarget.contains(document.activeElement); setCrewAttempt((n) => n + 1); }}>Retry</NativeButton></> : <span className="unit-field"><input ref={wakeInputRef} type="number" min={1} max={200} disabled={!crewReady} aria-label="Chief wake ceiling" value={wakeDraft} onChange={(e) => { const raw = e.target.value; setWakeDraft(raw); const n = Number(raw); if (crewReady && raw.trim() !== "" && Number.isInteger(n) && n >= 1 && n <= 200) saveProjectProfile(projectId, { ...(scopedProfile ?? {}), status: scopedProfile?.status ?? "unconfigured", chiefWakeCeiling: n, useGlobalDefaults: false }); }} onBlur={() => setWakeDraft(String(wakeCeiling))} /><span className="t3">wakes</span></span>) : <StatusPill tone="idle" label={`Default ${DEFAULT_CHIEF_WAKE_CEILING} wakes / project`} />}
        </SettingRow>
      </SettingGroup>
    </>
  );
}
