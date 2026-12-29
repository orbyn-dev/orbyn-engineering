/** Settings → Providers → Connections: accounts, endpoints, credential binding, sign-in panels and add-account methods (frames provider-opencode, provider-connection-binding, provider-claude, provider-codex). */
import { useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import type { EngineStatus } from "../../../../../api/types";
import type { ConnectionTestResult } from "../../../../../generated/ConnectionTestResult";
import { useUi } from "../../../../../product/state/ui";
import { useWorkspace } from "../../../../../product/state/workspace";
import { useEngineModels } from "../../../../../product/state/modelStore";
import { CopyCommand } from "../../../../../ui/controls";
import { ConfirmDialog } from "../../../../../ui/Dialog";
import { NativeButton, ToggleSwitch } from "../../../../../ui/native";
import { api, ApiFailure } from "../../../api";
import { AntigravityCard } from "../../antigravity/AntigravityCard";
import { ClaudeRouterTokenRow } from "../../claude/ClaudeRouterTokenRow";
import { ClaudeSignInPanel } from "../../claude/ClaudeSignInPanel";
import { CodexCard } from "../../codex/CodexCard";
import { CursorCard } from "../../cursor/CursorCard";
import { KeyStorageRow, type KeyStorageState } from "../../../engineHost/KeyStorage";
import { useKeyStorage } from "../../../../enginehost";
import { useProvidersInUse } from "../../ProviderTable";
import { Callout, Facts, Mark, SummaryStrip, TonePill } from "../providerReadinessUi";
import { defaultModelSummary, familyOf, formatProbeTime, shortenHome, useInstanceBinding, useInstanceSecretKeys } from "../providerWorkspaceData";
import type { ProviderInstanceRecord } from "../../providerInstanceData";
import type { InstanceStore } from "../../ProviderInstances";

export interface ConnectionsAreaProps {
  engine: EngineStatus;
  engines: readonly EngineStatus[];
  instances: readonly ProviderInstanceRecord[];
  store: InstanceStore;
  limited: boolean;
  offline: boolean;
  focusSignInToken: number;
  onRecheck(): void;
  onEditInstance(id: string): void;
  onAddAccount(driver: string): void;
  onAddProvider(): void;
}

const AUTH_METHOD_LABELS: Record<string, string> = { oauth: "OAuth", api_key: "API key", enterprise: "Enterprise" };
const HARNESS_INTERFACE_LABELS: Record<string, string> = { acp: "ACP", agui: "AG-UI", native: "Native", terminal: "Terminal" };

function originOf(raw: string | null | undefined): string | null {
  const trimmed = raw?.trim();
  if (!trimmed) return null;
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol === "http:" || parsed.protocol === "https:") return parsed.origin;
  } catch { /* ignore malformed URLs so paths, queries, and embedded credentials never leak */ }
  return null;
}

function formatAuthMethod(method: string | null | undefined): string | null {
  const trimmed = method?.trim();
  if (!trimmed) return null;
  return AUTH_METHOD_LABELS[trimmed.toLowerCase()] ?? trimmed;
}

function harnessInterfaceOf(tier: string | null | undefined): string | null {
  const trimmed = tier?.trim();
  if (!trimmed) return null;
  return HARNESS_INTERFACE_LABELS[trimmed.toLowerCase()] ?? trimmed;
}

function opencodeConnectionOf(instance: ProviderInstanceRecord | null): { mode: string; origin: string | null } {
  if (instance?.server_url?.trim()) {
    return { mode: "External OpenCode server", origin: originOf(instance.server_url) };
  }
  return { mode: "Local OpenCode", origin: null };
}

function backendOf(engine: EngineStatus, accountEngines: readonly EngineStatus[], instances: readonly ProviderInstanceRecord[]): string {
  switch (familyOf(engine)) {
    case "claude": return "Anthropic via Claude Code";
    case "codex": return "OpenAI via Codex";
    case "antigravity": return "Google via Antigravity";
    case "deepseek": return "DeepSeek via ACP";
    case "opencode": {
      let hasExternal = false;
      let hasLocal = false;
      for (const account of accountEngines) {
        const inst = instances.find((candidate) => candidate.id === account.id);
        if (inst?.server_url?.trim()) hasExternal = true;
        else hasLocal = true;
      }
      if (hasExternal && hasLocal) return "Local OpenCode · External OpenCode server";
      return hasExternal ? "External OpenCode server" : "Local OpenCode";
    }
    case "pi": return "Pi provider";
    default: return engine.tier === "acp" ? "ACP agent" : "Provider CLI";
  }
}

/** Methods that really exist for this provider: in-app sign-in panels, named account editors and the custom provider flow. */
function addMethods(family: string): { label: string; kind: "signin" | "account" | "provider" }[] {
  switch (family) {
    case "claude": return [
      { label: "Native login", kind: "signin" }, { label: "API key", kind: "signin" },
      { label: "Cloud profile", kind: "account" }, { label: "Compatible endpoint", kind: "account" },
    ];
    case "codex": return [
      { label: "Native login", kind: "signin" }, { label: "API key", kind: "signin" }, { label: "Custom provider", kind: "provider" },
    ];
    case "antigravity": return [
      { label: "Native login", kind: "signin" }, { label: "API key", kind: "signin" }, { label: "Cloud profile", kind: "signin" },
    ];
    case "opencode": return [
      { label: "Native login", kind: "signin" }, { label: "API key", kind: "account" }, { label: "Compatible endpoint", kind: "account" },
    ];
    case "pi": return [{ label: "API key", kind: "account" }, { label: "Compatible endpoint", kind: "account" }];
    case "deepseek": return [{ label: "API key", kind: "signin" }, { label: "Named account", kind: "account" }];
    default: return [];
  }
}

/** Changing an endpoint never moves a stored credential silently; the service keeps the binding and asks for explicit rebind. */
function EndpointBinding({ accountName, endpointKey, binding, loading, error, covers, onEdit, onRebind, rebinding }: {
  accountName: string;
  endpointKey: string;
  binding: ReturnType<typeof useInstanceBinding>;
  loading: boolean;
  error: string | null;
  covers: boolean;
  onEdit(): void;
  onRebind(): void;
  rebinding: boolean;
}) {
  let host = endpointKey;
  try { host = new URL(endpointKey).host; } catch { /* keep the entered text */ }
  const saved = binding.data?.saved_credential_aliases ?? [];
  const bound = binding.data?.bound === true;
  const unbound = saved.length > 0 && !loading && !(bound && covers);
  if (!error && !unbound) return null;
  const boundHost = binding.data?.host ?? binding.data?.endpoint ?? "the provider default endpoint";
  const title = error ? "Credential binding" : "Credential is not bound to this endpoint";
  return (
    <Callout
      title={title}
      tone={unbound ? "alert" : "warn"}
      actions={<>
        {unbound ? (
          <NativeButton size="sm" variant="primary" busy={rebinding} aria-label={`Rebind saved credentials for ${accountName}`} onClick={onRebind}>Rebind saved credentials</NativeButton>
        ) : null}
        <NativeButton size="sm" variant={unbound ? "secondary" : "primary"} aria-label={`Change endpoint for ${accountName}`} onClick={onEdit}>Change endpoint</NativeButton>
      </>}
    >
      <p>
        {error
          ? `The endpoint binding could not be read: ${error}`
          : `${saved.join(", ")} is stored for this account but is not bound to ${host || "the current endpoint"} (bound: ${boundHost}), so Orbyn withholds it until you rebind.`}
      </p>
    </Callout>
  );
}


function AccountRow({ account, instance, store, onEdit, inUse, limited = false }: {
  account: EngineStatus;
  instance: ProviderInstanceRecord | null;
  store: InstanceStore;
  onEdit(): void;
  inUse: ReturnType<typeof useProvidersInUse>;
  limited?: boolean;
}) {
  const [confirming, setConfirming] = useState(false);
  const [testResult, setTestResult] = useState<ConnectionTestResult | null>(null);
  const [testError, setTestError] = useState<ApiFailure | null>(null);
  const [testing, setTesting] = useState(false);
  const [rebinding, setRebinding] = useState(false);
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const threads = useWorkspace((state) => state.threads);
  const pushToast = useUi((state) => state.pushToast);
  const keys = useInstanceSecretKeys(instance?.id ?? null);
  const endpointKey = instance ? (instance.server_url ?? instance.base_url ?? "") : "";
  const binding = useInstanceBinding(instance?.id ?? null, endpointKey);
  useEffect(() => { setTestResult(null); setTestError(null); }, [instance?.id, endpointKey]);
  const running = instance ? Object.values(threads).find((thread) => thread.engine === account.id && thread.active_run !== null) : undefined;
  const runningReason = running ? `A thread is running on ${account.name}: “${running.title}”. Stop it, then remove it.` : null;
  const canModels = account.installed && account.auth !== "logged_out" && account.start_issue?.kind !== "signed_out";
  const models = useEngineModels(canModels ? account.id : null);
  const summary = canModels && models ? defaultModelSummary(models) : null;
  const family = familyOf(account);
  const opencode = family === "opencode";
  const opencodeConn = opencode ? opencodeConnectionOf(instance) : null;
  const title = instance
    ? `${instance.name ?? instance.id} · ${opencode ? opencodeConn!.mode : instance.server_url ? "compatible endpoint" : instance.base_url ? "router endpoint" : "account"}`
    : account.name;
  const pill = needsDeepSeekKey(account)
    ? { tone: "wait" as const, label: "Not connected" }
    : account.auth === "logged_in"
    ? { tone: "good" as const, label: instance || family === "deepseek" ? "Connected" : "Active" }
    : account.auth === "logged_out"
      ? { tone: "wait" as const, label: "Sign in required" }
      : account.auth === "not_applicable"
        ? { tone: "muted" as const, label: "Sign-in not required" }
        : limited
          ? { tone: "muted" as const, label: "No sign-in action" }
          : { tone: "wait" as const, label: "Sign-in unknown" };
  const storedCredential = !instance
    ? null
    : keys.loading
      ? "Checking keychain…"
      : !keys.available
        ? "Secret store unavailable"
        : keys.keys.length > 0
          ? `Orbyn secret store · ${keys.keys.join(", ")}`
          : null;
  const customEndpoint = opencode ? null : (instance?.server_url ?? instance?.base_url ?? account.endpoint_origin ?? null);
  const authMethod = opencode ? formatAuthMethod(instance?.auth_method) : null;
  const harnessInterface = opencode ? harnessInterfaceOf(account.tier) : null;
  const opencodeFacts: readonly (readonly [string, ReactNode])[] | null = opencode
    ? [
        ["Connection", opencodeConn!.origin ? `${opencodeConn!.mode} · ${opencodeConn!.origin}` : opencodeConn!.mode],
        ["Auth method", authMethod ?? <span className="pw-muted">Not reported</span>],
        ["Organization", <span className="pw-muted">Not reported by OpenCode</span>],
        ...(harnessInterface ? [["Harness interface", harnessInterface] as const] : []),
      ]
    : null;
  const defaultModelText = summary && summary.main !== "—"
    ? (summary.small ? `${summary.main} · ${summary.small}` : summary.main)
    : null;
  const orgProject = instance?.gcp_project ?? (instance?.projects?.length ? instance.projects.join(", ") : null);
  const savedAliases = binding.data?.saved_credential_aliases ?? [];
  const bindingLoading = Boolean(instance) && binding.status === "loading" && !binding.data;
  const bindingError = binding.error?.message ?? null;
  const covers = binding.data
    ? savedAliases.length === binding.data.credential_aliases.length
      && savedAliases.every((alias) => binding.data!.credential_aliases.includes(alias))
      && (binding.data.endpoint ?? null) === (endpointKey || null)
    : false;
  const bindingFact = !instance
    ? null
    : bindingLoading
      ? "Checking binding…"
      : bindingError
        ? "Binding unavailable"
        : savedAliases.length === 0
          ? null
          : binding.data?.bound && covers
            ? `Bound to ${binding.data.host ?? binding.data.endpoint ?? "current endpoint"} · ${binding.data.credential_aliases.join(", ")}`
            : binding.data?.bound
              ? `Needs rebind · saved ${savedAliases.join(", ")}`
              : `Unbound · ${savedAliases.join(", ")} withheld`;
  const instanceMeta = [
    orgProject,
    storedCredential,
    bindingFact,
    instance?.program ? shortenHome(instance.program) : null,
  ].filter((item): item is string => Boolean(item));
  const runTest = async () => {
    if (!instance) return;
    setTesting(true);
    setTestError(null);
    try {
      const result = await api.testProviderInstance(instance.id);
      setTestResult(result);
      binding.reload();
    } catch (failure) {
      setTestResult(null);
      setTestError(failure instanceof ApiFailure ? failure : new ApiFailure("unexpected", "The connection test could not run.", 0));
    } finally {
      setTesting(false);
    }
  };
  const runRebind = async () => {
    if (!instance || savedAliases.length === 0) return;
    setRebinding(true);
    setTestError(null);
    try {
      const result = await api.rebindProviderInstance(instance.id, {
        credential_aliases: savedAliases,
        ...(store.revision ? { expected_revision: store.revision } : {}),
      });
      pushToast(`${result.binding.credential_aliases.join(", ")} bound to ${result.binding.host ?? result.binding.endpoint ?? "the current endpoint"}`);
      binding.reload();
    } catch (failure) {
      const apiFailure = failure instanceof ApiFailure ? failure : new ApiFailure("unexpected", "The credentials could not be rebound.", 0);
      setTestError(apiFailure);
    } finally {
      setRebinding(false);
    }
  };
  return (
    <div className="pw-account">
      <div className="pw-account-head">
        <Mark engine={account} />
        <div className="pw-account-title">
          <h4>{title}</h4>
          {account.auth === "logged_in" && account.account ? <small>Signed in as {account.account}</small> : null}
          {customEndpoint ? <small>{customEndpoint}</small> : null}
          {defaultModelText ? <small>{defaultModelText}</small> : null}
        </div>
        <TonePill tone={pill.tone} label={pill.label} />
        <span className="pw-grow" />
        <ToggleSwitch
          checked={!inUse.off.includes(account.id)}
          onChange={(checked) => void inUse.set(account.id, checked)}
          label={`Use ${account.name}`}
          disabled={inUse.blocked}
          hideLabel
        />
        {instance ? (
          <>
            <NativeButton
              size="sm"
              aria-label={`${instance.server_url ? "Change endpoint" : "Edit account"}: ${account.name}`}
              onClick={onEdit}
            >
              {instance.server_url ? "Change endpoint" : "Edit account"}
            </NativeButton>
            <NativeButton size="sm" variant="ghost" className="set-remove" aria-label={`Remove ${account.name}`} disabled={running !== undefined} title={runningReason ?? undefined} onClick={() => setConfirming(true)}>Remove…</NativeButton>
          </>
        ) : null}
      </div>
      {opencodeFacts ? <Facts items={opencodeFacts} /> : null}
      {instanceMeta.length > 0 ? (
        <div className="pw-account-meta">
          {instanceMeta.map((item) => <span key={item}>{item}</span>)}
        </div>
      ) : null}
      {runningReason ? <p className="pw-muted">{runningReason}</p> : null}
      {instance ? (
        <div className="pw-row-actions">
          <NativeButton size="sm" busy={testing} disabled={testing || bindingLoading} aria-label={`Test connection for ${account.name}`} onClick={() => void runTest()}>Test connection</NativeButton>
          {testError ? (
            <span className="pw-error" role="alert">
              {testError.message}
              {testError.code === "endpoint_binding_required" && savedAliases.length > 0 ? (
                <> <NativeButton size="sm" busy={rebinding} aria-label={`Rebind saved credentials for ${account.name}`} onClick={() => void runRebind()}>Rebind saved credentials</NativeButton></>
              ) : null}
            </span>
          ) : testResult ? (
            <span className="pw-muted" role="status">
              {testResult.ok ? "Passed" : "Failed"} · {testResult.stage} · {formatProbeTime(testResult.checked_at)} · {testResult.message} No prompt or paid model traffic was sent.
            </span>
          ) : (
            <span className="pw-muted">Read-only check; no prompts or paid traffic.</span>
          )}
        </div>
      ) : null}
      {instance ? (
        <EndpointBinding
          accountName={account.name}
          endpointKey={endpointKey}
          binding={binding}
          loading={bindingLoading}
          error={bindingError}
          covers={covers}
          onEdit={onEdit}
          onRebind={() => void runRebind()}
          rebinding={rebinding}
        />
      ) : null}
      {confirming && instance ? (
        <ConfirmDialog
          title={`Remove ${account.name}?`}
          confirmLabel="Remove"
          tone="danger"
          onClose={() => setConfirming(false)}
          onConfirm={async () => {
            const reason = await store.save(store.raw.filter((value) => (value as { id?: string } | null)?.id !== instance.id));
            if (reason) throw new ApiFailure("invalid_input", reason, 400);
            await refreshEngines();
            pushToast(`${account.name} removed`);
            setConfirming(false);
          }}
        >
          <p>It leaves Orbyn’s list. Its sign-in and sessions stay with the engine.</p>
        </ConfirmDialog>
      ) : null}
    </div>
  );
}

function needsDeepSeekKey(engine: EngineStatus): boolean {
  return familyOf(engine) === "deepseek" && (engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out");
}

function showsSignInCommand(engine: EngineStatus): boolean {
  const signedOut = engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out";
  return familyOf(engine) !== "deepseek" && Boolean(engine.sign_in_command) && (signedOut || (engine.tier === "acp" && engine.auth === "not_applicable"));
}

function hasSignInBody(engine: EngineStatus, hasDeepSeekKeyStorage: boolean): boolean {
  const family = familyOf(engine);
  return showsSignInCommand(engine)
    || family === "claude"
    || family === "codex"
    || family === "antigravity"
    || family === "cursor"
    || (family === "deepseek" && hasDeepSeekKeyStorage)
    || needsDeepSeekKey(engine);
}

function SignInSection({ engine, store, hasDeepSeekKeyStorage, keyStorage, onRecheck, focusToken, focusRef }: {
  engine: EngineStatus;
  store: InstanceStore;
  hasDeepSeekKeyStorage: boolean;
  keyStorage: KeyStorageState;
  onRecheck(): void;
  focusToken: number;
  focusRef: RefObject<HTMLDivElement | null>;
}) {
  const family = familyOf(engine);
  useEffect(() => {
    if (focusToken <= 0) return;
    const root = focusRef.current;
    if (!root) return;
    root.scrollIntoView?.({ block: "nearest" });
    (root.querySelector<HTMLElement>("button, input, select, a[href], [tabindex]") ?? root).focus();
  }, [focusToken, focusRef]);
  const showSignInCommand = showsSignInCommand(engine);
  return (
    <div ref={focusRef} id="pw-sign-in" tabIndex={-1} className="pw-signin" data-pw-signin>
      {!needsDeepSeekKey(engine) ? (
        <h3 className="pw-h">{family === "deepseek" ? "API key settings" : "Sign in and connection"}</h3>
      ) : null}
      {showSignInCommand && engine.sign_in_command ? (
        <div className="pw-row-actions">
          <CopyCommand command={engine.sign_in_command} label="Copy sign-in command" />
        </div>
      ) : null}
      {family === "claude" ? (
        <>
          <ClaudeSignInPanel engineId={engine.id} signedIn={engine.auth === "logged_in"} onChanged={onRecheck} />
          <ClaudeRouterTokenRow engineId={engine.id} />
        </>
      ) : family === "codex" ? (
        <CodexCard engine={engine} onChanged={onRecheck} />
      ) : family === "antigravity" ? (
        <AntigravityCard instanceId={engine.instance_of ? engine.id : undefined} onRefresh={onRecheck} />
      ) : family === "cursor" ? (
        <CursorCard engine={engine} store={store} />
      ) : family === "deepseek" ? (
        <>
          {needsDeepSeekKey(engine) ? (
            <Callout title="API key required" tone="warn">
              <p>
                {hasDeepSeekKeyStorage ? (
                  <>
                    Save <code>DEEPSEEK_API_KEY</code> in your system keychain below, or add a named account for a separate key or custom endpoint.
                  </>
                ) : (
                  <>
                    Set <code>DEEPSEEK_API_KEY</code> in your environment, or add a named account for an
                    additional key or custom endpoint.
                  </>
                )}
              </p>
            </Callout>
          ) : null}
          <KeyStorageRow engineId={engine.id} envVar="DEEPSEEK_API_KEY" onChanged={onRecheck} storage={keyStorage} />
        </>
      ) : null}
    </div>
  );
}

export function ConnectionsArea(props: ConnectionsAreaProps) {
  const {
    engine, engines, instances, store, limited, offline, focusSignInToken, onRecheck, onEditInstance, onAddAccount,
    onAddProvider,
  } = props;
  const family = familyOf(engine);
  const signInRef = useRef<HTMLDivElement | null>(null);
  const [localFocus, setLocalFocus] = useState(0);
  const inUse = useProvidersInUse();
  const keyStorage = useKeyStorage();
  const hasDeepSeekKeyStorage = family === "deepseek" && Boolean(keyStorage.rows?.some((entry) => entry.engine_id === engine.id));
  const instanceEngines = engines.filter((entry) => entry.instance_of === family);
  const showBase = instanceEngines.length === 0 || family === "deepseek" || (engine.account !== null && engine.account !== undefined && !instanceEngines.some((entry) => entry.account === engine.account));
  const accountEngines = [...(showBase ? [engine] : []), ...instanceEngines];
  const hasSignIn = hasSignInBody(engine, hasDeepSeekKeyStorage);
  const canFocusSignIn = family === "deepseek" ? hasDeepSeekKeyStorage : hasSignIn;
  const methods = limited ? [] : addMethods(family).filter((method) => method.kind !== "signin" || canFocusSignIn);
  const focusSignIn = () => setLocalFocus((value) => value + 1);
  return (
    <div className="pw-connections">
      <SummaryStrip>
        <span>Account <b>{needsDeepSeekKey(engine) ? "Not connected" : engine.account ?? (engine.auth === "logged_in" ? (family === "deepseek" ? "Connected" : "Signed in") : engine.auth === "logged_out" ? (family === "deepseek" ? "Not connected" : "Sign in required") : engine.auth === "not_applicable" ? "Sign-in not required" : limited ? "No sign-in action" : "Unknown")}</b></span>
        <span>Backend <b>{backendOf(engine, accountEngines, instances)}</b></span>
        <span>Endpoint <b>{engine.endpoint_origin ? (originOf(engine.endpoint_origin) ?? "Custom endpoint") : "Provider default"}</b></span>
        <span>Accounts <b>{accountEngines.length}</b></span>
      </SummaryStrip>
      {offline ? <p className="pw-muted">Offline · account details are from the last known state.</p> : null}
      {inUse.error ? <p className="pw-error" role="alert">{inUse.error}</p> : null}
      {limited ? (
        <Callout title="This adapter has no sign-in action">
          <p>
            This adapter has no sign-in action, so sign-in controls are hidden. Use Locate executable and Recheck in the header above, or open Advanced for runtime details.
          </p>
        </Callout>
      ) : null}
      {!limited && (instances.length > 0 || family === "opencode") ? (
        <Callout title="Accounts are separate choices">
          <p>
            Each account keeps its own models, variants, and defaults—switching accounts never copies settings across them.
          </p>
        </Callout>
      ) : null}
      <h3 className="pw-h">Accounts</h3>
      {accountEngines.length === 0 ? <p className="pw-muted">No account is recorded yet.</p> : null}
      {accountEngines.map((account) => {
        const instance = instances.find((candidate) => candidate.id === account.id) ?? null;
        return (
          <AccountRow
            key={account.id}
            account={account}
            instance={instance}
            store={store}
            onEdit={() => onEditInstance(account.id)}
            inUse={inUse}
            limited={limited}
          />
        );
      })}
      {limited ? null : (
        <>
          {hasSignIn ? (
            <SignInSection
              engine={engine}
              store={store}
              hasDeepSeekKeyStorage={hasDeepSeekKeyStorage}
              keyStorage={keyStorage}
              onRecheck={onRecheck}
              focusToken={focusSignInToken + localFocus}
              focusRef={signInRef}
            />
          ) : null}
          {family === "deepseek" || family === "codex" || family === "antigravity" ? null : (
            <KeyStorageRow engineId={engine.id} onChanged={onRecheck} storage={keyStorage} />
          )}
          {methods.length > 0 ? (
            <>
              <h3 className="pw-h">Add an account</h3>
              <p className="pw-muted">
                Credentials stay in your secret store or provider login, and each named account keeps its own endpoint and scope.
              </p>
              <div className="pw-controls">
                {methods.map((method) => (
                  <NativeButton
                    key={method.label}
                    size="sm"
                    variant={method.kind === "provider" ? "primary" : "secondary"}
                    onClick={() => {
                      if (method.kind === "signin") focusSignIn();
                      else if (method.kind === "provider") onAddProvider();
                      else onAddAccount(family);
                    }}
                  >
                    {method.label}
                  </NativeButton>
                ))}
              </div>
            </>
          ) : null}
        </>
      )}
    </div>
  );
}
