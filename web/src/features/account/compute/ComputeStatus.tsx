import { useEffect, useRef, useState } from "react";
import type { AccountCompute } from "../../../generated/AccountCompute";
import { useRefreshOn } from "../../../lib/dataRefresh";
import { NativeButton } from "../../../ui/native";
import { accountApi } from "../api";
import { Failure } from "../Card";
import { onAccountChange } from "../changes";
import { useAccount } from "../useAccount";

type Snapshot = "idle" | "loading" | "error" | AccountCompute;

/** The local service owns authorization. Never persist or automatically refresh this snapshot. */
export function ComputeStatus() {
  const [snapshot, setSnapshot] = useState<Snapshot>("idle");
  const pending = useRef<AbortController | null>(null);
  function clear() {
    pending.current?.abort();
    setSnapshot("idle");
  }
  useRefreshOn((what) => what === "account", clear);
  useEffect(() => {
    const stop = onAccountChange(clear);
    return () => {
      stop();
      pending.current?.abort();
    };
  }, []);

  const host = window.location.hostname;
  if (host !== "localhost" && host !== "127.0.0.1" && host !== "[::1]" && host !== "tauri.localhost") return null;

  async function check() {
    const controller = new AbortController();
    pending.current = controller;
    setSnapshot("loading");
    try {
      const result = await accountApi.compute(controller.signal);
      if (!controller.signal.aborted) setSnapshot(result);
    } catch {
      if (!controller.signal.aborted) setSnapshot("error");
    }
  }

  return (
    <>
      <h2 className="ac-grp">Compute</h2>
      <div className="ac-row">
        <div><b>Compute status</b><small>Check your fleet and recent jobs.</small></div>
        <NativeButton size="sm" disabled={snapshot === "loading"} onClick={() => void check()}>Check status</NativeButton>
      </div>
      {snapshot === "error" ? <Failure>Couldn’t check Compute status. Try again.</Failure> : null}
      <div aria-live="polite" aria-busy={snapshot === "loading"}>
        {typeof snapshot === "object" ? (
          <>
            <div className="ac-row"><div><b>Active nodes</b></div><span>{snapshot.active_nodes}</span></div>
            <div className="ac-row"><div><b>Queued jobs</b></div><span>{snapshot.queued_jobs}</span></div>
            <div className="ac-row">
              <div><b>Recent jobs</b></div>
              <span>{snapshot.recent_jobs.map(({ state }) => state.charAt(0).toUpperCase() + state.slice(1).replaceAll("_", " ")).join(" · ") || "No recent jobs"}</span>
            </div>
          </>
        ) : null}
      </div>
    </>
  );
}

/**
 * Compute status gated on a fresh, signed-in, verified account session on localhost.
 * Mounted inside System & About › Service & diagnostics.
 */
export function AccountComputeStatus() {
  const account = useAccount();
  const view = account.data;
  const stale = account.status === "error" || account.error !== null;
  if (!view?.available || stale || !view.session || view.approval || view.needs_second_factor) return null;
  return <ComputeStatus key={JSON.stringify([view.session.email, view.session.device_name])} />;
}
