import { RefreshCw } from "lucide-react";
import { useEffect, useId, useState } from "react";
import type {
  AppConsentDecision,
  AppConsentGrant,
  ComputerMode,
  ComputerUseConfig,
  PluginDescriptor,
  RunningDesktopApp,
} from "../../../api/types";
import { Button } from "../../../ui/controls";
import { NativeSelect, StatusPill, ToggleSwitch } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { subscribePermissionsUpdates, type PermissionPane } from "../state/permissionsBridge";
import { usePluginsStore } from "../state/pluginsStore";
import { ComputerHistorySection } from "../ui/ComputerHistorySection";
import { PluginDetailChrome } from "../ui/PluginDetailChrome";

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

const PERMISSION_PANES: readonly { pane: PermissionPane; label: string; detail: string }[] = [
  {
    pane: "accessibility",
    label: "Accessibility",
    detail: "Required to inspect UI elements and dispatch consented actions.",
  },
  {
    pane: "screen_recording",
    label: "Screen Recording",
    detail: "Required for visual observation and guidance overlays.",
  },
  {
    pane: "microphone",
    label: "Microphone",
    detail: "Optional audio input check; Streaming Voice works independently.",
  },
];

function AppIcon({ iconDataUrl, name }: { iconDataUrl?: string | null; name: string }) {
  const safeSrc = iconDataUrl && iconDataUrl.startsWith("data:image/") ? iconDataUrl : null;
  const monogram = (name.trim().slice(0, 1) || "?").toUpperCase();
  return (
    <span className="plugins-grant-icon" aria-hidden>
      {safeSrc ? <img src={safeSrc} alt="" /> : monogram}
    </span>
  );
}

function GrantIcon({ grant }: { grant: AppConsentGrant }) {
  return <AppIcon iconDataUrl={grant.icon_data_url} name={grant.display_name} />;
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
  const savingIds = usePluginsStore((state) => state.savingIds);
  const storeError = usePluginsStore((state) => state.error);

  const loadOverview = usePluginsStore((state) => state.loadOverview);
  const togglePlugin = usePluginsStore((state) => state.togglePlugin);
  const saveComputerConfig = usePluginsStore((state) => state.saveComputerConfig);
  const loadComputerDetails = usePluginsStore((state) => state.loadComputerDetails);
  const loadRunningApps = usePluginsStore((state) => state.loadRunningApps);
  const upsertGrant = usePluginsStore((state) => state.upsertGrant);
  const revokeGrant = usePluginsStore((state) => state.revokeGrant);
  const openPermissionPane = usePluginsStore((state) => state.openPermissionPane);
  const refreshPermissions = usePluginsStore((state) => state.refreshPermissions);
  const applyPermissionsUpdate = usePluginsStore((state) => state.applyPermissionsUpdate);
  const startPermissionPoll = usePluginsStore((state) => state.startPermissionPoll);
  const stopPermissionPoll = usePluginsStore((state) => state.stopPermissionPoll);

  const [appId, setAppId] = useState("");
  const [bundleId, setBundleId] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [decision, setDecision] = useState<AppConsentDecision>("always_allow");
  const [formError, setFormError] = useState<string | null>(null);
  const [grantServerError, setGrantServerError] = useState<string | null>(null);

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
    if (pollingPermissions) return;
    return subscribePermissionsUpdates((status) => {
      applyPermissionsUpdate(status);
    });
  }, [applyPermissionsUpdate, pollingPermissions]);

  const controlsDisabled = saving || !overviewLoaded;

  const handleModeChange = (nextMode: ComputerMode) => {
    if (controlsDisabled) return;
    if (nextMode === "off") {
      void saveComputerConfig({ ...config, enabled: false, mode: "off" });
      return;
    }
    void saveComputerConfig({ ...config, enabled: true, mode: nextMode });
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

  const handleGrantRunningApp = async (app: RunningDesktopApp) => {
    setFormError(null);
    setGrantServerError(null);
    const safeIcon =
      app.icon_data_url && app.icon_data_url.startsWith("data:image/")
        ? app.icon_data_url
        : undefined;
    const saved = await upsertGrant({
      app_id: app.id,
      bundle_or_aumid: app.bundle_id ?? app.id,
      display_name: app.name,
      ...(safeIcon ? { icon_data_url: safeIcon } : {}),
      decision: "always_allow",
    });
    if (!saved) {
      const latestError = usePluginsStore.getState().error;
      if (latestError) setGrantServerError(latestError.message);
    }
  };

  const grantedKeys = new Set(
    grants.flatMap((g) => [g.app_id.toLowerCase(), g.bundle_or_aumid.toLowerCase()]),
  );
  const availableRunningApps = runningApps.filter((app) => {
    const idKey = app.id.toLowerCase();
    const bundleKey = app.bundle_id?.toLowerCase();
    return !grantedKeys.has(idKey) && (!bundleKey || !grantedKeys.has(bundleKey));
  });

  const desktopSupported = permissions?.supported === true;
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
      enabled={config.enabled}
      saving={controlsDisabled}
      toggleLabel="Enable Computer Use"
      onToggle={(next) => {
        void togglePlugin("computer_use", next);
      }}
    >
      <div className="plugins-banner" role="status">
        <span>
          Computer Use is Off by default and strictly decoupled from Streaming Voice — turning
          Computer Use off never disables voice capture.
        </span>
      </div>

      {storeError && storeError.message !== grantServerError ? (
        <div className="plugins-banner plugins-banner-err" role="alert">
          <span>{storeError.message}</span>
          <Button
            small
            onClick={() => {
              void loadOverview();
              void loadComputerDetails();
            }}
          >
            Retry
          </Button>
        </div>
      ) : null}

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
          <Button
            small
            icon={<RefreshCw size={13} aria-hidden />}
            onClick={() => void startPermissionPoll()}
          >
            Check permissions
          </Button>
        </div>
        {!desktopSupported ? (
          <div className="plugins-banner" role="status">
            <span>
              Requires desktop app — OS permission panes can only be inspected and opened from the
              Orbyn desktop shell.
            </span>
          </div>
        ) : null}

        {PERMISSION_PANES.map(({ pane, label, detail }) => {
          const granted = permissions ? permissions[pane] : false;
          const showScreenRecordingRelaunchHint =
            pane === "screen_recording" &&
            desktopSupported &&
            !granted &&
            (permissions?.screen_recording_requires_relaunch ?? permissions?.platform === "macos");
          return (
            <div key={pane} className="plugins-perm-row">
              <div className="plugins-grant-meta">
                <strong>{label}</strong>
                <span>{detail}</span>
                {showScreenRecordingRelaunchHint ? (
                  <span>After turning it on in System Settings, quit and reopen Orbyn Engineering.</span>
                ) : null}
              </div>
              <div className="plugins-grant-actions">
                <StatusPill
                  tone={!desktopSupported ? "idle" : granted ? "done" : "waiting"}
                  label={!desktopSupported ? "Requires desktop app" : granted ? "Granted" : "Not granted"}
                />
                <Button
                  small
                  disabled={!desktopSupported}
                  aria-label={`Open System Settings for ${label}`}
                  onClick={() => void openPermissionPane(pane)}
                >
                  Open System Settings
                </Button>
              </div>
            </div>
          );
        })}
      </section>

      <section className="plugins-detail-card" aria-label="Safety and interrupts">
        <h2>Safety &amp; interrupts</h2>
        <div className="setting-list">
          <div className="setting-line">
            <div className="setting-line-text">
              <span className="setting-line-title">Auto-pause on pointer movement</span>
              <span className="setting-line-desc">
                Unavailable — pointer movement always pauses automation through the safety
                monitor; this switch is not wired yet.
              </span>
            </div>
            <StatusPill tone="idle" label="Unavailable" />
          </div>
          <div className="setting-line">
            <ToggleSwitch
              className="pg-toggle-row"
              label="Double-Esc panic abort"
              description="Press Escape twice to abort any active Computer Use sequence."
              checked={config.double_esc_abort}
              disabled={controlsDisabled}
              onChange={(checked) =>
                void saveComputerConfig({ ...config, double_esc_abort: checked })
              }
            />
          </div>
        </div>
      </section>

      <section className="plugins-detail-card" aria-label="Per-app consent">
        <div className="plugins-card-head">
          <h2>Per-app consent</h2>
          <span className="plugins-section-count">{grants.length} rule(s)</span>
        </div>

        {grants.length === 0 ? (
          <div className="plugins-empty">
            <strong>No app rules configured</strong>
            <span>Add an app rule below. Password managers and keychains are always blocked.</span>
          </div>
        ) : (
          grants.map((grant) => (
            <div key={grant.app_id} className="plugins-grant-row">
              <div className="plugins-grant-id">
                <GrantIcon grant={grant} />
                <div className="plugins-grant-meta">
                  <strong>{grant.display_name}</strong>
                  <span className="plugins-mono">{grant.bundle_or_aumid}</span>
                </div>
              </div>
              <div className="plugins-grant-actions">
                <NativeSelect
                  ariaLabel={`Decision for ${grant.display_name}`}
                  value={grant.decision}
                  disabled={savingGrants}
                  options={DECISION_OPTIONS}
                  onChange={(next) =>
                    void upsertGrant({
                      app_id: grant.app_id,
                      bundle_or_aumid: grant.bundle_or_aumid,
                      display_name: grant.display_name,
                      decision: next as AppConsentDecision,
                    })
                  }
                />
                <Button
                  small
                  tone="quiet"
                  busy={savingIds[`grant:${grant.app_id}`] === true}
                  aria-label={`Revoke ${grant.display_name}`}
                  onClick={() => void revokeGrant(grant.app_id)}
                >
                  Revoke
                </Button>
              </div>
            </div>
          ))
        )}

        <div className="plugins-running-picker" aria-label="Running apps">
          <div className="plugins-card-head">
            <h3>Running apps</h3>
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
            availableRunningApps.map((app) => (
              <div key={`${app.id}:${app.pid}`} className="plugins-grant-row">
                <div className="plugins-grant-id">
                  <AppIcon iconDataUrl={app.icon_data_url} name={app.name} />
                  <div className="plugins-grant-meta">
                    <strong>{app.name}</strong>
                    <span className="plugins-mono">{app.bundle_id ?? app.id}</span>
                  </div>
                </div>
                <div className="plugins-grant-actions">
                  <Button
                    small
                    tone="primary"
                    disabled={savingGrants}
                    aria-label={`Allow ${app.name}`}
                    onClick={() => void handleGrantRunningApp(app)}
                  >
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
