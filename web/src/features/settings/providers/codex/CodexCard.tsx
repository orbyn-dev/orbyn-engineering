import { Info } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { EngineStatus, EngineTools } from "../../../../api/types";
import type { CodexAuthPhase } from "../../../../generated/CodexAuthPhase";
import type { CodexAuthStatus } from "../../../../generated/CodexAuthStatus";
import type { CodexMcpOauthResponse } from "../../../../generated/CodexMcpOauthResponse";
import { toFailure } from "../../../../lib/useAsync";
import { CopyCommand, LinkButton } from "../../../../ui/controls";
import { NativeButton, StatusPill } from "../../../../ui/native";
import {
  api,
  cancelCodexAuth,
  codexAuthStatus,
  installManagedCodex,
  logoutCodexAuth,
  startCodexAuth,
  startCodexMcpOauth,
} from "../../api";
import { SettingGroup, SettingRow } from "../../rows/SettingRow";
import { SettingsBanner } from "../../rows/SettingsBanner";

const POLL_INTERVAL_MS = 1500;

function isPollingPhase(phase: CodexAuthPhase | undefined): boolean {
  return phase === "starting" || phase === "waiting" || phase === "verifying";
}

function managedDescription(status: CodexAuthStatus | null): string {
  const managed = status?.managed;
  if (!managed) return "Install a Codex runtime managed by Orbyn.";
  const parts: string[] = [];
  if (managed.installed_version) parts.push(`Installed ${managed.installed_version}`);
  if (managed.available_version && managed.available_version !== managed.installed_version) {
    parts.push(`${managed.available_version} available`);
  }
  if (parts.length > 0) return parts.join(" · ");
  return "Install a Codex runtime managed by Orbyn.";
}

function accountDescription(engine: EngineStatus, status: CodexAuthStatus | null): string {
  const account = status?.account ?? engine.account ?? null;
  const plan = status?.plan ?? null;
  if (account && plan) return `Signed in as ${account} · ${plan}`;
  if (account) return `Signed in as ${account}`;
  if (engine.auth === "logged_in" || status?.phase === "succeeded") {
    return plan ? `Signed in · ${plan}` : "Signed in";
  }
  if (status?.phase === "starting") return "Starting sign-in…";
  if (status?.phase === "waiting") return "Waiting for sign-in to complete…";
  if (status?.phase === "verifying") return "Verifying sign-in…";
  return "Not signed in";
}

export function CodexCard({ engine, onChanged }: { engine: EngineStatus; onChanged?: () => void }) {
  const [status, setStatus] = useState<CodexAuthStatus | null>(null);
  const [tools, setTools] = useState<EngineTools | null>(null);
  const [apiKey, setApiKey] = useState("");
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [showCancelNotice, setShowCancelNotice] = useState(false);
  const [mcpResults, setMcpResults] = useState<Record<string, CodexMcpOauthResponse>>({});
  const [mcpBusy, setMcpBusy] = useState<Record<string, boolean>>({});
  const prevPhaseRef = useRef<CodexAuthPhase | null>(null);
  const onChangedRef = useRef(onChanged);
  const activeEngineRef = useRef(engine.id);
  const mountedRef = useRef(true);
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);
  const chatgptBtnRef = useRef<HTMLButtonElement | null>(null);
  const deviceCodeBtnRef = useRef<HTMLButtonElement | null>(null);
  const restoreSignInFocusRef = useRef<"chatgpt" | "device_code" | null>(null);
  onChangedRef.current = onChanged;
  activeEngineRef.current = engine.id;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const isCurrentRequest = (requestEngineId: string) =>
    mountedRef.current && activeEngineRef.current === requestEngineId;

  const applyStatus = (next: CodexAuthStatus | null | undefined, fromInitialLoad = false) => {
    if (!mountedRef.current) return;
    if (!next || typeof next !== "object" || typeof next.phase !== "string") return;
    const prevPhase = prevPhaseRef.current;
    prevPhaseRef.current = next.phase;
    setStatus(next);
    if (!fromInitialLoad && next.phase === "succeeded" && prevPhase !== "succeeded") {
      onChangedRef.current?.();
    }
  };

  useEffect(() => {
    const controller = new AbortController();
    const requestEngineId = engine.id;
    prevPhaseRef.current = null;
    restoreSignInFocusRef.current = null;
    setStatus(null);
    setTools(null);
    setBusyAction(null);
    setActionError(null);
    setShowCancelNotice(false);
    setMcpResults({});
    setMcpBusy({});
    setApiKey("");

    void codexAuthStatus(requestEngineId, controller.signal)
      .then((next) => {
        // A sign-in action may already have established a newer phase for this engine.
        if (!controller.signal.aborted && isCurrentRequest(requestEngineId) && prevPhaseRef.current === null) {
          applyStatus(next, true);
        }
      })
      .catch(() => undefined);

    void api
      .engineTools(requestEngineId, false, controller.signal)
      .then((next) => {
        if (
          !controller.signal.aborted &&
          isCurrentRequest(requestEngineId) &&
          next &&
          typeof next === "object" &&
          Array.isArray(next.groups)
        ) {
          setTools(next);
        }
      })
      .catch(() => undefined);

    return () => controller.abort();
  }, [engine.id]);

  const phase = status?.phase;
  useEffect(() => {
    if (!isPollingPhase(phase)) return;
    let cancelled = false;
    let timer: number | undefined;
    const controller = new AbortController();
    const requestEngineId = engine.id;

    const scheduleNext = () => {
      if (cancelled || controller.signal.aborted) return;
      timer = window.setTimeout(() => {
        timer = undefined;
        void poll();
      }, POLL_INTERVAL_MS);
    };

    const poll = async () => {
      let nextPhase: CodexAuthPhase | undefined = phase;
      try {
        const next = await codexAuthStatus(requestEngineId, controller.signal);
        if (!cancelled && !controller.signal.aborted && isCurrentRequest(requestEngineId)) {
          if (next && typeof next === "object" && typeof next.phase === "string") {
            nextPhase = next.phase;
          }
          applyStatus(next, false);
        }
      } catch {
        // Keep polling across transient errors while still in an active auth phase.
      } finally {
        if (
          !cancelled &&
          !controller.signal.aborted &&
          isCurrentRequest(requestEngineId) &&
          isPollingPhase(nextPhase)
        ) {
          scheduleNext();
        }
      }
    };

    scheduleNext();

    return () => {
      cancelled = true;
      controller.abort();
      if (timer !== undefined) window.clearTimeout(timer);
    };
  }, [engine.id, phase, status?.flow_id]);

  const runAuthAction = async (key: string, fn: () => Promise<CodexAuthStatus>) => {
    if (busyAction !== null) return;
    const requestEngineId = engine.id;
    setBusyAction(key);
    setActionError(null);
    if (key !== "cancel") setShowCancelNotice(false);
    try {
      const next = await fn();
      if (!isCurrentRequest(requestEngineId)) return;
      if (key === "cancel" && next.phase === "cancelled") setShowCancelNotice(true);
      applyStatus(next, false);
    } catch (failure) {
      if (!isCurrentRequest(requestEngineId)) return;
      setActionError(toFailure(failure).message);
    } finally {
      if (isCurrentRequest(requestEngineId)) {
        setBusyAction(null);
      }
    }
  };

  const handleApiKeySubmit = async () => {
    const trimmed = apiKey.trim();
    if (!trimmed || busyAction !== null) return;
    setApiKey("");
    const requestEngineId = engine.id;
    await runAuthAction("api_key", () =>
      startCodexAuth(requestEngineId, { method: "api_key", api_key: trimmed }),
    );
  };

  const handleSignOut = async () => {
    if (busyAction !== null) return;
    const requestEngineId = engine.id;
    setBusyAction("logout");
    setActionError(null);
    setShowCancelNotice(false);
    try {
      const next = await logoutCodexAuth(requestEngineId);
      if (!isCurrentRequest(requestEngineId)) return;
      prevPhaseRef.current = next.phase;
      setStatus(next);
      onChangedRef.current?.();
    } catch (failure) {
      if (!isCurrentRequest(requestEngineId)) return;
      setActionError(toFailure(failure).message);
    } finally {
      if (isCurrentRequest(requestEngineId)) {
        setBusyAction(null);
      }
    }
  };

  const handleMcpSignIn = async (serverName: string) => {
    if (mcpBusy[serverName]) return;
    const requestEngineId = engine.id;
    setMcpBusy((prev) => ({ ...prev, [serverName]: true }));
    setActionError(null);
    try {
      const res = await startCodexMcpOauth(requestEngineId, { server: serverName });
      if (!isCurrentRequest(requestEngineId)) return;
      setMcpResults((prev) => ({ ...prev, [serverName]: res }));
    } catch (failure) {
      if (!isCurrentRequest(requestEngineId)) return;
      setActionError(toFailure(failure).message);
    } finally {
      if (isCurrentRequest(requestEngineId)) {
        setMcpBusy((prev) => ({ ...prev, [serverName]: false }));
      }
    }
  };

  const handleInstallManaged = async () => {
    if (busyAction !== null) return;
    const requestEngineId = engine.id;
    setBusyAction("managed");
    setActionError(null);
    try {
      const managed = await installManagedCodex(requestEngineId);
      if (!isCurrentRequest(requestEngineId)) return;
      setStatus((prev) => (prev ? { ...prev, managed } : prev));
      onChangedRef.current?.();
    } catch (failure) {
      if (!isCurrentRequest(requestEngineId)) return;
      setActionError(toFailure(failure).message);
    } finally {
      if (isCurrentRequest(requestEngineId)) {
        setBusyAction(null);
      }
    }
  };

  const active = isPollingPhase(status?.phase);
  const signedIn = engine.auth === "logged_in" || status?.phase === "succeeded";
  const isShadowHome = Boolean(status?.shadow_home || engine.instance_of === "codex");
  const managedSource = status?.managed?.source;
  const showManaged =
    !engine.installed ||
    managedSource === "managed" ||
    managedSource === "available" ||
    managedSource === "error";
  const mcpNeedsSignIn =
    (Array.isArray(tools?.groups) ? tools.groups : [])
      .find((group) => group.id === "mcp")
      ?.items?.filter((entry) => entry.state === "needs_sign_in") ?? [];

  const isDeviceFlow = status?.method === "device_code" || Boolean(status?.user_code);
  const showChatgptLink = active && !isDeviceFlow && Boolean(status?.auth_url);
  const showDeviceChallenge = active && isDeviceFlow && Boolean(status?.user_code && status?.auth_url);

  useEffect(() => {
    if (!restoreSignInFocusRef.current || busyAction !== null) return;
    const targetKind = restoreSignInFocusRef.current;
    restoreSignInFocusRef.current = null;
    const activeEl = document.activeElement;
    if (activeEl && activeEl !== document.body && activeEl !== document.documentElement) return;
    if (!active) (targetKind === "device_code" ? deviceCodeBtnRef.current : chatgptBtnRef.current)?.focus();
    else cancelBtnRef.current?.focus();
  }, [active, busyAction]);

  const handleCancelAuth = () => {
    const activeEl = document.activeElement;
    if (cancelBtnRef.current && (activeEl === cancelBtnRef.current || cancelBtnRef.current.contains(activeEl))) {
      restoreSignInFocusRef.current = isDeviceFlow ? "device_code" : "chatgpt";
    }
    return runAuthAction("cancel", () => cancelCodexAuth(engine.id));
  };

  return (
    <SettingGroup title="Codex sign-in & runtime">
      {actionError ? <SettingsBanner tone="err">{actionError}</SettingsBanner> : null}
      {!actionError && status?.phase === "failed" && status.message ? (
        <SettingsBanner tone="err">{status.message}</SettingsBanner>
      ) : null}
      {!actionError && showCancelNotice && status?.phase === "cancelled" ? (
        <SettingsBanner tone="info" icon={<Info size={16} aria-hidden />}>
          Sign-in cancelled.
        </SettingsBanner>
      ) : null}

      {isShadowHome ? (
        <SettingRow
          title="Account isolation"
          tag={<StatusPill tone="idle" label="Isolated account" />}
          description="Isolated account · shares Codex sessions & config"
        />
      ) : null}

      <SettingRow
        title="Codex account"
        description={accountDescription(engine, status)}
        note={status?.phase !== "failed" && status?.phase !== "cancelled" && status?.message ? status.message : undefined}
      >
        {signedIn ? (
          <NativeButton
            size="sm"
            busy={busyAction === "logout"}
            disabled={busyAction !== null}
            onClick={() => void handleSignOut()}
          >
            Sign out
          </NativeButton>
        ) : null}
        {active ? (
          <NativeButton
            ref={cancelBtnRef}
            size="sm"
            busy={busyAction === "cancel"}
            disabled={busyAction !== null}
            onClick={() => void handleCancelAuth()}
          >
            Cancel
          </NativeButton>
        ) : null}
      </SettingRow>

      <SettingRow
        title="Sign in with browser"
        description="Authenticate with your ChatGPT subscription in the browser."
      >
        {showChatgptLink && status?.auth_url ? (
          <LinkButton small href={status.auth_url} target="_blank" rel="noreferrer">
            Open ChatGPT sign-in
          </LinkButton>
        ) : null}
        <NativeButton
          ref={chatgptBtnRef}
          size="sm"
          variant="primary"
          busy={busyAction === "chatgpt"}
          disabled={busyAction !== null}
          onClick={() =>
            void runAuthAction("chatgpt", () => startCodexAuth(engine.id, { method: "chatgpt" }))
          }
        >
          Sign in with ChatGPT
        </NativeButton>
      </SettingRow>

      <SettingRow
        title="Device code"
        description="Sign in from another browser using a one-time verification code."
      >
        {showDeviceChallenge && status?.user_code && status.auth_url ? (
          <div className="set-inline-control">
            <CopyCommand command={status.user_code} label="Copy device code" />
            <LinkButton small href={status.auth_url} target="_blank" rel="noreferrer">
              Open verification URL
            </LinkButton>
          </div>
        ) : null}
        <NativeButton
          ref={deviceCodeBtnRef}
          size="sm"
          busy={busyAction === "device_code"}
          disabled={busyAction !== null}
          onClick={() =>
            void runAuthAction("device_code", () =>
              startCodexAuth(engine.id, { method: "device_code" }),
            )
          }
        >
          Use device code
        </NativeButton>
      </SettingRow>

      <SettingRow
        title="API key sign-in"
        description="Send an OpenAI API key to Codex. The key is not kept in this form."
      >
        <form
          className="set-inline-control"
          onSubmit={(event) => {
            event.preventDefault();
            void handleApiKeySubmit();
          }}
        >
          <input
            type="password"
            className="set-name-input"
            aria-label="OpenAI API key"
            placeholder="sk-..."
            autoComplete="off"
            value={apiKey}
            onChange={(event) => setApiKey(event.target.value)}
          />
          <NativeButton
            size="sm"
            type="submit"
            busy={busyAction === "api_key"}
            disabled={busyAction !== null || apiKey.trim().length === 0}
          >
            Save API key
          </NativeButton>
        </form>
      </SettingRow>

      {mcpNeedsSignIn.map((entry) => {
        const result = mcpResults[entry.name];
        const connected = Boolean(result?.already_connected);
        return (
          <SettingRow
            key={entry.name}
            title={`MCP · ${entry.name}`}
            description={entry.reason ?? "Sign in required for this MCP server."}
          >
            {connected ? <StatusPill tone="done" label="Connected" /> : null}
            {!connected && result?.authorization_url ? (
              <LinkButton small href={result.authorization_url} target="_blank" rel="noreferrer" aria-label={`Open MCP sign-in for ${entry.name}`}>
                Open MCP sign-in
              </LinkButton>
            ) : null}
            {!connected ? (
              <NativeButton
                size="sm"
                busy={Boolean(mcpBusy[entry.name])}
                disabled={Boolean(mcpBusy[entry.name])}
                aria-label={`Sign in to ${entry.name}`}
                onClick={() => void handleMcpSignIn(entry.name)}
              >
                Sign in
              </NativeButton>
            ) : null}
          </SettingRow>
        );
      })}

      {showManaged ? (
        <SettingRow
          title="Managed Codex runtime"
          description={managedDescription(status)}
          note={status?.managed?.message ?? undefined}
        >
          <NativeButton
            size="sm"
            busy={busyAction === "managed" || status?.managed?.phase === "installing"}
            disabled={busyAction !== null}
            onClick={() => void handleInstallManaged()}
          >
            Install managed Codex
          </NativeButton>
        </SettingRow>
      ) : null}
    </SettingGroup>
  );
}
