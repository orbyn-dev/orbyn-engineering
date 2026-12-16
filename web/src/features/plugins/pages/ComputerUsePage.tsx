import { RefreshCw, ShieldAlert } from "lucide-react";
import { useEffect, useId, useState } from "react";
import type {
  AppConsentDecision,
  AppConsentGrant,
  ComputerMode,
  ComputerUseConfig,
  PluginDescriptor,
} from "../../../api/types";
import { Button } from "../../../ui/controls";
import { NativeSelect, StatusPill, ToggleSwitch } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import type { PermissionPane } from "../state/permissionsBridge";
import { usePluginsStore } from "../state/pluginsStore";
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

const DECISION_LABELS: Record<string, string> = {
  always_allow: "Always allow",
  allow_once: "Allow once",
  deny: "Deny",
};

function humanizeDecision(decision: string): string {
  const known = DECISION_LABELS[decision];
  if (known) return known;
  const words = decision.replace(/_/g, " ").trim();
  return words ? `${words.slice(0, 1).toUpperCase()}${words.slice(1)}` : decision;
}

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

function GrantIcon({ grant }: { grant: AppConsentGrant }) {
  const safeSrc =
    grant.icon_data_url && grant.icon_data_url.startsWith("data:image/")
      ? grant.icon_data_url
      : null;
  const monogram = (grant.display_name.trim().slice(0, 1) || "?").toUpperCase();
  return (
    <span className="plugins-grant-icon" aria-hidden>
      {safeSrc ? <img src={safeSrc} alt="" /> : monogram}
    </span>
  );
}

export function ComputerUsePage({ descriptor }: { descriptor?: PluginDescriptor | null }) {
  const config = usePluginsStore((state) => state.overview?.computer_use ?? DEFAULT_COMPUTER_USE);
  const overviewLoaded = usePluginsStore((state) => state.overview !== null);
  const permissions = usePluginsStore((state) => state.permissions);
  const grants = usePluginsStore((state) => state.grants);
  const history = usePluginsStore((state) => state.history);
  const saving = usePluginsStore((state) => state.savingIds.computer_use === true);
  const savingGrants = usePluginsStore((state) => state.savingIds.computer_grants === true);
  const savingIds = usePluginsStore((state) => state.savingIds);
  const storeError = usePluginsStore((state) => state.error);

  const loadOverview = usePluginsStore((state) => state.loadOverview);
  const togglePlugin = usePluginsStore((state) => state.togglePlugin);
  const saveComputerConfig = usePluginsStore((state) => state.saveComputerConfig);
  const loadComputerDetails = usePluginsStore((state) => state.loadComputerDetails);
  const upsertGrant = usePluginsStore((state) => state.upsertGrant);
  const revokeGrant = usePluginsStore((state) => state.revokeGrant);
  const openPermissionPane = usePluginsStore((state) => state.openPermissionPane);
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

  useEffect(() => {
    void loadComputerDetails();
    return () => {
      void stopPermissionPoll();
    };
  }, [loadComputerDetails, stopPermissionPoll]);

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
          Guide only highlights targets without clicking. Controlled requires explicit per-app
          consent and yields immediately on pointer movement or Double-Esc.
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
          return (
            <div key={pane} className="plugins-perm-row">
              <div className="plugins-grant-meta">
                <strong>{label}</strong>
                <span>{detail}</span>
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
            <ToggleSwitch
              className="pg-toggle-row"
              label="Auto-pause on pointer movement"
              description="Immediately pause automated actions when you move the pointer."
              checked={config.pointer_pause}
              disabled={controlsDisabled}
              onChange={(checked) =>
                void saveComputerConfig({ ...config, pointer_pause: checked })
              }
            />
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

      <section className="plugins-detail-card" aria-label="Computer History">
        <div className="plugins-card-head">
          <h2>Computer History (computer.act)</h2>
          <Button
            small
            icon={<RefreshCw size={13} aria-hidden />}
            onClick={() => void loadComputerDetails()}
          >
            Refresh history
          </Button>
        </div>

        {history.length === 0 ? (
          <div className="plugins-empty">
            <ShieldAlert size={16} aria-hidden />
            <strong>No recorded desktop actions</strong>
            <span>Audited computer.act invocations appear here with redacted targets.</span>
          </div>
        ) : (
          history.map((entry) => {
            const metaLine = [entry.timestamp, entry.actor, entry.app_id]
              .filter((part): part is string => Boolean(part))
              .join(" · ");
            return (
              <div key={entry.id} className="plugins-history-row">
                <div className="plugins-grant-meta">
                  <strong>
                    {entry.action} · {entry.target}
                  </strong>
                  <span className="plugins-mono">{metaLine}</span>
                </div>
                <StatusPill
                  tone={entry.decision === "deny" ? "failed" : "done"}
                  label={humanizeDecision(entry.decision)}
                />
              </div>
            );
          })
        )}
      </section>
    </PluginDetailChrome>
  );
}
