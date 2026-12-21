import { useEffect, useRef } from "react";
import { NETWORK_ERROR } from "../../../api/client";
import type { Op } from "../writes/store";
import { useConnection } from "../../../product/state/connection";

/** Re-read the mounted view once when the browser comes back. Never replay the write. */
export function useActivityReconnect(reload: (() => void) | undefined) {
  const offline = useConnection((state) => state.offline);
  const previous = useRef(offline);
  useEffect(() => {
    const reconnect = previous.current && !offline;
    previous.current = offline;
    if (reconnect) reload?.();
  }, [offline, reload]);
  return offline;
}

/** A fresh terminal state resolves a lost reply. Keep explicit service warnings, including a worker that could not stop. */
export function visibleTaskWrite(op: Op | undefined, state?: string) {
  if (op?.kind === "cancel" && op.phase === "failed" && op.status === 0 && op.code === NETWORK_ERROR &&
      (state === "stopped" || state === "cancelled" || state === "passed")) return undefined;
  return op;
}
