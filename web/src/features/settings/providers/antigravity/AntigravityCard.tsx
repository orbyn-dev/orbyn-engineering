import { Info } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { toFailure } from "../../../../lib/useAsync";
import { ConfirmDialog } from "../../../../ui/Dialog";
import { NativeButton, NativeSelect, StatusPill, type NativeSelectOption } from "../../../../ui/native";
import { SettingGroup, SettingRow } from "../../rows/SettingRow";
import { SettingsBanner } from "../../rows/SettingsBanner";
import {
  cancelAntigravityAuth, getAntigravityStatus, installAntigravityRuntime, logoutAntigravity,
  removeAntigravityRuntime, saveAntigravityConfig, startAntigravityAuth, submitAntigravityAuth,
  type AntigravityAuthFlowPhase, type AntigravityAuthMethod, type AntigravityStatus,
} from "./antigravityApi";

const POLL_MS = 1500;

const AUTH_OPTIONS: readonly NativeSelectOption[] = [
  { value: "oauth-personal", label: "Google account", description: "Sign in with your Google account via OAuth" },
  { value: "oauth-business", label: "Gemini Enterprise", description: "Google Cloud project and location with OAuth" },
  { value: "gemini-api-key", label: "Gemini API key", description: "Authenticate with a Gemini API key" },
  { value: "agent-platform", label: "Vertex AI / Agent Platform", description: "API key or GCP project and location with ADC" },
];

const ACTIVE_PHASES = new Set<AntigravityAuthFlowPhase>(["starting", "waiting", "verifying"]);

function safeHttpUrl(raw: string | null | undefined): string | null {
  if (!raw) return null;
  try {
    const parsed = new URL(raw);
    return parsed.protocol === "https:" || parsed.protocol === "http:" ? parsed.toString() : null;
  } catch {
    return null;
  }
}

function runtimeDescription(status: AntigravityStatus): string {
  const { runtime } = status;
  if (runtime.source === "path") {
    return `${runtime.version ? `${runtime.version} · ` : ""}${runtime.path ?? "Found on PATH"}`;
  }
  if (runtime.source === "managed") {
    const ver = runtime.managed_version ?? runtime.version;
    return `${ver ? `${ver} · ` : ""}${runtime.path ?? "Managed runtime"}`;
  }
  return "Install Orbyn’s managed Antigravity runtime if no binary is on your PATH.";
}

function flowPhaseLabel(phase: AntigravityAuthFlowPhase): string {
  if (phase === "starting") return "Starting";
  if (phase === "waiting") return "Waiting for sign-in";
  if (phase === "verifying") return "Verifying";
  return "Signed out";
}

/** Setup card for Antigravity authentication methods, OAuth flow, and managed runtime fallback. */
export function AntigravityCard({ instanceId, onRefresh }: { instanceId?: string; onRefresh?(): void }) {
  const [status, setStatus] = useState<AntigravityStatus | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [method, setMethod] = useState<AntigravityAuthMethod>("oauth-personal");
  const [gcpProject, setGcpProject] = useState("");
  const [gcpLocation, setGcpLocation] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [codeOrUrl, setCodeOrUrl] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [confirmRemoveRuntime, setConfirmRemoveRuntime] = useState(false);
  const [showCancelNotice, setShowCancelNotice] = useState(false);
  const mountedRef = useRef(true);
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);
  const signInBtnRef = useRef<HTMLButtonElement | null>(null);
  const restoreSignInFocusRef = useRef(false);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const applyStatus = useCallback((next: AntigravityStatus, syncFields = true) => {
    if (!mountedRef.current) return;
    setStatus(next);
    if (syncFields) {
      setMethod(next.auth_method);
      setGcpProject(next.gcp_project ?? "");
      setGcpLocation(next.gcp_location ?? "");
    }
  }, []);

  const loadStatus = useCallback(async (signal?: AbortSignal) => {
    try {
      const next = await getAntigravityStatus(instanceId, signal);
      if (signal?.aborted || !mountedRef.current) return;
      setLoadError(null);
      applyStatus(next, true);
    } catch (failure) {
      if (failure instanceof DOMException && failure.name === "AbortError") return;
      if (!mountedRef.current) return;
      setLoadError(toFailure(failure).message);
    }
  }, [applyStatus, instanceId]);

  useEffect(() => {
    restoreSignInFocusRef.current = false;
    setShowCancelNotice(false);
    const controller = new AbortController();
    void loadStatus(controller.signal);
    return () => controller.abort();
  }, [loadStatus, instanceId]);

  const phase = status?.auth_flow.phase ?? "idle";
  const flowActive = ACTIVE_PHASES.has(phase);
  const signedIn = status?.signed_in ?? false;

  useEffect(() => {
    if (!restoreSignInFocusRef.current || busy !== null) return;
    restoreSignInFocusRef.current = false;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement) return;
    if (!flowActive && !signedIn) signInBtnRef.current?.focus();
    else if (flowActive) cancelBtnRef.current?.focus();
  }, [busy, flowActive, signedIn]);

  useEffect(() => {
    if (!flowActive || signedIn) return;
    const controller = new AbortController();
    let timerId: number | undefined;

    const scheduleNext = () => {
      if (controller.signal.aborted || !mountedRef.current) return;
      timerId = window.setTimeout(() => void tick(), POLL_MS);
    };

    const tick = async () => {
      if (controller.signal.aborted || !mountedRef.current) return;
      let keepPolling = true;
      try {
        const next = await getAntigravityStatus(instanceId, controller.signal);
        if (controller.signal.aborted || !mountedRef.current) return;
        const settled = !ACTIVE_PHASES.has(next.auth_flow.phase) || next.signed_in;
        keepPolling = !settled;
        applyStatus(next, false);
        if (next.signed_in || next.auth_flow.phase === "succeeded") {
          setCodeOrUrl("");
          onRefresh?.();
        }
      } catch (failure) {
        if (failure instanceof DOMException && failure.name === "AbortError") return;
        // Keep polling while flow is active unless cancelled or unmounted.
      }
      if (keepPolling) {
        scheduleNext();
      }
    };

    scheduleNext();

    return () => {
      controller.abort();
      if (timerId !== undefined) window.clearTimeout(timerId);
    };
  }, [applyStatus, flowActive, instanceId, onRefresh, signedIn]);

  const runAction = async (tag: string, work: () => Promise<void>) => {
    if (busy !== null) return;
    if (tag !== "cancel") setShowCancelNotice(false);
    setBusy(tag);
    setActionError(null);
    try {
      await work();
    } catch (failure) {
      if (mountedRef.current) setActionError(toFailure(failure).message);
    } finally {
      if (mountedRef.current) setBusy(null);
    }
  };

  const handleMethodChange = (value: string) => {
    const nextMethod = value as AntigravityAuthMethod;
    setMethod(nextMethod);
    setActionError(null);
    setShowCancelNotice(false);
    if (nextMethod === "oauth-personal" && status?.auth_method !== "oauth-personal") {
      void runAction("config", async () => {
        const next = await saveAntigravityConfig({ instance_id: instanceId, auth_method: nextMethod });
        applyStatus(next);
        onRefresh?.();
      });
    }
  };

  const handleSaveConfig = () => runAction("config", async () => {
    const trimmedKey = apiKey.trim();
    const payload: Parameters<typeof saveAntigravityConfig>[0] = {
      instance_id: instanceId,
      auth_method: method,
    };
    if (method === "oauth-business" || method === "agent-platform") {
      payload.gcp_project = gcpProject.trim();
      payload.gcp_location = gcpLocation.trim();
    }
    if ((method === "gemini-api-key" || method === "agent-platform") && trimmedKey) {
      payload.api_key = trimmedKey;
    }
    const next = await saveAntigravityConfig(payload);
    setApiKey("");
    applyStatus(next);
    onRefresh?.();
  });

  const handleClearKey = () => runAction("clear-key", async () => {
    const next = await saveAntigravityConfig({
      instance_id: instanceId,
      auth_method: method,
      clear_api_key: true,
    });
    setApiKey("");
    applyStatus(next);
    onRefresh?.();
  });

  const handleStartAuth = () => runAction("start", async () => {
    if (method === "oauth-business") {
      await saveAntigravityConfig({
        instance_id: instanceId,
        auth_method: "oauth-business",
        gcp_project: gcpProject.trim(),
        gcp_location: gcpLocation.trim(),
      });
    }
    const next = await startAntigravityAuth({ instance_id: instanceId, auth_method: method });
    applyStatus(next);
  });

  const handleSubmitAuth = () => runAction("submit", async () => {
    const next = await submitAntigravityAuth({ instance_id: instanceId, code_or_url: codeOrUrl.trim() });
    applyStatus(next);
    if (next.signed_in || next.auth_flow.phase === "succeeded") {
      setCodeOrUrl("");
      onRefresh?.();
    }
  });

  const handleCancelAuth = () => runAction("cancel", async () => {
    if (cancelBtnRef.current?.contains(document.activeElement)) restoreSignInFocusRef.current = true;
    const next = await cancelAntigravityAuth({ instance_id: instanceId });
    setCodeOrUrl("");
    if (next.auth_flow.phase === "cancelled") setShowCancelNotice(true);
    applyStatus(next);
  });

  const handleLogout = () => runAction("logout", async () => {
    const next = await logoutAntigravity({ instance_id: instanceId });
    applyStatus(next);
    onRefresh?.();
  });

  const handleInstallRuntime = () => runAction("install", async () => {
    const next = await installAntigravityRuntime(instanceId);
    applyStatus(next);
    onRefresh?.();
  });

  const handleRemoveRuntime = async () => {
    const next = await removeAntigravityRuntime(instanceId);
    applyStatus(next);
    onRefresh?.();
  };

  if (loadError && !status) {
    return (
      <SettingGroup title="Antigravity setup">
        <SettingsBanner tone="err" actions={<NativeButton size="sm" onClick={() => void loadStatus()}>Try again</NativeButton>}>
          {loadError}
        </SettingsBanner>
      </SettingGroup>
    );
  }

  if (!status) {
    return (
      <SettingGroup title="Antigravity setup">
        <SettingRow title="Authentication" description="Loading Antigravity configuration…" />
      </SettingGroup>
    );
  }

  const supportsOAuth = method === "oauth-personal" || method === "oauth-business";
  const supportsProject = method === "oauth-business" || method === "agent-platform";
  const supportsKey = method === "gemini-api-key" || method === "agent-platform";
  const keySaved = method === "gemini-api-key" ? status.gemini_key_saved : method === "agent-platform" ? status.vertex_key_saved : false;
  const authUrl = safeHttpUrl(status.auth_flow.authorization_url);
  const runtime = status.runtime;

  return (
    <>
      <SettingGroup title="Antigravity setup">
        {actionError ? <SettingsBanner tone="err">{actionError}</SettingsBanner> : null}
        <SettingRow
          title="Auth method"
          description={AUTH_OPTIONS.find((opt) => opt.value === method)?.description}
        >
          <NativeSelect
            ariaLabel="Auth method"
            options={AUTH_OPTIONS}
            value={method}
            disabled={busy !== null || flowActive}
            onChange={handleMethodChange}
          />
        </SettingRow>

        {supportsOAuth || flowActive ? (
          <SettingRow
            title="Google sign-in"
            tag={
              status.signed_in
                ? <StatusPill tone="done" label="Signed in" />
                : <StatusPill tone={flowActive ? "working" : "idle"} label={flowActive ? flowPhaseLabel(phase) : "Signed out"} />
            }
            description={
              flowActive
                ? (status.auth_flow.message ?? "Finish signing in with Google, or paste the authorization code or redirect URL below.")
                : status.signed_in
                  ? "Authenticated with Google OAuth."
                  : "Sign in with Google to run Antigravity."
            }
          >
            {flowActive ? (
              <>
                {authUrl ? (
                  <a className="native-btn native-btn-secondary native-btn-sm" href={authUrl} target="_blank" rel="noopener noreferrer">
                    Open Google sign-in
                  </a>
                ) : null}
                <NativeButton ref={cancelBtnRef} size="sm" variant="ghost" busy={busy === "cancel"} disabled={busy !== null} onClick={() => void handleCancelAuth()}>
                  Cancel
                </NativeButton>
              </>
            ) : status.signed_in ? (
              <NativeButton size="sm" variant="ghost" busy={busy === "logout"} disabled={busy !== null} onClick={() => void handleLogout()}>
                Sign out
              </NativeButton>
            ) : (
              <NativeButton ref={signInBtnRef} size="sm" variant="primary" busy={busy === "start"} disabled={busy !== null} onClick={() => void handleStartAuth()}>
                Sign in
              </NativeButton>
            )}
          </SettingRow>
        ) : null}

        {phase === "waiting" ? (
          <SettingRow title="Finish sign-in" description="Paste the authorization code or full redirect URL from your browser.">
            <input
              type="text"
              aria-label="Authorization code or redirect URL"
              placeholder="Paste code or redirect URL"
              value={codeOrUrl}
              disabled={busy !== null}
              onChange={(event) => setCodeOrUrl(event.target.value)}
            />
            <NativeButton
              size="sm"
              variant="primary"
              busy={busy === "submit"}
              disabled={busy !== null || codeOrUrl.trim() === ""}
              onClick={() => void handleSubmitAuth()}
            >
              Submit
            </NativeButton>
          </SettingRow>
        ) : null}

        {phase === "failed" && status.auth_flow.message ? (
          <SettingsBanner tone="err">{status.auth_flow.message}</SettingsBanner>
        ) : null}

        {showCancelNotice && phase === "cancelled" && !signedIn ? (
          <SettingsBanner tone="info" icon={<Info size={16} aria-hidden />}>
            {status.auth_flow.message || "Sign-in cancelled."}
          </SettingsBanner>
        ) : null}

        {supportsProject ? (
          <>
            <SettingRow title="GCP project" description="Google Cloud project ID for Enterprise or Vertex AI ADC.">
              <input
                type="text"
                aria-label="GCP project"
                placeholder="my-gcp-project"
                value={gcpProject}
                disabled={busy !== null}
                onChange={(event) => setGcpProject(event.target.value)}
              />
            </SettingRow>
            <SettingRow title="GCP location" description="Region for Vertex AI or Gemini Enterprise (e.g. us-central1, global).">
              <input type="text" aria-label="GCP location" placeholder="us-central1" value={gcpLocation} disabled={busy !== null} onChange={(event) => setGcpLocation(event.target.value)} />
            </SettingRow>
          </>
        ) : null}

        {supportsKey ? (
          <SettingRow
            title={method === "gemini-api-key" ? "Gemini API key" : "Vertex AI API key"}
            tag={<StatusPill tone={keySaved ? "done" : "idle"} label={keySaved ? "Saved" : "Not saved"} />}
            description={
              method === "agent-platform"
                ? "Write-only API key, or leave blank to use GCP project and location with ADC."
                : "Write-only key; never displayed after saving."
            }
          >
            <input
              type="password"
              aria-label={method === "gemini-api-key" ? "Gemini API key" : "Vertex AI API key"}
              placeholder={keySaved ? "Enter new key to replace" : "Paste API key"}
              autoComplete="new-password"
              spellCheck={false}
              value={apiKey}
              disabled={busy !== null}
              onChange={(event) => setApiKey(event.target.value)}
            />
            {keySaved ? (
              <NativeButton size="sm" variant="ghost" busy={busy === "clear-key"} disabled={busy !== null} onClick={() => void handleClearKey()}>
                Clear key
              </NativeButton>
            ) : null}
          </SettingRow>
        ) : null}

        {method !== "oauth-personal" ? (
          <SettingRow title="Save configuration" description="Apply the selected Antigravity authentication settings.">
            <NativeButton size="sm" variant="primary" busy={busy === "config"} disabled={busy !== null} onClick={() => void handleSaveConfig()}>
              Save
            </NativeButton>
          </SettingRow>
        ) : null}
      </SettingGroup>

      <SettingGroup title="Managed runtime">
        <SettingRow
          title="Runtime source"
          tag={
            runtime.source === "path" ? <StatusPill tone="done" label="PATH" />
              : runtime.source === "managed" ? <StatusPill tone="done" label="Managed runtime" />
                : <StatusPill tone="idle" label="Not installed" />
          }
          description={runtimeDescription(status)}
        >
          {!runtime.installed || !runtime.managed_installed ? (
            <NativeButton size="sm" variant={runtime.installed ? "secondary" : "primary"} busy={busy === "install"} disabled={busy !== null} onClick={() => void handleInstallRuntime()}>
              Install managed Antigravity runtime
            </NativeButton>
          ) : null}
          {runtime.managed_installed ? (
            <NativeButton size="sm" variant="ghost" disabled={busy !== null} onClick={() => setConfirmRemoveRuntime(true)}>
              Remove managed runtime
            </NativeButton>
          ) : null}
        </SettingRow>
      </SettingGroup>

      {confirmRemoveRuntime ? (
        <ConfirmDialog
          title="Remove managed Antigravity runtime?"
          confirmLabel="Remove"
          tone="danger"
          cancelFocus
          onClose={() => setConfirmRemoveRuntime(false)}
          onConfirm={handleRemoveRuntime}
        >
          <p>Deletes the Orbyn-managed Antigravity runtime. Any binary on your PATH stays untouched.</p>
        </ConfirmDialog>
      ) : null}
    </>
  );
}
