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
  const [mcpResults, setMcpResults] = useState<Record<string, CodexMcpOauthResponse>>({});
  const [mcpBusy, setMcpBusy] = useState<Record<string, boolean>>({});
  const prevPhaseRef = useRef<CodexAuthPhase | null>(null);
  const onChangedRef = useRef(onChanged);
  onChangedRef.current = onChanged;

  const applyStatus = (next: CodexAuthStatus | null | undefined, fromInitialLoad = false) => {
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
    prevPhaseRef.current = null;
    setStatus(null);
    setTools(null);
    setActionError(null);
    setMcpResults({});
    setMcpBusy({});
    setApiKey("");

    void codexAuthStatus(engine.id, controller.signal)
      .then((next) => {
        if (!controller.signal.aborted) applyStatus(next, true);
      })
      .catch(() => undefined);

    void api
      .engineTools(engine.id, false, controller.signal)
      .then((next) => {
        if (!controller.signal.aborted && next && typeof next === "object" && Array.isArray(next.groups)) {
          setTools(next);
        }
      })
      .catch(() => undefined);

    return () => controller.abort();
  }, [engine.id]);

  const phase = status?.phase;
  useEffect(() => {
    if (!isPollingPhase(phase)) return;
    const controller = new AbortController();
    const timer = window.setTimeout(() => {
      void codexAuthStatus(engine.id, controller.signal)
        .then((next) => {
          if (!controller.signal.aborted) applyStatus(next, false);
        })
        .catch(() => undefined);
    }, POLL_INTERVAL_MS);

    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [engine.id, phase, status?.flow_id]);

  const runAuthAction = async (key: string, fn: () => Promise<CodexAuthStatus>) => {
    if (busyAction !== null) return;
    setBusyAction(key);
    setActionError(null);
    try {
      const next = await fn();
      applyStatus(next, false);
    } catch (failure) {
      setActionError(toFailure(failure).message);
    } finally {
      setBusyAction(null);
    }
  };

  const handleApiKeySubmit = async () => {
    const trimmed = apiKey.trim();
    if (!trimmed || busyAction !== null) return;
    setApiKey("");
    await runAuthAction("api_key", () =>
      startCodexAuth(engine.id, { method: "api_key", api_key: trimmed }),
    );
  };

  const handleSignOut = async () => {
    if (busyAction !== null) return;
    setBusyAction("logout");
    setActionError(null);
    try {
      const next = await logoutCodexAuth(engine.id);
      prevPhaseRef.current = next.phase;
      setStatus(next);
      onChangedRef.current?.();
    } catch (failure) {
      setActionError(toFailure(failure).message);
    } finally {
      setBusyAction(null);
    }
  };

  const handleMcpSignIn = async (serverName: string) => {
    if (mcpBusy[serverName]) return;
    setMcpBusy((prev) => ({ ...prev, [serverName]: true }));
    setActionError(null);
    try {
      const res = await startCodexMcpOauth(engine.id, { server: serverName });
      setMcpResults((prev) => ({ ...prev, [serverName]: res }));
    } catch (failure) {
      setActionError(toFailure(failure).message);
    } finally {
      setMcpBusy((prev) => ({ ...prev, [serverName]: false }));
    }
  };

  const handleInstallManaged = async () => {
    if (busyAction !== null) return;
    setBusyAction("managed");
    setActionError(null);
    try {
      const managed = await installManagedCodex(engine.id);
      setStatus((prev) => (prev ? { ...prev, managed } : prev));
      onChangedRef.current?.();
    } catch (failure) {
      setActionError(toFailure(failure).message);
    } finally {
      setBusyAction(null);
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

  return (
    <SettingGroup title="Codex sign-in & runtime">
      {actionError ? <SettingsBanner tone="err">{actionError}</SettingsBanner> : null}
      {!actionError && status?.phase === "failed" && status.message ? (
        <SettingsBanner tone="err">{status.message}</SettingsBanner>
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
        note={status?.phase !== "failed" && status?.message ? status.message : undefined}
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
            size="sm"
            busy={busyAction === "cancel"}
            disabled={busyAction !== null}
            onClick={() => void runAuthAction("cancel", () => cancelCodexAuth(engine.id))}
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
              <LinkButton small href={result.authorization_url} target="_blank" rel="noreferrer">
                Open MCP sign-in
              </LinkButton>
            ) : null}
            {!connected ? (
              <NativeButton
                size="sm"
                busy={Boolean(mcpBusy[entry.name])}
                disabled={Boolean(mcpBusy[entry.name])}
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
