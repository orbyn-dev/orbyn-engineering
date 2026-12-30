import { RefreshCw } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, type MouseEvent, type ReactNode, type Ref, type RefObject } from "react";
import type { EngineStatus } from "../../../api/types";
import type { AccountConnectState } from "../../../generated/AccountConnectState";
import type { AccountSyncView } from "../../../generated/AccountSyncView";
import type { AccountView } from "../../../generated/AccountView";
import { navigate, routeHref, type Route } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, LinkButton } from "../../../ui/controls";
import { StatusPill, type StatusPillTone } from "../../../ui/native";
import { syncLine, useAccount } from "../../account";
import { useEngineHosts, type HostRow } from "../../enginehost";
import { TRACKER_NAMES, useTrackers } from "../../issues";
import { isFocusRestorable } from "../ui/useListRemovalFocus";

const FORGES_ROUTE: Route = { name: "settings", section: "providers", tab: "forges" };
const PROVIDERS_ROUTE: Route = { name: "settings", section: "providers" };
type Pill = { tone: StatusPillTone; label: string };

const HOST_PILLS: Record<string, Pill> = {
  running: { tone: "done", label: "Host running" },
  stopped: { tone: "idle", label: "Host stopped" },
  not_started: { tone: "idle", label: "Host not started" },
  starting: { tone: "waiting", label: "Host starting" },
  restarting: { tone: "waiting", label: "Host starting" },
  crashed: { tone: "failed", label: "Host error" },
  cant_start: { tone: "failed", label: "Host error" },
  version_mismatch: { tone: "failed", label: "Host error" },
  not_used: { tone: "idle", label: "Host not used" },
};

function maskAccount(raw: string): string {
  const value = raw.trim();
  if (!value) return "";
  const at = value.lastIndexOf("@");
  if (at > 0) return `${at > 1 ? `${value[0]}***` : "*"}@${value.slice(at + 1)}`;
  return value.length <= 2 ? "***" : `${value[0]}***${value[value.length - 1]}`;
}

function authStatus(engine: EngineStatus): Pill {
  if (!engine.installed) return { tone: "idle", label: "Not installed" };
  if (engine.auth === "logged_in") return { tone: "done", label: "Signed in" };
  if (engine.auth === "logged_out") return { tone: "idle", label: "Signed out" };
  return { tone: "idle", label: engine.auth === "not_applicable" ? "No sign-in required" : "Unknown" };
}

function hostStatus(hosts: HostRow[] | null, engine: EngineStatus): Pill {
  const host = hosts?.find((row) => row.id === (engine.instance_of ?? engine.id));
  return (host && HOST_PILLS[host.state]) || { tone: "idle", label: "Host status unavailable" };
}

const connectCopy = (state: AccountConnectState) =>
  state === "connected" ? "Settings connected" : state === "needed" ? "Connect pending" : "Local only";

function syncTone(sync: AccountSyncView, line: ReturnType<typeof syncLine>): StatusPillTone {
  if (line.done) return "done";
  if (line.tone === "bad") return "failed";
  const active = sync.kind === "syncing" || sync.kind === "signing_in" || sync.kind === "throttled" || (sync.kind === "online" && sync.waiting > 0);
  return active ? "waiting" : "idle";
}

function accountRow(view: AccountView): { title: string; detail: string; pill: Pill } {
  if (view.session) {
    const line = syncLine(view.sync);
    return { title: view.session.email, detail: `${view.session.device_name} · ${connectCopy(view.connect)}`, pill: { tone: syncTone(view.sync, line), label: line.label } };
  }
  if (view.approval) return { title: "Orbyn account", detail: "Waiting for device approval.", pill: { tone: "waiting", label: "Approval needed" } };
  if (view.needs_second_factor) return { title: "Orbyn account", detail: "Second-factor verification required.", pill: { tone: "waiting", label: "2FA needed" } };
  return { title: "Orbyn account", detail: "Not signed in on this device.", pill: { tone: "idle", label: "Signed out" } };
}

function openRoute(event: MouseEvent<HTMLAnchorElement>, route: Route) {
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  event.preventDefault();
  navigate(route);
}

const StatusRow = ({ title, detail, pills }: { title?: string; detail?: string; pills: ReactNode }) => (
  <div className="plugins-grant-row">
    <div className="plugins-grant-meta">
      {title ? <strong>{title}</strong> : null}
      {detail ? <span>{detail}</span> : null}
    </div>
    <div className="plugins-status-pills">{pills}</div>
  </div>
);

const InlineAlert = ({
  message,
  retryLabel,
  retryRef,
  onRetry,
}: {
  message: string;
  retryLabel: string;
  retryRef: Ref<HTMLButtonElement>;
  onRetry: () => void;
}) => (
  <div className="plugins-banner plugins-banner-err" role="alert">
    <span>{message}</span>
    <Button ref={retryRef} small aria-label={retryLabel} onClick={onRetry}>Retry</Button>
  </div>
);

type RetryOwnerKey = "trackers" | "engines" | "account";

/** Restores focus to the section heading (or Refresh fallback) when recovery removes a focused Retry button. */
function useRetryFocus(
  key: RetryOwnerKey,
  activeOwnerRef: RefObject<RetryOwnerKey | null>,
  hasError: boolean,
  loading: boolean,
  error: unknown,
  targetRef: RefObject<HTMLElement | null>,
  fallbackRef: RefObject<HTMLElement | null>,
) {
  const retryRef = useRef<HTMLButtonElement | null>(null);
  const pendingRef = useRef<{ trigger: HTMLButtonElement | null; sawLoading: boolean; errorAtClick: unknown } | null>(null);
  const wasErrorRef = useRef(hasError);

  useLayoutEffect(() => {
    const wasError = wasErrorRef.current;
    wasErrorRef.current = hasError;

    const pending = pendingRef.current;
    if (!pending) return;

    if (activeOwnerRef.current !== key) {
      pendingRef.current = null;
      return;
    }

    if (loading) {
      pending.sawLoading = true;
      return;
    }

    if (hasError) {
      if (pending.sawLoading || error !== pending.errorAtClick) {
        pendingRef.current = null;
        activeOwnerRef.current = null;
        if (isFocusRestorable(pending.trigger)) retryRef.current?.focus();
      }
      return;
    }

    pendingRef.current = null;
    activeOwnerRef.current = null;
    if ((wasError || pending.sawLoading) && isFocusRestorable(pending.trigger)) {
      (targetRef.current ?? fallbackRef.current)?.focus();
    }
  }, [activeOwnerRef, error, fallbackRef, hasError, key, loading, targetRef]);

  return {
    retryRef,
    beginRetry: () => {
      activeOwnerRef.current = key;
      pendingRef.current = { trigger: retryRef.current, sawLoading: loading, errorAtClick: error };
    },
  };
}

/** Authoritative host and account status card for Connectors. Never derives Connected from plugin.enabled. */
export function ConnectorsStatusCard() {
  const trackers = useTrackers();
  const enginesState = useWorkspace((state) => state.engines);
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const { hosts, reload: reloadHosts } = useEngineHosts();
  const account = useAccount();

  const refreshRef = useRef<HTMLButtonElement | null>(null);
  const activeOwnerRef = useRef<RetryOwnerKey | null>(null);
  const trackersHeadingRef = useRef<HTMLHeadingElement | null>(null);
  const enginesHeadingRef = useRef<HTMLHeadingElement | null>(null);
  const accountHeadingRef = useRef<HTMLHeadingElement | null>(null);

  const trackersFocus = useRetryFocus(
    "trackers",
    activeOwnerRef,
    trackers.status === "error",
    trackers.status === "loading",
    trackers.error,
    trackersHeadingRef,
    refreshRef,
  );
  const enginesFocus = useRetryFocus(
    "engines",
    activeOwnerRef,
    Boolean(enginesState.error),
    enginesState.loading,
    enginesState.error,
    enginesHeadingRef,
    refreshRef,
  );
  const accountFocus = useRetryFocus(
    "account",
    activeOwnerRef,
    account.status === "error",
    account.status === "loading" || account.refreshing,
    account.error,
    accountHeadingRef,
    refreshRef,
  );

  useEffect(() => {
    if (!enginesState.data && !enginesState.loading && !enginesState.error) void refreshEngines();
  }, [enginesState.data, enginesState.loading, enginesState.error, refreshEngines]);

  const refreshAll = () => {
    activeOwnerRef.current = null;
    trackers.reload();
    void refreshEngines();
    reloadHosts();
    account.reloadNow();
  };

  const engines = enginesState.data ?? [];
  const accountSummary = account.data?.available === true ? accountRow(account.data) : null;

  return (
    <section className="plugins-detail-card" aria-label="Host and account status">
      <div className="plugins-card-head">
        <h2>Host and account status</h2>
        <div className="plugins-grant-actions">
          <LinkButton small href={routeHref(FORGES_ROUTE)} onClick={(e) => openRoute(e, FORGES_ROUTE)}>Settings → Forges</LinkButton>
          <LinkButton small href={routeHref(PROVIDERS_ROUTE)} onClick={(e) => openRoute(e, PROVIDERS_ROUTE)}>Settings → Providers</LinkButton>
          <Button ref={refreshRef} small icon={<RefreshCw size={13} aria-hidden />} onClick={refreshAll}>Refresh</Button>
        </div>
      </div>

      <div className="plugins-status-group">
        <h3 ref={trackersHeadingRef} tabIndex={-1}>Issue trackers</h3>
        {trackers.status === "loading" ? (
          <p className="plugins-subtitle">Checking issue trackers…</p>
        ) : trackers.status === "error" ? (
          <InlineAlert
            message={trackers.error?.message ?? "Couldn’t load issue tracker status."}
            retryLabel="Retry issue trackers"
            retryRef={trackersFocus.retryRef}
            onRetry={() => {
              trackersFocus.beginRetry();
              trackers.reload();
            }}
          />
        ) : trackers.rows === null ? (
          <StatusRow detail="Issue tracker status is not available on this service." pills={<StatusPill tone="idle" label="Unavailable" />} />
        ) : trackers.rows.length === 0 ? (
          <p className="plugins-subtitle">No issue trackers configured.</p>
        ) : (
          trackers.rows.map((row) => (
            <StatusRow
              key={`${row.tracker}:${row.host ?? ""}:${row.scope ?? ""}`}
              title={row.host?.trim() || TRACKER_NAMES[row.tracker] || row.tracker}
              detail={[row.scope, row.detail].filter(Boolean).join(" · ") || undefined}
              pills={<StatusPill tone={row.connected ? "done" : "idle"} label={row.connected ? "Connected" : "Disconnected"} />}
            />
          ))
        )}
      </div>

      <div className="plugins-status-group">
        <h3 ref={enginesHeadingRef} tabIndex={-1}>Provider accounts &amp; engine hosts</h3>
        {enginesState.error ? (
          <InlineAlert
            message={enginesState.error.message}
            retryLabel="Retry provider accounts & engine hosts"
            retryRef={enginesFocus.retryRef}
            onRetry={() => {
              enginesFocus.beginRetry();
              void refreshEngines();
            }}
          />
        ) : null}
        {enginesState.loading && !enginesState.data ? (
          <p className="plugins-subtitle">Checking provider accounts…</p>
        ) : engines.length === 0 && !enginesState.error ? (
          <p className="plugins-subtitle">No provider accounts reported yet.</p>
        ) : (
          engines.map((engine) => {
            const auth = authStatus(engine);
            const host = hostStatus(hosts, engine);
            const detail = engine.installed && engine.auth === "logged_in" && engine.account ? maskAccount(engine.account) : undefined;
            return <StatusRow key={engine.id} title={engine.name} detail={detail} pills={<><StatusPill tone={auth.tone} label={auth.label} /><StatusPill tone={host.tone} label={host.label} /></>} />;
          })
        )}
      </div>

      {accountSummary ? (
        <div className="plugins-status-group">
          <h3 ref={accountHeadingRef} tabIndex={-1}>Orbyn account</h3>
          {account.status === "error" ? (
            <InlineAlert
              message={account.error?.message ?? "Account status could not be refreshed."}
              retryLabel="Retry Orbyn account"
              retryRef={accountFocus.retryRef}
              onRetry={() => {
                accountFocus.beginRetry();
                account.reloadNow();
              }}
            />
          ) : null}
          <StatusRow title={accountSummary.title} detail={accountSummary.detail} pills={<StatusPill tone={accountSummary.pill.tone} label={accountSummary.pill.label} />} />
        </div>
      ) : null}
    </section>
  );
}
