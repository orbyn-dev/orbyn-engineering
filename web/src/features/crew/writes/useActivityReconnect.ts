import { useEffect, useRef } from "react";
import { NETWORK_ERROR } from "../../../api/client";
import type { Op } from "./store";
import { useConnectionKind } from "../../../product/state/connection";

/** Re-read the mounted view once when the network or service comes back. Never replay the write. */
export function useActivityReconnect(reload: (() => void) | undefined) {
  const disconnected = useConnectionKind() !== null;
  const previous = useRef(disconnected);
  useEffect(() => {
    const reconnect = previous.current && !disconnected;
    previous.current = disconnected;
    if (reconnect) reload?.();
  }, [disconnected, reload]);
  return disconnected;
}

/** A fresh terminal state resolves a lost reply. Keep explicit service warnings, including a worker that could not stop. */
export function visibleTaskWrite(op: Op | undefined, state?: string) {
  if (op?.kind === "cancel" && op.phase === "failed" && op.status === 0 && op.code === NETWORK_ERROR &&
      (state === "stopped" || state === "cancelled" || state === "passed")) return undefined;
  return op;
}
