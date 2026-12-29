import { ExternalLink, RefreshCw } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import type {
  AppConsentDecision,
  ComputerMode,
  ComputerUseConfig,
  PluginDescriptor,
  RunningDesktopApp,
} from "../../../api/types";
import { Button } from "../../../ui/controls";
import { NativeSelect, StatusPill, ToggleSwitch } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { BotsComputerCard, computerSafetyConfigure, isComputerSafetyHelperOwned, useComputerControlStore } from "../../computer";
import { invokeLivePillShow } from "../../live-pill";
import { NETWORK_ERROR } from "../api";
import { isPermissionsBridgeAvailable, subscribePermissionsUpdates } from "../state/permissionsBridge";
import { hasActivePermissionPollListener, usePluginsStore } from "../state/pluginsStore";
import { ComputerHelperRow } from "../ui/ComputerHelperRow";
import { ComputerHistorySection } from "../ui/ComputerHistorySection";
import { PluginDetailChrome, PluginErrorBanner } from "../ui/PluginDetailChrome";
import { useListRemovalFocus } from "../ui/useListRemovalFocus";
import { PERMISSION_PANES, resolveGrantDisplay, safeImageDataUrl } from "./computerUseAppFormat";

const DEFAULT_COMPUTER_USE: ComputerUseConfig = {
  enabled: false,
  mode: "off",
  pointer_pause: true,
  double_esc_abort: true,
};

const MODE_OPTIONS: { value: ComputerMode; label: string }[] = [
  { value: "off", label: "Off" },
  { value: "guide_only", label: "Guide only (Annotate)" },
  { value: "controlled", label: "Controlled" },
];

const DECISION_OPTIONS: readonly { value: AppConsentDecision; label: string }[] = [
  { value: "allow_once", label: "Allow once" },
  { value: "always_allow", label: "Always allow" },
  { value: "deny", label: "Deny" },
];

function AppIcon({
  iconDataUrl,
  name,
  monogram,
}: {
  iconDataUrl?: string | null;
  name: string;
  monogram?: string;
}) {
  const safeSrc = safeImageDataUrl(iconDataUrl);
  const fallback = monogram ?? (name.trim().slice(0, 1) || "?").toUpperCase();
  return (
    <span className="plugins-grant-icon" aria-hidden>
      {safeSrc ? <img src={safeSrc} alt="" width={36} height={36} /> : fallback}
    </span>
  );
}

export function ComputerUsePage({ descriptor }: { descriptor?: PluginDescriptor | null }) {
  const config = usePluginsStore((state) => state.overview?.computer_use ?? DEFAULT_COMPUTER_USE);
  const overviewLoaded = usePluginsStore((state) => state.overview !== null);
  const permissions = usePluginsStore((state) => state.permissions);
  const grants = usePluginsStore((state) => state.grants);
  const runningApps = usePluginsStore((state) => state.runningApps);
  const history = usePluginsStore((state) => state.history);
  const saving = usePluginsStore((state) => state.savingIds.computer_use === true);
  const savingGrants = usePluginsStore((state) => state.savingIds.computer_grants === true);
  const restartingHelper = usePluginsStore((state) => state.savingIds.computer_helper === true);
  const helperRestartError = usePluginsStore((state) => state.helperRestartError);
  const savingIds = usePluginsStore((state) => state.savingIds);
  const storeError = usePluginsStore((state) => state.error);

  const loadOverview = usePluginsStore((state) => state.loadOverview);
  const saveComputerConfig = usePluginsStore((state) => state.saveComputerConfig);
  const loadComputerDetails = usePluginsStore((state) => state.loadComputerDetails);
  const loadRunningApps = usePluginsStore((state) => state.loadRunningApps);
  const upsertGrant = usePluginsStore((state) => state.upsertGrant);
  const revokeGrant = usePluginsStore((state) => state.revokeGrant);
  const openPermissionPane = usePluginsStore((state) => state.openPermissionPane);
  const refreshPermissions = usePluginsStore((state) => state.refreshPermissions);
  const restartHelper = usePluginsStore((state) => state.restartHelper);
  const applyPermissionsUpdate = usePluginsStore((state) => state.applyPermissionsUpdate);
  const startPermissionPoll = usePluginsStore((state) => state.startPermissionPoll);
  const stopPermissionPoll = usePluginsStore((state) => state.stopPermissionPoll);

  const [appId, setAppId] = useState("");
  const [bundleId, setBundleId] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [decision, setDecision] = useState<AppConsentDecision>("always_allow");
  const [formError, setFormError] = useState<string | null>(null);
  const [grantServerError, setGrantServerError] = useState<string | null>(null);
  const consentHeadingRef = useRef<HTMLHeadingElement>(null);
  const runningHeadingRef = useRef<HTMLHeadingElement>(null);
  const availableRunningApps = useMemo(() => {
    const grantedKeys = new Set(grants.flatMap((g) => [g.app_id.toLowerCase(), g.bundle_or_aumid.toLowerCase()]));
    return runningApps.filter((app) => !grantedKeys.has(app.id.toLowerCase()) && (!app.bundle_id || !grantedKeys.has(app.bundle_id.toLowerCase())));
  }, [grants, runningApps]);
  const revokeFocus = useListRemovalFocus(grants, (g) => g.app_id, consentHeadingRef);
  const allowFocus = useListRemovalFocus(availableRunningApps, (a) => `${a.id}:${a.pid}`, runningHeadingRef, savingGrants);

  const appIdInputId = useId();
  const bundleInputId = useId();
  const nameInputId = useId();

  const pollingPermissions = permissions?.polling === true;

  useEffect(() => {
    void loadComputerDetails();
    const handleFocus = () => {
      void refreshPermissions();
    };
    window.addEventListener("focus", handleFocus);
    return () => {
      window.removeEventListener("focus", handleFocus);
      void stopPermissionPoll();
    };
  }, [loadComputerDetails, refreshPermissions, stopPermissionPoll]);

  useEffect(() => {
    if (pollingPermissions && hasActivePermissionPollListener()) return;
    return subscribePermissionsUpdates((status) => {
      applyPermissionsUpdate(status);
    });
  }, [applyPermissionsUpdate, pollingPermissions]);

  const stoppingComputer = useComputerControlStore((state) => state.stopping);
  const tccStatus = useComputerControlStore((state) => state.tccStatus);
  const controlsDisabled = saving || stoppingComputer || !overviewLoaded;

  const handleModeChange = (nextMode: ComputerMode) => {
    if (controlsDisabled) return;
    if (nextMode === "off") {
      void saveComputerConfig({ ...config, enabled: false, mode: "off" });
      return;
    }
    void saveComputerConfig({ ...config, enabled: true, mode: nextMode });
  };

  const handleSafetyToggle = (patch: { pointer_pause?: boolean; double_esc_abort?: boolean }) => {
    const latest = usePluginsStore.getState().overview?.computer_use ?? config;
    if (!overviewLoaded || usePluginsStore.getState().savingIds.computer_use === true) return;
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

  const handleAddRule = async (event: React.FormEvent) => {
    event.preventDefault();
    const trimmedAppId = appId.trim();
    const trimmedBundle = bundleId.trim();
    const trimmedDisplayName = displayName.trim();
    if (!trimmedAppId || !trimmedBundle || !trimmedDisplayName) {
      setGrantServerError(null);
      setFormError("App ID, Bundle / AUMID, and Display name are required.");
      return;
    }
    setFormError(null);
    setGrantServerError(null);
    const saved = await upsertGrant({
      app_id: trimmedAppId,
      bundle_or_aumid: trimmedBundle,
      display_name: trimmedDisplayName,
      decision,
    });
    if (saved) {
      setAppId("");
      setBundleId("");
      setDisplayName("");
      setDecision("always_allow");
    } else {
      const latestError = usePluginsStore.getState().error;
      if (latestError) setGrantServerError(latestError.message);
    }
  };

  const handleRevokeGrant = async (appId: string, index: number) => {
    revokeFocus.track(appId, index);
    if (!(await revokeGrant(appId))) revokeFocus.clear(appId);
  };

  const handleGrantRunningApp = async (app: RunningDesktopApp, index: number) => {
    setFormError(null);
    setGrantServerError(null);
    const key = `${app.id}:${app.pid}`;
    allowFocus.track(key, index);
    const safeIcon = safeImageDataUrl(app.icon_data_url) ?? undefined;
    const saved = await upsertGrant({
      app_id: app.id,
      bundle_or_aumid: app.bundle_id ?? app.id,
      display_name: app.name,
      ...(safeIcon ? { icon_data_url: safeIcon } : {}),
      decision: "always_allow",
    });
    if (!saved) {
      allowFocus.clear(key);
      const latestError = usePluginsStore.getState().error;
      if (latestError) setGrantServerError(latestError.message);
    }
  };

  const desktopSupported = permissions?.supported === true;
  const helperInstalled = permissions?.helper_installed === true;
  const showHelperRow = helperInstalled;
  const isDesktop = desktopSupported || isPermissionsBridgeAvailable();
  const permissionsLoading = permissions === null && isDesktop && !storeError;
  const showRequiresDesktop = !isDesktop || (permissions !== null && !desktopSupported);
  const hasMissingRequiredPermission =
    permissions !== null && (!permissions.accessibility || !permissions.screen_recording);
  const showAdHocWarning =
    desktopSupported && permissions?.ad_hoc_signed === true && hasMissingRequiredPermission;
  const appIdInvalid = Boolean(formError && !appId.trim());
  const bundleInvalid = Boolean(formError && !bundleId.trim());
  const nameInvalid = Boolean(formError && !displayName.trim());

  return (
    <PluginDetailChrome
      pluginId="computer_use"
      title={descriptor?.name ?? "Computer Use"}
      description={
        descriptor?.description ??
        "Screen observation, click-through guidance overlays, and consented desktop actions."
      }
      badge="Beta"
      beta
      descriptor={descriptor}
      headerExtra={
        isDesktop ? (
          <Button
            small
            tone="quiet"
            icon={<ExternalLink size={13} aria-hidden />}
            onClick={() => void invokeLivePillShow({ mode: "ready" })}
          >
            Open floating pill
          </Button>
        ) : undefined
      }
    >
      <BotsComputerCard
        desktopSupported={desktopSupported && tccStatus?.supported !== false}
        backendDisconnected={storeError?.code === NETWORK_ERROR}
        enabled={config.enabled && config.mode !== "off"}
        accessibilityGranted={permissions?.accessibility === true}
        screenRecordingGranted={permissions?.screen_recording === true}
        helperBundlePath={permissions?.helper_bundle_path}
        onWake={() => handleModeChange("controlled")}
        onTccUpdated={() => void refreshPermissions()}
        onOpenManualSettings={desktopSupported ? (pane) => void openPermissionPane(pane) : undefined}
      />

      <PluginErrorBanner
        message={storeError && storeError.message !== grantServerError ? storeError.message : null}
        onRetry={() => {
          void loadOverview();
          void loadComputerDetails();
        }}
      />

      <section className="plugins-detail-card" aria-label="Operating mode">
        <div className="plugins-card-head">
          <h2>Operating mode</h2>
          <Segmented
            label="Computer Use mode"
            value={config.enabled ? config.mode : "off"}
            options={MODE_OPTIONS.map((option) => ({ ...option, disabled: controlsDisabled }))}
            onChange={handleModeChange}
          />
        </div>
        <p className="plugins-subtitle">
          Mode stays Off until chosen; Guide only annotates, Controlled dispatches consented
          actions; changing mode never turns voice capture on or off.
        </p>
      </section>

      <section className="plugins-detail-card" aria-label="System permissions">
        <div className="plugins-card-head">
          <h2>System permissions</h2>
          {!showRequiresDesktop ? (
            <Button
              small
              icon={<RefreshCw size={13} aria-hidden />}
              onClick={() => void startPermissionPoll()}
            >
              Check permissions
            </Button>
          ) : null}
        </div>
        {showRequiresDesktop ? (
          <div className="plugins-banner" role="status">
            <span>
              Desktop app required — Accessibility, Screen Recording, and Microphone permissions can
              only be inspected and opened from the Orbyn desktop app.
            </span>
          </div>
        ) : null}
        {!showRequiresDesktop && showAdHocWarning ? (
          <div
            className="plugins-banner plugins-banner-warn"
            role="status"
            data-testid="ad-hoc-signing-banner"
          >
            <span>
              {helperInstalled
                ? "This local build of Orbyn Computer Use.app is ad-hoc signed, so macOS resets Privacy & Security trust on rebuild. Remove ("
                : "This local build is ad-hoc signed, so macOS resets Privacy & Security trust on rebuild. Remove ("}
              <code>−</code>) and re-add (<code>+</code>){" "}
              {helperInstalled ? "Orbyn Computer Use.app" : "Orbyn Engineering"} in{" "}
              <strong>System Settings → Privacy &amp; Security → Device Control and Data Access</strong>{" "}
              (macOS 27+) or Accessibility &amp; Screen Recording, or sign with a local dev
              certificate (<code>scripts/macos/make-dev-signing-cert.sh</code>).
            </span>
          </div>
        ) : null}

        {!showRequiresDesktop && showHelperRow ? (
          <ComputerHelperRow
            running={permissions?.helper_running === true}
            bundlePath={permissions?.helper_bundle_path}
            restarting={restartingHelper}
            error={helperRestartError?.message ?? null}
            onRestart={() => void restartHelper()}
          />
        ) : null}

        {!showRequiresDesktop
          ? PERMISSION_PANES.map(({ pane, label, detail }) => {
          const granted = permissions ? permissions[pane] : false;
          const helperMicNote = helperInstalled && pane === "microphone";
          const showScreenRecordingRelaunchHint =
            pane === "screen_recording" &&
            desktopSupported &&
            !granted &&
            (permissions?.screen_recording_requires_relaunch ?? permissions?.platform === "macos");
          return (
            <div key={pane} className="plugins-perm-row">
              <div className="plugins-grant-meta">
                <strong>{label}</strong>
                <span>
                  {helperMicNote
                    ? "Managed by Orbyn Engineering under Voice; Orbyn Computer Use.app does not request Microphone."
                    : detail}
                </span>
                {showScreenRecordingRelaunchHint ? (
                  <span>
                    {helperInstalled
                      ? "After turning it on for Orbyn Computer Use.app in System Settings, click Restart helper above."
                      : "After turning it on in System Settings, quit and reopen Orbyn Engineering."}
                  </span>
                ) : null}
              </div>
              <div className="plugins-grant-actions">
                <StatusPill
                  tone={helperMicNote || permissionsLoading || !desktopSupported ? "idle" : granted ? "done" : "waiting"}
                  label={helperMicNote ? "Managed in Voice" : permissionsLoading ? "Checking…" : !desktopSupported ? "Requires desktop app" : granted ? "Granted" : "Not granted"}
                />
                {!helperMicNote ? (
                  <Button
                    small
                    disabled={!desktopSupported}
                    aria-label={`Open System Settings for ${label}`}
                    onClick={() => void openPermissionPane(pane)}
                  >
                    Open System Settings
                  </Button>
                ) : null}
              </div>
            </div>
          );
        })
          : null}
      </section>

      <section className="plugins-detail-card" aria-label="Safety and interrupts">
        <div className="plugins-card-head">
          <h2>Safety &amp; interrupts</h2>
        </div>
        <div className="plugins-perm-row">
          <ToggleSwitch
            label="Auto-pause on pointer movement"
            description="Pause active desktop automation automatically when you move the pointer or press a key."
            checked={config.pointer_pause}
            disabled={controlsDisabled}
            onChange={(next) => {
              handleSafetyToggle({ pointer_pause: next });
            }}
          />
        </div>
        <div className="plugins-perm-row">
          <ToggleSwitch
            label="Double-Esc panic abort"
            description="Press Escape twice to abort any active Computer Use sequence."
            checked={config.double_esc_abort}
            disabled={controlsDisabled}
            onChange={(next) => {
              handleSafetyToggle({ double_esc_abort: next });
            }}
          />
        </div>
      </section>

      <section className="plugins-detail-card" aria-label="Per-app consent">
        <div className="plugins-card-head">
          <h2 ref={consentHeadingRef} tabIndex={-1}>Per-app consent</h2>
          <span className="plugins-section-count">
            {grants.length} {grants.length === 1 ? "rule" : "rules"}
          </span>
        </div>

        {grants.length === 0 ? (
          <div className="plugins-empty">
            <strong>No app rules configured</strong>
            <span>Add an app rule below. Password managers and keychains are always blocked.</span>
          </div>
        ) : (
          grants.map((grant, index) => {
            const resolved = resolveGrantDisplay(grant, runningApps);
            return (
              <div key={grant.app_id} className="plugins-grant-row">
                <div className="plugins-grant-id">
                  <AppIcon
                    iconDataUrl={resolved.iconDataUrl}
                    name={resolved.displayName}
                    monogram={resolved.monogram}
                  />
                  <div className="plugins-grant-meta">
                    <strong>{resolved.displayName}</strong>
                    {resolved.showSubline ? (
                      <span className="plugins-mono">{grant.bundle_or_aumid}</span>
                    ) : null}
                  </div>
                </div>
                <div className="plugins-grant-actions">
                  <NativeSelect
                    ariaLabel={`Decision for ${resolved.displayName}`}
                    value={grant.decision}
                    disabled={savingGrants}
                    options={DECISION_OPTIONS}
                    onChange={(next) =>
                      void upsertGrant({
                        app_id: grant.app_id,
                        bundle_or_aumid: grant.bundle_or_aumid,
                        display_name: resolved.displayName,
                        ...(resolved.iconDataUrl ? { icon_data_url: resolved.iconDataUrl } : {}),
                        decision: next as AppConsentDecision,
                      })
                    }
                  />
                  <Button
                    ref={revokeFocus.refFor(grant.app_id)}
                    small
                    tone="quiet"
                    busy={savingIds[`grant:${grant.app_id}`] === true}
                    aria-label={`Revoke ${resolved.displayName}`}
                    onClick={() => void handleRevokeGrant(grant.app_id, index)}
                  >
                    Revoke
                  </Button>
                </div>
              </div>
            );
          })
        )}

        <div className="plugins-running-picker" aria-label="Running apps">
          <div className="plugins-card-head">
            <h3 ref={runningHeadingRef} tabIndex={-1}>Running apps</h3>
            <Button
              small
              tone="quiet"
              icon={<RefreshCw size={13} aria-hidden />}
              onClick={() => void loadRunningApps()}
            >
              Refresh apps
            </Button>
          </div>
          {availableRunningApps.length === 0 ? (
            <p className="plugins-subtitle">No ungranted running apps found.</p>
          ) : (
            availableRunningApps.map((app, index) => (
              <div key={`${app.id}:${app.pid}`} className="plugins-grant-row">
                <div className="plugins-grant-id">
                  <AppIcon iconDataUrl={app.icon_data_url} name={app.name} />
                  <div className="plugins-grant-meta">
                    <strong>{app.name}</strong>
                    <span className="plugins-mono">{app.bundle_id ?? app.id}</span>
                  </div>
                </div>
                <div className="plugins-grant-actions">
                  <Button ref={allowFocus.refFor(`${app.id}:${app.pid}`)} small tone="primary" disabled={savingGrants} aria-label={`Allow ${app.name}`} onClick={() => void handleGrantRunningApp(app, index)}>
                    Allow
                  </Button>
                </div>
              </div>
            ))
          )}
        </div>

        <form className="plugins-form-row" aria-label="Add app rule" onSubmit={handleAddRule}>
          <div className="plugins-field">
            <label htmlFor={appIdInputId}>App ID</label>
            <input
              id={appIdInputId}
              type="text"
              value={appId}
              disabled={savingGrants}
              aria-invalid={appIdInvalid || undefined}
              placeholder="com.apple.Safari"
              onChange={(event) => {
                setAppId(event.target.value);
                if (formError) setFormError(null);
              }}
            />
          </div>
          <div className="plugins-field">
            <label htmlFor={bundleInputId}>Bundle / AUMID</label>
            <input
              id={bundleInputId}
              type="text"
              value={bundleId}
              disabled={savingGrants}
              aria-invalid={bundleInvalid || undefined}
              placeholder="com.apple.Safari"
              onChange={(event) => {
                setBundleId(event.target.value);
                if (formError) setFormError(null);
              }}
            />
          </div>
          <div className="plugins-field">
            <label htmlFor={nameInputId}>Display name</label>
            <input
              id={nameInputId}
              type="text"
              value={displayName}
              disabled={savingGrants}
              aria-invalid={nameInvalid || undefined}
              placeholder="Safari"
              onChange={(event) => {
                setDisplayName(event.target.value);
                if (formError) setFormError(null);
              }}
            />
          </div>
          <div className="plugins-field">
            <label htmlFor="add-grant-decision">Decision</label>
            <NativeSelect
              id="add-grant-decision"
              ariaLabel="New app rule decision"
              value={decision}
              disabled={savingGrants}
              options={DECISION_OPTIONS}
              onChange={(next) => setDecision(next as AppConsentDecision)}
            />
          </div>
          <Button type="submit" tone="primary" small busy={savingGrants}>
            + Add app rule
          </Button>
        </form>

        {formError || grantServerError ? (
          <div className="plugins-banner plugins-banner-err" role="alert">
            <span>{formError ?? grantServerError}</span>
          </div>
        ) : null}
      </section>

      <ComputerHistorySection
        grants={grants}
        history={history}
        savingIds={savingIds}
        onReloadHistory={loadComputerDetails}
        onRevokeGrant={revokeGrant}
      />
    </PluginDetailChrome>
  );
}
