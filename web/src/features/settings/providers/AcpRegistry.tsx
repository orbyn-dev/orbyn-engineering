import { AlertTriangle, CloudOff, Copy, ExternalLink, KeyRound, LogOut, RefreshCw, Search } from "lucide-react";
import { Fragment, useCallback, useEffect, useId, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import {
  acpAgentAuthLogin,
  acpAgentAuthLogout,
  acpAgentAuthStatus,
  addRegistryEntry,
  listRegistry,
  removeRegistryEntry,
  updateRegistryEntry,
  type AcpAgentAuthStatus,
  type AcpAuthMethod,
} from "../api";
import type { AcpRegistryEntry } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { ConfirmDialog } from "../../../ui/Dialog";
import { Empty, Loading } from "../../../product/ui/states";
import { NativeButton, StatusPill } from "../../../ui/native";
import { useEngineUpdates } from "./engineUpdates";
import { BackBar, formatRegistryClock, staleRegistryAlert, staleRegistryCaption, useRegistryRetryFocus } from "./ProviderViews";
import "../engineHost/engineHost.css";
import "./providersUnified.css";

/** How an entry installs, as the row says it: what runs, and when anything is downloaded. */
const HOW: Record<string, { pill: string; line: string }> = {
  binary: { pill: "Binary", line: "Checksummed binary" },
  npx: { pill: "npx", line: "Runs with npx · downloads when you start it" },
  uvx: { pill: "uvx", line: "Runs with uvx · downloads when you start it" },
};

/** Parse leading numeric semver segments (`v0.9.2` -> `[0, 9, 2]`), or null if unparseable. */
function parseVersionParts(raw: string | null | undefined): number[] | null {
  if (!raw) return null;
  const cleaned = raw.trim().replace(/^[vV]/, "").split("-")[0] ?? "";
  if (!cleaned) return null;
  const parts = cleaned.split(".");
  const nums: number[] = [];
  for (const part of parts) {
    if (!/^\d+$/.test(part)) return null;
    nums.push(Number(part));
  }
  return nums.length > 0 ? nums : null;
}

/** True when the registry advertises a strictly newer numeric version than the installed engine. */
function hasNewerVersion(installed: string | null | undefined, registry: string | null | undefined): boolean {
  const cur = parseVersionParts(installed);
  const next = parseVersionParts(registry);
  if (!cur || !next) return false;
  const len = Math.max(cur.length, next.length);
  for (let i = 0; i < len; i += 1) {
    const a = cur[i] ?? 0;
    const b = next[i] ?? 0;
    if (b > a) return true;
    if (b < a) return false;
  }
  return false;
}

function safeAuthUrl(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  return /^https?:\/\//i.test(trimmed) ? trimmed : null;
}

function formatResolvedCommand(command: string | undefined, args: string[] | undefined): string | null {
  const parts = [command, ...(args ?? [])].filter((part): part is string => Boolean(part?.trim()));
  return parts.length > 0 ? parts.join(" ") : null;
}

/** The service names the reason in its own words; a refused removal is said in the dialog's. */
function removalFailure(name: string, failure: unknown) {
  const reason = toFailure(failure);
  return reason.code === "engine_busy" ? new ApiFailure(reason.code, `A thread is running on ${name}. Stop it, then remove it.`, reason.status) : reason;
}

/** Collapsible sign-in and credential panel for an installed ACP Registry agent. */
function AcpAgentAuthPanel({ entry, onAuthChanged }: { entry: AcpRegistryEntry; onAuthChanged(): void }) {
  const pushToast = useUi((state) => state.pushToast);
  const [status, setStatus] = useState<AcpAgentAuthStatus | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [secretInputs, setSecretInputs] = useState<Record<string, string>>({});
  const [authUrl, setAuthUrl] = useState<string | null>(null);
  const [terminalCommands, setTerminalCommands] = useState<Record<string, string>>({});

  const loadStatus = useCallback(async (signal?: AbortSignal) => {
    setLoading(true);
    setError(null);
    try {
      const next = await acpAgentAuthStatus(entry.id, signal);
      if (signal?.aborted) return;
      setStatus(next);
      setLoading(false);
    } catch (failure: unknown) {
      if (signal?.aborted) return;
      setError(toFailure(failure).message);
      setLoading(false);
    }
  }, [entry.id]);

  useEffect(() => {
    const controller = new AbortController();
    void loadStatus(controller.signal);
    return () => controller.abort();
  }, [loadStatus]);

  const handleSaveEnv = async (method: AcpAuthMethod) => {
    const vars: Record<string, string> = {};
    for (const v of method.vars ?? []) {
      const value = secretInputs[v.name] ?? "";
      if (value) vars[v.name] = value;
    }
    if (Object.keys(vars).length === 0) return;
    // Clear secret values from component state immediately so they are never retained or echoed.
    setSecretInputs({});
    setBusyAction(`env:${method.id}`);
    setError(null);
    try {
      const result = await acpAgentAuthLogin(entry.id, { type: "env_var", method_id: method.id, vars });
      if (result.saved_secret_keys) {
        setStatus((prev) => (prev ? { ...prev, saved_secret_keys: result.saved_secret_keys ?? prev.saved_secret_keys } : prev));
      }
      await loadStatus();
      onAuthChanged();
      pushToast(`${entry.name} credentials saved`);
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setBusyAction(null);
    }
  };

  const handleAgentSignIn = async (method: AcpAuthMethod) => {
    setBusyAction(`agent:${method.id}`);
    setError(null);
    setAuthUrl(null);
    try {
      const result = await acpAgentAuthLogin(entry.id, { type: "agent", method_id: method.id });
      const url = safeAuthUrl(result.auth_url);
      if (url) {
        setAuthUrl(url);
        try { window.open?.(url, "_blank", "noopener,noreferrer"); } catch { /* ignore popup restrictions */ }
      }
      await loadStatus();
      onAuthChanged();
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setBusyAction(null);
    }
  };

  const handleTerminalCommand = async (method: AcpAuthMethod) => {
    setBusyAction(`terminal:${method.id}`);
    setError(null);
    try {
      const result = await acpAgentAuthLogin(entry.id, { type: "terminal", method_id: method.id });
      const cmd = formatResolvedCommand(result.command, result.args);
      if (cmd) {
        setTerminalCommands((prev) => ({ ...prev, [method.id]: cmd }));
      } else {
        setError(result.message ?? "No terminal command was returned.");
      }
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setBusyAction(null);
    }
  };

  const handleLogout = async () => {
    setBusyAction("logout");
    setError(null);
    try {
      await acpAgentAuthLogout(entry.id);
      setAuthUrl(null);
      setSecretInputs({});
      setTerminalCommands({});
      await loadStatus();
      onAuthChanged();
      pushToast(`${entry.name} signed out`);
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setBusyAction(null);
    }
  };

  const copyCommand = (command: string) => {
    void navigator.clipboard?.writeText(command).then(() => pushToast("Command copied"));
  };

  const canLogout = Boolean(status && (status.can_logout || status.saved_secret_keys.length > 0));

  return (
    <div role="row" className="acp-auth-row">
      <div role="cell" className="acp-auth-panel" aria-label={`Sign in for ${entry.name}`}>
        <div className="acp-auth-head">
          <span className="acp-auth-title">Sign in · {entry.name}</span>
          {canLogout ? (
            <NativeButton
              size="sm"
              variant="ghost"
              icon={<LogOut size={13} strokeWidth={1.5} aria-hidden />}
              busy={busyAction === "logout"}
              disabled={busyAction !== null}
              aria-label={`Sign out of ${entry.name}`}
              onClick={() => void handleLogout()}
            >
              Sign out
            </NativeButton>
          ) : null}
        </div>
        {loading && !status ? (
          <p className="acp-auth-hint">Checking sign-in options…</p>
        ) : !status ? (
          <div className="acp-auth-actions">
            <p className="acp-auth-error" role="alert">{error ?? "Couldn't load sign-in options."}</p>
            <NativeButton size="sm" onClick={() => void loadStatus()}>Retry</NativeButton>
          </div>
        ) : (
          <>
            {status.saved_secret_keys.length > 0 ? (
              <div className="acp-auth-chips" role="list" aria-label="Saved secret keys">
                {status.saved_secret_keys.map((key) => (
                  <span key={key} className="acp-auth-chip" role="listitem">
                    <KeyRound size={12} aria-hidden />
                    <code>{key}</code>
                  </span>
                ))}
              </div>
            ) : null}
            {status.methods.length === 0 ? (
              <p className="acp-auth-hint">This agent does not advertise interactive sign-in methods.</p>
            ) : (
              status.methods.map((method) => {
                if (method.kind === "env_var") {
                  const vars = method.vars ?? [];
                  const hasInput = vars.some((v) => Boolean(secretInputs[v.name]));
                  const saving = busyAction === `env:${method.id}`;
                  return (
                    <div key={method.id} className="acp-auth-method">
                      <span className="acp-auth-title">{method.name}</span>
                      {method.description ? <p className="acp-auth-hint">{method.description}</p> : null}
                      <div className="acp-auth-fields">
                        {vars.map((v) => (
                          <label key={v.name} className="acp-auth-field">
                            <span>{v.label || v.name}</span>
                            <input
                              type="password"
                              autoComplete="new-password"
                              aria-label={v.label || v.name}
                              placeholder={v.name}
                              value={secretInputs[v.name] ?? ""}
                              disabled={busyAction !== null}
                              onChange={(event) => {
                                const nextVal = event.target.value;
                                setSecretInputs((prev) => ({ ...prev, [v.name]: nextVal }));
                                setError(null);
                              }}
                            />
                          </label>
                        ))}
                      </div>
                      <div className="acp-auth-actions">
                        <NativeButton
                          size="sm"
                          busy={saving}
                          disabled={busyAction !== null || !hasInput}
                          onClick={() => void handleSaveEnv(method)}
                        >
                          {saving ? "Saving…" : "Save"}
                        </NativeButton>
                      </div>
                    </div>
                  );
                }
                if (method.kind === "agent") {
                  const signingIn = busyAction === `agent:${method.id}`;
                  return (
                    <div key={method.id} className="acp-auth-method">
                      <span className="acp-auth-title">{method.name}</span>
                      {method.description ? <p className="acp-auth-hint">{method.description}</p> : null}
                      <div className="acp-auth-actions">
                        <NativeButton
                          size="sm"
                          icon={<ExternalLink size={13} strokeWidth={1.5} aria-hidden />}
                          busy={signingIn}
                          disabled={busyAction !== null}
                          onClick={() => void handleAgentSignIn(method)}
                        >
                          {signingIn ? "Starting sign-in…" : "Sign in with browser"}
                        </NativeButton>
                      </div>
                      {authUrl ? (
                        <a className="acp-auth-link" href={authUrl} target="_blank" rel="noopener noreferrer">
                          {authUrl}
                        </a>
                      ) : null}
                    </div>
                  );
                }
                if (method.kind === "terminal") {
                  const cmd = terminalCommands[method.id];
                  const loadingCmd = busyAction === `terminal:${method.id}`;
                  return (
                    <div key={method.id} className="acp-auth-method">
                      <span className="acp-auth-title">{method.name}</span>
                      {method.description ? <p className="acp-auth-hint">{method.description}</p> : null}
                      {cmd ? (
                        <div className="acp-auth-cmd">
                          <code>{cmd}</code>
                          <NativeButton
                            size="sm"
                            variant="ghost"
                            icon={<Copy size={12} strokeWidth={1.5} aria-hidden />}
                            aria-label={`Copy ${cmd}`}
                            onClick={() => copyCommand(cmd)}
                          >
                            Copy
                          </NativeButton>
                        </div>
                      ) : (
                        <div className="acp-auth-actions">
                          <NativeButton
                            size="sm"
                            busy={loadingCmd}
                            disabled={busyAction !== null}
                            onClick={() => void handleTerminalCommand(method)}
                          >
                            {loadingCmd ? "Preparing command…" : "Show terminal command"}
                          </NativeButton>
                        </div>
                      )}
                    </div>
                  );
                }
                return null;
              })
            )}
            {error ? <p className="acp-auth-error" role="alert">{error}</p> : null}
          </>
        )}
      </div>
    </div>
  );
}

/** Agents that speak ACP: what each installs with, its state, Update, Sign in, and Install or Remove. */
export function AcpRegistryView({ onBack, backLabel }: { onBack(): void; backLabel?: string }) {
  const [text, setText] = useState("");
  const [removing, setRemoving] = useState<AcpRegistryEntry | null>(null);
  const [openAuthId, setOpenAuthId] = useState<string | null>(null);
  const [updatingIds, setUpdatingIds] = useState<ReadonlySet<string>>(() => new Set());
  const updatingRef = useRef(new Set<string>());
  const [updateErrors, setUpdateErrors] = useState<Record<string, string>>({});
  const offline = useConnection((state) => state.offline);
  const engines = useWorkspace((state) => state.engines.data);
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const pushToast = useUi((state) => state.pushToast);
  const running = useEngineUpdates((state) => state.running);
  const [installingIds, setInstallingIds] = useState<ReadonlySet<string>>(() => new Set());
  const installingRef = useRef(new Set<string>());
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const staleNoteId = useId();
  const reloadingRef = useRef(false);
  const loadedAt = useRef<number | null>(null);
  const found = useAsync("acp-registry", async (signal) => {
    const entries = await listRegistry("", signal);
    loadedAt.current = Date.now();
    return entries;
  }, { keep: true });
  const { reload: reloadFound, refreshing: foundRefreshing } = found;
  const triggerReload = useCallback(() => {
    if (reloadingRef.current || foundRefreshing) return;
    reloadingRef.current = true;
    void reloadFound().finally(() => { reloadingRef.current = false; });
  }, [reloadFound, foundRefreshing]);
  const isRegistryError = !offline && found.status === "error";
  const hasStaleRegistry = isRegistryError && found.data !== null;
  const { refreshProps, retryProps } = useRegistryRetryFocus({
    isError: isRegistryError, busy: found.refreshing, error: found.error, onRetry: triggerReload, onRefresh: triggerReload,
  });
  const needle = text.trim().toLowerCase();
  const rows = (found.data ?? []).filter((entry) => `${entry.name} ${entry.description}`.toLowerCase().includes(needle));
  const install = async (entry: AcpRegistryEntry) => {
    if (offline || useConnection.getState().offline || installingRef.current.has(entry.id)) return;
    installingRef.current.add(entry.id);
    setInstallingIds(new Set(installingRef.current));
    try {
      await addRegistryEntry(entry.id, entry.installable[0]);
      await refreshEngines();
      if (!mounted.current) return;
      found.reload();
      pushToast(`${entry.name} installed`);
    } catch (failure) {
      if (!mounted.current) return;
      pushToast(`Couldn't install ${entry.name}. ${toFailure(failure).message}`);
    } finally {
      installingRef.current.delete(entry.id);
      if (mounted.current) setInstallingIds(new Set(installingRef.current));
    }
  };
  const update = async (entry: AcpRegistryEntry) => {
    if (
      offline
      || useConnection.getState().offline
      || updatingRef.current.has(entry.id)
      || (entry.engine !== null && entry.engine in useEngineUpdates.getState().running)
    ) {
      return;
    }
    updatingRef.current.add(entry.id);
    setUpdatingIds(new Set(updatingRef.current));
    setUpdateErrors((prev) => {
      if (!(entry.id in prev)) return prev;
      const next = { ...prev };
      delete next[entry.id];
      return next;
    });
    try {
      await updateRegistryEntry(entry.id);
      await refreshEngines();
      if (!mounted.current) return;
      found.reload();
      pushToast(`${entry.name} updated`);
    } catch (failure) {
      if (!mounted.current) return;
      const message = `Couldn't update ${entry.name}. ${toFailure(failure).message}`;
      setUpdateErrors((prev) => ({ ...prev, [entry.id]: message }));
      pushToast(message);
    } finally {
      updatingRef.current.delete(entry.id);
      if (mounted.current) setUpdatingIds(new Set(updatingRef.current));
    }
  };
  const removingBusy = removing !== null && (
    updatingIds.has(removing.id)
    || installingIds.has(removing.id)
    || (removing.engine !== null && removing.engine in running)
  );
  return (
    <>
      <BackBar title="ACP registry" backLabel={backLabel} onBack={onBack}>
        <NativeButton size="sm" icon={<RefreshCw size={13} strokeWidth={1.5} aria-hidden />} busy={found.refreshing} {...refreshProps}>Refresh</NativeButton>
      </BackBar>
      <label className="set-find">
        <Search size={13} aria-hidden />
        <input aria-label="Search the registry" placeholder="Search the registry" value={text} onChange={(event) => setText(event.target.value)} />
      </label>
      {offline ? (
        <p className="banner" role="status"><CloudOff size={14} aria-hidden />You're offline.{loadedAt.current !== null ? ` Showing the list from ${formatRegistryClock(loadedAt.current)}.` : ""}</p>
      ) : null}
      {isRegistryError ? (
        <p className="banner banner-err" role="alert">
          <AlertTriangle size={14} aria-hidden />
          {hasStaleRegistry
            ? staleRegistryAlert("Couldn't refresh the registry.", found.error?.message, loadedAt.current)
            : "Couldn't load the registry. The server answered with an error."}
          <NativeButton size="sm" className="set-back-end" icon={<RefreshCw size={13} strokeWidth={1.5} aria-hidden />} busy={found.refreshing} {...retryProps}>Retry</NativeButton>
        </p>
      ) : null}
      {found.status === "loading" ? <Loading label="Loading the registry" rows={4} /> : found.status === "error" && found.data === null ? null : rows.length === 0 ? (
        needle ? (
          <Empty title={`No agent matches “${text.trim()}”`}>
            <p>Check the spelling or clear the search.</p>
            {hasStaleRegistry ? <p className="t3">{staleRegistryCaption(loadedAt.current)}</p> : null}
          </Empty>
        ) : (
          <Empty title="The registry is empty">
            {hasStaleRegistry ? <p className="t3">{staleRegistryCaption(loadedAt.current, true)}</p> : null}
          </Empty>
        )
      ) : (
        <>
          {hasStaleRegistry ? <p id={staleNoteId} className="t3 eh-caption">{staleRegistryCaption(loadedAt.current)}</p> : null}
          <div className="set-tbl eh-table" role="table" aria-label="ACP registry" aria-describedby={hasStaleRegistry ? staleNoteId : undefined}>
          {rows.map((entry) => {
            const how = HOW[entry.installable[0] ?? ""];
            const version = entry.engine ? engines?.find((engine) => engine.id === entry.engine)?.version : null;
            const busy = installingIds.has(entry.id) || (entry.engine !== null && entry.engine in running);
            const updating = updatingIds.has(entry.id);
            const canUpdate = entry.engine !== null && hasNewerVersion(version, entry.version);
            const authOpen = entry.engine !== null && openAuthId === entry.id;
            const updateError = updateErrors[entry.id];
            return (
              <Fragment key={entry.id}>
                <div role="row" className="set-tr">
                  <span role="cell"><span className="set-mark set-mark-logo" title={entry.name}><ProviderLogo provider={entry.engine ?? entry.id} size={16} decorative /></span></span>
                  <span role="cell">
                    <span className="name">{entry.name}</span><br />
                    <span className="sub">{entry.engine ? `Installed${version ? ` · ${version}` : ""}` : how ? how.line : entry.description}</span>
                  </span>
                  <span role="cell"><StatusPill tone={entry.engine ? "done" : "idle"} label={entry.engine ? "Installed" : how ? how.pill : "Not available"} /></span>
                  <span role="cell" className="row-actions">
                    {entry.engine ? (
                      <>
                        {canUpdate ? (
                          <NativeButton
                            size="sm"
                            aria-label={`Update ${entry.name}`}
                            busy={updating}
                            disabled={updating || busy || offline}
                            onClick={() => void update(entry)}
                          >
                            {updating ? "Updating…" : "Update"}
                          </NativeButton>
                        ) : null}
                        <NativeButton
                          size="sm"
                          variant="ghost"
                          aria-expanded={authOpen}
                          aria-label={authOpen ? `Hide sign in for ${entry.name}` : `Sign in for ${entry.name}`}
                          onClick={() => setOpenAuthId((prev) => (prev === entry.id ? null : entry.id))}
                        >
                          {authOpen ? "Hide sign in" : "Sign in"}
                        </NativeButton>
                        <NativeButton size="sm" variant="ghost" aria-label={`Remove ${entry.name}`} disabled={updating || busy} onClick={() => setRemoving(entry)}>Remove…</NativeButton>
                      </>
                    ) : entry.installable.length > 0 ? (
                      <NativeButton size="sm" aria-label={`Install ${entry.name}`} busy={busy} disabled={busy || offline} onClick={() => void install(entry)}>{busy ? "Installing…" : "Install"}</NativeButton>
                    ) : <span className="t3">Can't be installed here</span>}
                    {updateError ? <p className="acp-auth-error eh-row-error" role="alert">{updateError}</p> : null}
                  </span>
                </div>
                {authOpen ? <AcpAgentAuthPanel entry={entry} onAuthChanged={() => void refreshEngines()} /> : null}
              </Fragment>
            );
          })}
          </div>
        </>
      )}
      {removing ? (
        <ConfirmDialog title={`Remove ${removing.name}?`} confirmLabel="Remove" tone="danger" onClose={() => setRemoving(null)}
          confirmDisabled={removingBusy}
          onConfirm={async () => {
            if (
              updatingRef.current.has(removing.id)
              || installingRef.current.has(removing.id)
              || (removing.engine !== null && removing.engine in useEngineUpdates.getState().running)
            ) {
              throw new ApiFailure("engine_busy", `${removing.name} is updating. Wait for it to finish, then remove it.`, 409);
            }
            try { await removeRegistryEntry(removing.id); } catch (failure) { throw removalFailure(removing.name, failure); }
            if (openAuthId === removing.id) setOpenAuthId(null);
            setUpdateErrors((prev) => {
              if (!(removing.id in prev)) return prev;
              const next = { ...prev };
              delete next[removing.id];
              return next;
            });
            await refreshEngines();
            if (!mounted.current) return;
            found.reload();
            pushToast(`${removing.name} removed`);
          }}>
          <p>It leaves Orbyn’s list. Its sign-in and sessions stay with the engine.</p>
        </ConfirmDialog>
      ) : null}
    </>
  );
}
