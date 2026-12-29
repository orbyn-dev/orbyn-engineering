import { useCallback, useEffect, useRef, useState } from "react";
import {
  api,
  type ApiFailure,
  type OrgBillingConnectRequest,
  type OrgBillingConnection,
  type OrgBillingOverview,
  type OrgBillingProviderSupport,
  type OrgBillingReconciliationReport,
} from "../api";
import { toFailure } from "../../../lib/useAsync";

export interface OrgBillingIssue {
  code: string;
  message: string;
}

export interface OrgBillingController {
  overview: OrgBillingOverview | null;
  loading: boolean;
  failure: ApiFailure | null;
  connections: OrgBillingConnection[];
  providers: OrgBillingProviderSupport[];
  reports: Record<string, OrgBillingReconciliationReport>;
  reconcileErrors: Record<string, OrgBillingIssue>;
  reconciling: string[];
  load(): Promise<void>;
  connect(provider: string, request: OrgBillingConnectRequest): Promise<OrgBillingConnection>;
  disconnect(provider: string): Promise<void>;
  reconcile(provider: string): Promise<void>;
}

const ATTENTION_ON_RECONCILE: Record<string, string> = {
  key_binding_mismatch: "binding_mismatch",
  keychain_unavailable: "keychain_unavailable",
  keychain_blocked: "keychain_blocked",
  keychain_access_denied: "keychain_access_denied",
  keychain_failed: "keychain_failed",
};

function without<T>(record: Record<string, T>, key: string): Record<string, T> {
  if (!(key in record)) return record;
  const next = { ...record };
  delete next[key];
  return next;
}

// Sync timestamps and diagnostic messages can change without replacing the account.
export function binding(connection: OrgBillingConnection) {
  const { provider, status, org_id, label, base_url, connected_at } = connection;
  return JSON.stringify([provider, status, org_id, label, base_url, connected_at]);
}

const disconnected = (provider: string): OrgBillingConnection => ({ provider, status: "disconnected" });

/** Organization billing state: the overview read, per-provider reconciliation reports, and the writes that change them. */
export function useOrgBilling(): OrgBillingController {
  const [overview, setOverview] = useState<OrgBillingOverview | null>(null);
  const [loading, setLoading] = useState(true);
  const [failure, setFailure] = useState<ApiFailure | null>(null);
  const [reports, setReports] = useState<Record<string, OrgBillingReconciliationReport>>({});
  const [reconcileErrors, setReconcileErrors] = useState<Record<string, OrgBillingIssue>>({});
  const [reconciling, setReconciling] = useState<string[]>([]);
  const mounted = useRef(true);
  const inFlight = useRef(new Map<string, symbol>());
  const bindings = useRef(new Map<string, OrgBillingConnection>());
  const overviewRead = useRef(0);

  const invalidate = useCallback((provider: string) => {
    inFlight.current.delete(provider);
    setReconciling((current) => current.filter((entry) => entry !== provider));
    setReports((current) => without(current, provider));
    setReconcileErrors((current) => without(current, provider));
  }, []);

  const replaceConnection = useCallback((connection: OrgBillingConnection) => {
    // A successful write supersedes even an overview requested before the write.
    overviewRead.current++;
    setLoading(false);
    setFailure(null);
    invalidate(connection.provider);
    bindings.current.set(connection.provider, connection);
  }, [invalidate]);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const load = useCallback(async (retryProvider?: string) => {
    const read = ++overviewRead.current;
    const atStart = new Map(bindings.current);
    setLoading(true);
    setFailure(null);
    try {
      const next = await api.orgBilling();
      if (!mounted.current || read !== overviewRead.current) return;
      const connections = next.connections.map((entry) => {
        // Another provider's retry can return an older connected status after
        // reconciliation reported a revoked or blocked key. Keep genuine rebindings.
        const previous = atStart.get(entry.provider);
        const latest = bindings.current.get(entry.provider);
        return previous && latest && previous !== latest && binding(previous) === binding(entry)
          ? latest : entry;
      });
      const nextBindings = new Map(connections.map((entry) => [entry.provider, entry]));
      for (const [provider, previous] of bindings.current) {
        const updated = nextBindings.get(provider);
        // A rotated key can leave every public connection field unchanged.
        if (provider === retryProvider || !updated || binding(updated) !== binding(previous)) invalidate(provider);
      }
      bindings.current = nextBindings;
      setOverview({ ...next, connections });
    } catch (caught) {
      if (!mounted.current || read !== overviewRead.current) return;
      setFailure(toFailure(caught));
    } finally {
      if (mounted.current && read === overviewRead.current) setLoading(false);
    }
  }, [invalidate]);

  useEffect(() => {
    void load();
  }, [load]);

  const reconcile = useCallback(async (provider: string) => {
    if (inFlight.current.has(provider)) return;
    const request = Symbol();
    inFlight.current.set(provider, request);
    const ownsRequest = () => mounted.current && inFlight.current.get(provider) === request;
    setReconciling((current) => (current.includes(provider) ? current : [...current, provider]));
    setReconcileErrors((current) => without(current, provider));
    try {
      const report = await api.orgBillingReconcile(provider);
      if (!ownsRequest()) return;
      const expectedOrg = bindings.current.get(provider)?.org_id;
      if (expectedOrg && report.org_id && expectedOrg !== report.org_id) {
        setReports((current) => without(current, provider));
        setReconcileErrors((current) => ({
          ...current,
          [provider]: {
            code: "organization_changed",
            message: "Organization changed. Retry to refresh the connection.",
          },
        }));
        return;
      }
      setReports((current) => ({ ...current, [provider]: report }));
    } catch (caught) {
      if (!ownsRequest()) return;
      const issue = toFailure(caught);
      if (issue.code === "not_connected" || issue.code in ATTENTION_ON_RECONCILE) {
        const replacement = issue.code === "not_connected" ? disconnected(provider) : {
          ...bindings.current.get(provider), provider,
          status: ATTENTION_ON_RECONCILE[issue.code] ?? issue.code, message: issue.message,
        };
        bindings.current.set(provider, replacement);
        setReports((current) => without(current, provider));
        setOverview((current) => current ? {
          ...current,
          connections: current.connections.map((entry) => (entry.provider === provider ? replacement : entry)),
        } : current);
      } else {
        if (issue.code === "org_billing_connection_changed") setReports((current) => without(current, provider));
        setReconcileErrors((current) => ({ ...current, [provider]: { code: issue.code, message: issue.message } }));
      }
    } finally {
      if (ownsRequest()) {
        inFlight.current.delete(provider);
        setReconciling((current) => current.filter((entry) => entry !== provider));
      }
    }
  }, []);

  const connect = useCallback(async (provider: string, request: OrgBillingConnectRequest) => {
    const connection = await api.orgBillingConnect(provider, request);
    if (mounted.current) {
      replaceConnection(connection);
      setOverview((current) => current ? {
        ...current,
        connections: current.connections.some((entry) => entry.provider === provider)
          ? current.connections.map((entry) => (entry.provider === provider ? connection : entry))
          : [...current.connections, connection],
      } : current);
      void reconcile(provider);
    }
    return connection;
  }, [reconcile, replaceConnection]);

  const disconnect = useCallback(async (provider: string) => {
    const response = await api.orgBillingDisconnect(provider);
    if (!response.disconnected) throw new Error("Organization billing is still connected. Try again.");
    if (!mounted.current) return;
    replaceConnection(disconnected(provider));
    setOverview((current) => current ? {
      ...current,
      connections: current.connections.map((entry) => (entry.provider === provider ? disconnected(provider) : entry)),
    } : current);
  }, [replaceConnection]);

  // A connected provider shown for the first time reconciles itself once; a failure waits for Retry.
  useEffect(() => {
    if (!overview) return;
    for (const connection of overview.connections) {
      if (connection.status !== "connected") continue;
      if (reports[connection.provider] || reconcileErrors[connection.provider] || reconciling.includes(connection.provider)) continue;
      void reconcile(connection.provider);
    }
  }, [overview, reports, reconcileErrors, reconciling, reconcile]);

  return {
    overview,
    loading,
    failure,
    connections: overview?.connections ?? [],
    providers: overview?.providers ?? [],
    reports,
    reconcileErrors,
    reconciling,
    load,
    connect,
    disconnect,
    reconcile: (provider) => {
      const code = reconcileErrors[provider]?.code;
      if (code === "org_billing_connection_changed") return load(provider);
      // Only a confirmed binding change restarts reconciliation after an ID mismatch.
      return code === "organization_changed" ? load() : reconcile(provider);
    },
  };
}
