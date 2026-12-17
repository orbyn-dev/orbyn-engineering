/** Settings → Providers → Connections: accounts, endpoints, credential binding, sign-in panels and add-account methods (frames provider-opencode, provider-connection-binding, provider-claude, provider-codex). */
import { useEffect, useRef, useState, type RefObject } from "react";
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
import { ClaudePathBanner, ClaudePathSettings } from "../../ClaudePath";
import { ClaudeRouterTokenRow } from "../../claude/ClaudeRouterTokenRow";
import { ClaudeSignInPanel } from "../../claude/ClaudeSignInPanel";
import { CodexCard } from "../../codex/CodexCard";
import { KeyStorageRow } from "../../../engineHost/KeyStorage";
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
  onOpenShared(): void;
  onOpenStates(): void;
}

function backendOf(engine: EngineStatus, instance?: ProviderInstanceRecord | null): string {
  if (instance?.server_url) return "OpenCode server";
  if (instance?.base_url) return "Anthropic-compatible router";
  switch (familyOf(engine)) {
    case "claude": return "Anthropic via Claude Code";
    case "codex": return "OpenAI via Codex";
    case "antigravity": return "Google via Antigravity";
    case "deepseek": return "DeepSeek via Orbyn ACP profile";
    case "opencode": return "OpenCode server";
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
    case "deepseek": return [{ label: "Native account", kind: "signin" }, { label: "API key", kind: "account" }];
    default: return [];
  }
}

/** Changing an endpoint never moves a stored credential silently; the instance editor asks for explicit binding. */
/** Changing an endpoint never moves a stored credential silently; the service keeps the binding and asks for explicit rebind. */
function EndpointBinding({ account, endpointKey, binding, loading, error, covers, onEdit, onRebind, rebinding }: {
  account: EngineStatus;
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
  if (!endpointKey && saved.length === 0) return null;
  const boundHost = binding.data?.host ?? binding.data?.endpoint ?? "the provider default endpoint";
  const bound = binding.data?.bound === true;
  const title = loading
    ? "Credential binding"
    : saved.length === 0
      ? "No stored credential to bind"
      : bound && covers
        ? "Credential bound to this endpoint"
        : "Credential is not bound to this endpoint";
  const tone = saved.length > 0 && !loading && !(bound && covers) ? "alert" as const : "warn" as const;
  return (
    <Callout
      title={title}
      tone={tone}
      actions={<>
        {saved.length > 0 && !loading && !(bound && covers) ? (
          <NativeButton size="sm" variant="primary" busy={rebinding} onClick={onRebind}>Rebind saved credentials</NativeButton>
        ) : null}
        <NativeButton size="sm" variant={saved.length > 0 && !(bound && covers) ? "secondary" : "primary"} onClick={onEdit}>Change endpoint</NativeButton>
      </>}
    >
      <p>
        {loading
          ? "Reading the saved endpoint binding…"
          : error
            ? `The endpoint binding could not be read: ${error}`
            : saved.length === 0
              ? `No credential is stored in Orbyn for this account. Changing the endpoint changes the URL only; ${account.name} keeps its own login.`
              : bound && covers
                ? `${saved.join(", ")} is bound to ${boundHost}. Changing the endpoint does not move the credential: Orbyn asks you to bind it explicitly, and the service withholds a saved credential that is not bound to the current endpoint.`
                : `${saved.join(", ")} is stored for this account but is not bound to ${host || "the current endpoint"} (bound: ${boundHost}). The service withholds it and refuses a connection test until every saved credential is rebound explicitly.`}
      </p>
    </Callout>
  );
}


function AccountRow({ account, base, instance, store, onEdit, inUse }: {
  account: EngineStatus;
  base: EngineStatus;
  instance: ProviderInstanceRecord | null;
  store: InstanceStore;
  onEdit(): void;
  inUse: ReturnType<typeof useProvidersInUse>;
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
  const summary = canModels && models ? defaultModelSummary(account, models) : null;
  const family = familyOf(account);
  const title = instance
    ? `${instance.name ?? instance.id} · ${instance.server_url ? "compatible endpoint" : instance.base_url ? "router endpoint" : family === "opencode" ? "native login" : "account"}`
    : account.name;
  const pill = account.auth === "logged_in"
    ? { tone: "good" as const, label: instance ? "Connected" : "Active" }
    : account.auth === "logged_out"
      ? { tone: "wait" as const, label: "Sign in required" }
      : account.auth === "not_applicable"
        ? { tone: "muted" as const, label: "Sign-in not required" }
        : { tone: "wait" as const, label: "Sign-in unknown" };
  const credential = keys.loading
    ? "Checking keychain…"
    : !keys.available
      ? "Secret store unavailable"
      : keys.keys.length > 0
        ? `Orbyn secret store · ${keys.keys.join(", ")}`
        : account.auth === "logged_in"
          ? "Provider’s own login; Orbyn stores no credential"
          : "No credential stored in Orbyn";
  const endpoint = instance?.server_url ?? instance?.base_url ?? account.endpoint_origin ?? "Provider default";
  const orgProject = instance?.gcp_project ?? (instance?.projects?.length ? instance.projects.join(", ") : "—");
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
          ? "No credential to bind"
          : binding.data?.bound && covers
            ? `Bound to ${binding.data.host ?? binding.data.endpoint ?? "current endpoint"} · ${binding.data.credential_aliases.join(", ")}`
            : binding.data?.bound
              ? `Needs rebind · saved ${savedAliases.join(", ")}`
              : `Unbound · ${savedAliases.join(", ")} withheld`;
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
          <small>{instance ? "Named account" : base.name + " account"}</small>
          {account.auth === "logged_in" && account.account ? <small>Signed in as {account.account}</small> : null}
        </div>
        <TonePill tone={pill.tone} label={pill.label} />
        <span className="pw-grow" />
        <ToggleSwitch
          checked={!inUse.off.includes(account.id)}
          onChange={(checked) => void inUse.set(account.id, checked)}
          label={`Use ${account.name}`}
          disabled={inUse.blocked}
          className="setting-toggle-bare"
        />
        {instance ? (
          <>
            <NativeButton size="sm" aria-label={`Edit ${account.name}`} onClick={onEdit}>{instance.server_url ? "Change endpoint" : "Edit account"}</NativeButton>
            <NativeButton size="sm" variant="ghost" className="set-remove" aria-label={`Remove ${account.name}`} disabled={running !== undefined} title={runningReason ?? undefined} onClick={() => setConfirming(true)}>Remove…</NativeButton>
          </>
        ) : null}
      </div>
      <Facts items={[
        ["Masked alias", account.account ?? "—"],
        ["Backend", backendOf(account, instance)],
        ["Endpoint", endpoint],
        ["Organization / project", orgProject],
        ["Credential", credential],
        ...(bindingFact ? [["Binding", bindingFact] as const] : []),
        ["Default model", summary ? `${summary.main} · ${summary.small}` : "—"],
        ...(instance ? [["Program", instance.program ? shortenHome(instance.program) : "Default",] as const] : []),
      ]} />
      {runningReason ? <p className="pw-muted">{runningReason}</p> : null}
      {instance ? (
        <div className="pw-row-actions">
          <NativeButton size="sm" busy={testing} disabled={testing || bindingLoading} onClick={() => void runTest()}>Test connection</NativeButton>
          {testError ? (
            <span className="pw-error" role="alert">
              {testError.message}
              {testError.code === "endpoint_binding_required" && savedAliases.length > 0 ? (
                <> <NativeButton size="sm" busy={rebinding} onClick={() => void runRebind()}>Rebind saved credentials</NativeButton></>
              ) : null}
            </span>
          ) : testResult ? (
            <span className="pw-muted" role="status">
              {testResult.ok ? "Passed" : "Failed"} · {testResult.stage} · {formatProbeTime(testResult.checked_at)} · {testResult.message} No prompt or paid model traffic was sent.
            </span>
          ) : (
            <span className="pw-muted">Sends one empty GET and the shared readiness probe; no credential, prompt or paid model traffic.</span>
          )}
        </div>
      ) : null}
      {instance ? (
        <EndpointBinding
          account={account}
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

function SignInSection({ engine, onRecheck, focusToken, focusRef, onAddProvider }: {
  engine: EngineStatus;
  onRecheck(): void;
  focusToken: number;
  focusRef: RefObject<HTMLDivElement | null>;
  onAddProvider(): void;
}) {
  const family = familyOf(engine);
  useEffect(() => {
    if (focusToken <= 0) return;
    const root = focusRef.current;
    if (!root) return;
    root.scrollIntoView?.({ block: "nearest" });
    root.querySelector<HTMLElement>("button, input, select, a[href], [tabindex]")?.focus();
  }, [focusToken, focusRef]);
  return (
    <div ref={focusRef} id="pw-sign-in" className="pw-signin" data-pw-signin>
      <h3 className="pw-h">Sign in and connection</h3>
      {family === "claude" ? <ClaudePathBanner /> : null}
      {engine.sign_in_command ? (
        <div className="pw-row-actions">
          <CopyCommand command={engine.sign_in_command} label="Copy sign-in command" />
          <span className="pw-muted">Orbyn shows the provider’s own sign-in command and never runs it.</span>
        </div>
      ) : null}
      {family === "claude" ? (
        <>
          <ClaudeSignInPanel engineId={engine.id} signedIn={engine.auth === "logged_in"} onChanged={onRecheck} />
          <ClaudePathSettings />
          <ClaudeRouterTokenRow engineId={engine.id} />
        </>
      ) : family === "codex" ? (
        <>
          <CodexCard engine={engine} onChanged={onRecheck} />
          <Callout
            title="Not the same as the direct API or a custom provider"
            actions={<NativeButton size="sm" onClick={onAddProvider}>Add custom provider</NativeButton>}
          >
            <p>
              Signing in with a ChatGPT account, sending an API key and configuring a custom provider are separate choices.
              A custom provider is a separate OpenAI-compatible endpoint, not an account login; its backend and accounting stay its own.
            </p>
          </Callout>
        </>
      ) : family === "antigravity" ? (
        <AntigravityCard instanceId={engine.instance_of ? engine.id : undefined} onRefresh={onRecheck} />
      ) : family === "opencode" ? (
        <Callout title="OpenCode keeps its own sessions">
          <p>
            A native OpenCode login is held by OpenCode; Orbyn stores no credential for it. Compatible-endpoint accounts keep
            their own secret keys in the account editor and never share them with another account. Changing an endpoint asks
            for explicit binding before a stored key can be used there.
          </p>
        </Callout>
      ) : family === "deepseek" ? (
        <Callout title="DeepSeek Harness signs in through its own runtime">
          <p>
            Orbyn runs the bundled runtime with an Orbyn-owned ACP profile and stores no DeepSeek credential in public settings.
            An external dsh on PATH, a saved path override or another app installation is ignored and never invoked.
          </p>
        </Callout>
      ) : (
        <Callout title="Sign-in stays with the provider">
          <p>
            Orbyn shows {engine.name}’s sign-in state and never stores its credential or runs its sign-in command unless you copy it.
            A named account can add its own endpoint and secret keys.
          </p>
        </Callout>
      )}
    </div>
  );
}

export function ConnectionsArea(props: ConnectionsAreaProps) {
  const {
    engine, engines, instances, store, limited, offline, focusSignInToken, onRecheck, onEditInstance, onAddAccount,
    onAddProvider, onOpenShared, onOpenStates,
  } = props;
  const family = familyOf(engine);
  const signInRef = useRef<HTMLDivElement | null>(null);
  const [localFocus, setLocalFocus] = useState(0);
  const inUse = useProvidersInUse();
  const instanceEngines = engines.filter((entry) => entry.instance_of === family);
  const showBase = instanceEngines.length === 0 || (engine.account !== null && engine.account !== undefined && !instanceEngines.some((entry) => entry.account === engine.account));
  const accountEngines = [...(showBase ? [engine] : []), ...instanceEngines];
  const methods = limited ? [] : addMethods(family);
  const focusSignIn = () => setLocalFocus((value) => value + 1);
  return (
    <div className="pw-connections">
      <SummaryStrip>
        <span>Account <b>{engine.account ?? (engine.auth === "logged_in" ? "Signed in" : engine.auth === "logged_out" ? "Sign in required" : "Unknown")}</b></span>
        <span>Backend <b>{backendOf(engine)}</b></span>
        <span>Endpoint <b>{engine.endpoint_origin ? shortenHome(engine.endpoint_origin) : "Provider default"}</b></span>
        <span>Accounts <b>{accountEngines.length}</b></span>
      </SummaryStrip>
      {offline ? <p className="pw-muted">Offline · account details are from the last known state.</p> : null}
      {inUse.error ? <p className="pw-error" role="alert">{inUse.error}</p> : null}
      {limited ? (
        <Callout title="This adapter declares no login">
          <p>
            This adapter reports no authentication state and no native login, so Orbyn shows no Sign in action and no native-login
            methods. Named accounts added for it stay listed here with their endpoint and credential; Locate executable and Recheck
            remain in the Runtime area because the adapter is external.
          </p>
        </Callout>
      ) : null}
      {!limited && (instances.length > 0 || family === "opencode") ? (
        <Callout title="Accounts are separate choices">
          <p>
            The same model ID on two accounts can expose different variants, controls and prices. Orbyn keys capabilities by
            account, backend, endpoint, model and configuration generation; switching accounts never copies a default, variant or price.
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
            base={engine}
            instance={instance}
            store={store}
            onEdit={() => onEditInstance(account.id)}
            inUse={inUse}
          />
        );
      })}
      {limited ? null : (
        <>
          <SignInSection
            engine={engine}
            onRecheck={onRecheck}
            focusToken={focusSignInToken + localFocus}
            focusRef={signInRef}
            onAddProvider={onAddProvider}
          />
          {family === "deepseek" ? (
            <p className="pw-muted">Dynamic DSH_PERMISSION_MODE per run · zero keys stored in Orbyn.</p>
          ) : (
            <KeyStorageRow engineId={engine.id} />
          )}
          {methods.length > 0 ? (
            <>
              <h3 className="pw-h">Add an account</h3>
              <p className="pw-muted">
                Choose how the account authenticates. Orbyn stores credentials in the approved secret store or uses the provider’s
                own login; public settings never contain the secret. A named account keeps its own endpoint, secret keys and project scope.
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
      <Callout
        title="Not the same as the direct API"
        actions={<>
          <NativeButton size="sm" onClick={onOpenShared}>Shared readiness record</NativeButton>
          <NativeButton size="sm" onClick={onOpenStates}>Readiness states</NativeButton>
        </>}
      >
        <p>
          An OpenCode session on a compatible endpoint is distinct from using that provider’s API directly, and a DeepSeek Harness
          session on a third-party model is distinct from the DeepSeek API. Each keeps its own backend, accounting and controls.
        </p>
      </Callout>
    </div>
  );
}
