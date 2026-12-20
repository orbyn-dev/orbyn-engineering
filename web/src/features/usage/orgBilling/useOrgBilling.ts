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
  keychain_failed: "keychain_failed",
};

function without<T>(record: Record<string, T>, key: string): Record<string, T> {
  if (!(key in record)) return record;
  const next = { ...record };
  delete next[key];
  return next;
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
  const inFlight = useRef(new Set<string>());

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const load = useCallback(async () => {
    setLoading(true);
    setFailure(null);
    try {
      const next = await api.orgBilling();
      if (!mounted.current) return;
      setOverview(next);
    } catch (caught) {
      if (!mounted.current) return;
      setFailure(toFailure(caught));
    } finally {
      if (mounted.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const reconcile = useCallback(async (provider: string) => {
    if (inFlight.current.has(provider)) return;
    inFlight.current.add(provider);
    setReconciling((current) => (current.includes(provider) ? current : [...current, provider]));
    setReconcileErrors((current) => without(current, provider));
    try {
      const report = await api.orgBillingReconcile(provider);
      if (!mounted.current) return;
      setReports((current) => ({ ...current, [provider]: report }));
    } catch (caught) {
      if (!mounted.current) return;
      const issue = toFailure(caught);
      if (issue.code === "not_connected") {
        setReports((current) => without(current, provider));
        setOverview((current) => current ? {
          ...current,
          connections: current.connections.map((entry) => (entry.provider === provider ? disconnected(provider) : entry)),
        } : current);
      } else if (issue.code in ATTENTION_ON_RECONCILE) {
        const status = ATTENTION_ON_RECONCILE[issue.code] ?? issue.code;
        setReports((current) => without(current, provider));
        setOverview((current) => current ? {
          ...current,
          connections: current.connections.map((entry) => (entry.provider === provider ? { ...entry, status, message: issue.message } : entry)),
        } : current);
      } else {
        setReconcileErrors((current) => ({ ...current, [provider]: { code: issue.code, message: issue.message } }));
      }
    } finally {
      inFlight.current.delete(provider);
      if (mounted.current) setReconciling((current) => current.filter((entry) => entry !== provider));
    }
  }, []);

  const connect = useCallback(async (provider: string, request: OrgBillingConnectRequest) => {
    const connection = await api.orgBillingConnect(provider, request);
    if (mounted.current) {
      setFailure(null);
      setOverview((current) => current ? {
        ...current,
        connections: current.connections.some((entry) => entry.provider === provider)
          ? current.connections.map((entry) => (entry.provider === provider ? connection : entry))
          : [...current.connections, connection],
      } : current);
      setReports((current) => without(current, provider));
      setReconcileErrors((current) => without(current, provider));
    }
    void reconcile(provider);
    return connection;
  }, [reconcile]);

  const disconnect = useCallback(async (provider: string) => {
    const response = await api.orgBillingDisconnect(provider);
    if (!response.disconnected) throw new Error("Organization billing is still connected. Try again.");
    if (!mounted.current) return;
    setReports((current) => without(current, provider));
    setReconcileErrors((current) => without(current, provider));
    setOverview((current) => current ? {
      ...current,
      connections: current.connections.map((entry) => (entry.provider === provider ? disconnected(provider) : entry)),
    } : current);
  }, []);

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
    reconcile,
  };
}
