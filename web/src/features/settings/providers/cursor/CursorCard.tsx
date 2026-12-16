import { ExternalLink, LogIn, LogOut, X } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../../api";
import type { CursorAuthStatus, EngineStatus } from "../../../../api/types";
import { toFailure } from "../../../../lib/useAsync";
import { useWorkspace } from "../../../../product/state/workspace";
import { NativeButton, NativeSelect, StatusPill, type NativeSelectOption, type StatusPillTone } from "../../../../ui/native";
import { SettingGroup, SettingRow } from "../../rows/SettingRow";
import type { InstanceStore } from "../ProviderInstances";
import "./cursorCard.css";

const DEFAULT_INSTANCE_VALUE = "__default__";
const POLL_INTERVAL_MS = 2000;

interface CursorAccountOption {
  value: string;
  instanceId?: string;
  label: string;
  description: string;
}

function statusPillFor(auth: CursorAuthStatus | null, loading: boolean): { tone: StatusPillTone; label: string } {
  if (loading && !auth) return { tone: "idle", label: "Checking" };
  if (!auth) return { tone: "idle", label: "Unavailable" };
  if (auth.source === "env" || auth.status === "api_key") return { tone: "done", label: "CURSOR_API_KEY" };
  if (auth.status === "logged_in") return { tone: "done", label: "Signed in" };
  if (auth.status === "pending") return { tone: "waiting", label: "Waiting for browser" };
  return { tone: "idle", label: "Signed out" };
}

function statusDescription(auth: CursorAuthStatus | null, loading: boolean): string {
  if (loading && !auth) return "Checking sign-in status…";
  if (!auth) return "Couldn’t read sign-in status.";
  if (auth.source === "env" || auth.status === "api_key") {
    return "CURSOR_API_KEY is active in the environment. Browser sign-in is bypassed while this variable is set.";
  }
  if (auth.status === "logged_in") {
    return auth.email ? `Signed in as ${auth.email} via browser.` : "Signed in via browser.";
  }
  if (auth.status === "pending") {
    return "Finish signing in with your browser. Orbyn checks automatically while this tab is visible.";
  }
  return "Not signed in. Sign in with your browser for this account.";
}

function formatExpiry(expiresAtMs?: number): string | undefined {
  if (typeof expiresAtMs !== "number" || !Number.isFinite(expiresAtMs) || expiresAtMs <= 0) return undefined;
  const date = new Date(expiresAtMs);
  if (Number.isNaN(date.getTime())) return undefined;
  return `Session refreshes before ${date.toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" })}.`;
}

/** Per-instance Option B browser sign-in card for Grok Build (Cursor). */
export function CursorCard({ engine, store }: { engine: EngineStatus; store: InstanceStore }) {
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const allEngines = useWorkspace((state) => state.engines.data);

  const accounts = useMemo<CursorAccountOption[]>(() => {
    const options: CursorAccountOption[] = [
      { value: DEFAULT_INSTANCE_VALUE, instanceId: undefined, label: "Default account", description: "cursor" },
    ];
    const seen = new Set<string>(["cursor"]);
    for (const entry of store.instances) {
      if (entry.driver !== "cursor" || seen.has(entry.id)) continue;
      seen.add(entry.id);
      options.push({
        value: entry.id,
        instanceId: entry.id,
        label: entry.name?.trim() || entry.id,
        description: entry.id,
      });
    }
    for (const entry of allEngines ?? []) {
      if (entry.instance_of !== "cursor" || seen.has(entry.id)) continue;
      seen.add(entry.id);
      options.push({
        value: entry.id,
        instanceId: entry.id,
        label: entry.name || entry.id,
        description: entry.id,
      });
    }
    if (engine.instance_of === "cursor" && !seen.has(engine.id)) {
      options.push({
        value: engine.id,
        instanceId: engine.id,
        label: engine.name || engine.id,
        description: engine.id,
      });
    }
    return options;
  }, [allEngines, engine.id, engine.instance_of, engine.name, store.instances]);

  const initialValue = engine.instance_of === "cursor" ? engine.id : DEFAULT_INSTANCE_VALUE;
  const [selectedValue, setSelectedValue] = useState<string>(initialValue);
  useEffect(() => {
    setSelectedValue(engine.instance_of === "cursor" ? engine.id : DEFAULT_INSTANCE_VALUE);
  }, [engine.id, engine.instance_of]);

  const selectedAccount = accounts.find((opt) => opt.value === selectedValue) ?? accounts[0];
  const selectedInstanceId = selectedAccount?.instanceId;

  const [auth, setAuth] = useState<CursorAuthStatus | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState<"login" | "logout" | "cancel" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const mounted = useRef(true);
  const activeInstanceRef = useRef<string | undefined>(selectedInstanceId);
  activeInstanceRef.current = selectedInstanceId;

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const loadStatus = useCallback(
    async (signal?: AbortSignal) => {
      const targetInstanceId = selectedInstanceId;
      try {
        const next = await api.getCursorAuthStatus(targetInstanceId, signal);
        if (!mounted.current || signal?.aborted || activeInstanceRef.current !== targetInstanceId) return null;
        setAuth(next);
        setError(null);
        return next;
      } catch (reason) {
        if (!mounted.current || signal?.aborted || activeInstanceRef.current !== targetInstanceId) return null;
        setError(toFailure(reason).message);
        return null;
      } finally {
        if (mounted.current && !signal?.aborted && activeInstanceRef.current === targetInstanceId) setLoading(false);
      }
    },
    [selectedInstanceId],
  );

  useEffect(() => {
    const controller = new AbortController();
    setAuth(null);
    setLoading(true);
    setBusy(null);
    setError(null);
    setNotice(null);
    void loadStatus(controller.signal);
    return () => controller.abort();
  }, [loadStatus]);

  const isPending = auth?.status === "pending";

  // Poll only while a browser sign-in is pending, gated on !document.hidden, and cleaned up on unmount or instance switch.
  useEffect(() => {
    if (!isPending) return;
    const targetInstanceId = selectedInstanceId;
    let active = true;
    let inFlight = false;
    let pollController: AbortController | null = null;
    const pollOnce = async () => {
      if (!active || document.hidden || inFlight) return;
      inFlight = true;
      const controller = new AbortController();
      pollController = controller;
      try {
        const next = await api.getCursorAuthStatus(targetInstanceId, controller.signal);
        if (!active || controller.signal.aborted || !mounted.current || activeInstanceRef.current !== targetInstanceId) return;
        setAuth(next);
        setError(null);
        if (next.status === "logged_in") {
          setNotice(next.email ? `Signed in as ${next.email}.` : "Signed in.");
          void refreshEngines();
        }
      } catch (reason) {
        if (!active || controller.signal.aborted || !mounted.current || activeInstanceRef.current !== targetInstanceId) return;
        setError(toFailure(reason).message);
      } finally {
        if (pollController === controller) pollController = null;
        inFlight = false;
      }
    };
    const interval = window.setInterval(() => {
      void pollOnce();
    }, POLL_INTERVAL_MS);
    const onVisibility = () => {
      if (!document.hidden) void pollOnce();
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      active = false;
      pollController?.abort();
      pollController = null;
      window.clearInterval(interval);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [isPending, refreshEngines, selectedInstanceId]);

  const handleSignIn = async () => {
    const targetInstanceId = selectedInstanceId;
    setBusy("login");
    setError(null);
    setNotice(null);
    try {
      const started = await api.startCursorBrowserLogin({
        instance_id: targetInstanceId,
        open_browser: true,
      });
      if (!mounted.current || activeInstanceRef.current !== targetInstanceId) return;
      if (started.status === "logged_in") {
        setAuth({
          status: "logged_in",
          source: "browser",
          instance_id: started.instance_id ?? targetInstanceId,
          email: started.email,
        });
        setNotice(started.email ? `Signed in as ${started.email}.` : "Signed in.");
        void refreshEngines();
      } else {
        setAuth({
          status: "pending",
          source: "browser",
          instance_id: started.instance_id ?? targetInstanceId,
          login_url: started.login_url,
        });
      }
    } catch (reason) {
      if (mounted.current && activeInstanceRef.current === targetInstanceId) setError(toFailure(reason).message);
    } finally {
      if (mounted.current && activeInstanceRef.current === targetInstanceId) setBusy(null);
    }
  };

  const handleCancel = async () => {
    const targetInstanceId = selectedInstanceId;
    setBusy("cancel");
    setError(null);
    try {
      await api.cancelCursorAuth(targetInstanceId);
      if (!mounted.current || activeInstanceRef.current !== targetInstanceId) return;
      setNotice("Browser sign-in cancelled.");
      await loadStatus();
    } catch (reason) {
      if (mounted.current && activeInstanceRef.current === targetInstanceId) setError(toFailure(reason).message);
    } finally {
      if (mounted.current && activeInstanceRef.current === targetInstanceId) setBusy(null);
    }
  };

  const handleSignOut = async () => {
    const targetInstanceId = selectedInstanceId;
    setBusy("logout");
    setError(null);
    setNotice(null);
    try {
      const result = await api.logoutCursorAuth(targetInstanceId);
      if (!mounted.current || activeInstanceRef.current !== targetInstanceId) return;
      setAuth({
        status: "logged_out",
        source: "none",
        instance_id: result.instance_id ?? targetInstanceId,
      });
      if (result.stopped > 0) {
        const threadWord = result.stopped === 1 ? "running thread" : "running threads";
        setNotice(`Signed out. Stopped ${result.stopped} ${threadWord} for this account.`);
      } else {
        setNotice("Signed out.");
      }
      void refreshEngines();
    } catch (reason) {
      if (mounted.current && activeInstanceRef.current === targetInstanceId) setError(toFailure(reason).message);
    } finally {
      if (mounted.current && activeInstanceRef.current === targetInstanceId) setBusy(null);
    }
  };

  const pill = statusPillFor(auth, loading);
  const envActive = auth?.source === "env" || auth?.status === "api_key";
  const loggedInBrowser = auth?.status === "logged_in" && !envActive;
  const selectOptions: NativeSelectOption[] = accounts.map((opt) => ({
    value: opt.value,
    label: opt.label,
    description: opt.description,
  }));
  const expiryNote = loggedInBrowser ? formatExpiry(auth?.api_key_expires_at_ms) : undefined;

  return (
    <SettingGroup
      title="Browser sign-in"
      description="Each Grok Build (Cursor) account keeps its own browser session inside Orbyn."
    >
      {accounts.length > 1 ? (
        <SettingRow
          title="Account"
          description="Choose which Grok Build (Cursor) instance to sign in or sign out."
        >
          <NativeSelect
            aria-label="Grok Build (Cursor) account"
            className="cursor-auth-select"
            options={selectOptions}
            value={selectedValue}
            disabled={busy !== null}
            onChange={(next) => setSelectedValue(next)}
          />
        </SettingRow>
      ) : null}

      <SettingRow
        title={accounts.length > 1 ? (selectedAccount?.label ?? "Default account") : "Account status"}
        tag={<StatusPill tone={pill.tone} label={pill.label} />}
        description={
          <>
            <span>{statusDescription(auth, loading)}</span>
            {isPending && auth?.login_url ? (
              <span className="cursor-auth-link-row">
                <a
                  className="cursor-auth-link"
                  href={auth.login_url}
                  target="_blank"
                  rel="noopener noreferrer"
                >
                  Open sign-in link
                  <ExternalLink size={12} strokeWidth={1.6} aria-hidden />
                </a>
                <span className="cursor-auth-url">{auth.login_url}</span>
              </span>
            ) : null}
          </>
        }
        note={notice ?? expiryNote}
        error={error ?? undefined}
      >
        <div className="cursor-auth-actions">
          {isPending ? (
            <NativeButton
              size="sm"
              variant="ghost"
              icon={<X size={13} strokeWidth={1.6} aria-hidden />}
              busy={busy === "cancel"}
              disabled={busy !== null && busy !== "cancel"}
              onClick={() => void handleCancel()}
            >
              Cancel
            </NativeButton>
          ) : loggedInBrowser ? (
            <NativeButton
              size="sm"
              variant="ghost"
              icon={<LogOut size={13} strokeWidth={1.6} aria-hidden />}
              busy={busy === "logout"}
              disabled={busy !== null && busy !== "logout"}
              onClick={() => void handleSignOut()}
            >
              Sign out
            </NativeButton>
          ) : !envActive ? (
            <NativeButton
              size="sm"
              variant="primary"
              icon={<LogIn size={13} strokeWidth={1.6} aria-hidden />}
              busy={busy === "login"}
              disabled={loading || (busy !== null && busy !== "login")}
              onClick={() => void handleSignIn()}
            >
              Sign in with browser
            </NativeButton>
          ) : null}
        </div>
      </SettingRow>

      <SettingRow
        title="Environment override"
        tag={envActive ? <StatusPill tone="done" label="Active" /> : <StatusPill tone="idle" label="Not set" />}
        description={
          envActive ? (
            <span>
              Using <code className="cursor-auth-code">CURSOR_API_KEY</code> from the environment. Unset it to use browser sign-in.
            </span>
          ) : (
            <span>
              Optional: set <code className="cursor-auth-code">CURSOR_API_KEY</code> in your environment to bypass browser sign-in.
            </span>
          )
        }
      />
    </SettingGroup>
  );
}
