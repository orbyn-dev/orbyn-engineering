import { useLayoutEffect, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import type { FlowRunPage } from "../../../generated/FlowRunPage";
import type { FlowRunVerifyStatus } from "../../../generated/FlowRunVerifyStatus";
import { toFailure } from "../../../lib/useAsync";
import { flowApi } from "../flow/live/api";

export type VerifyView = { status: FlowRunVerifyStatus; signedAt: string | null };

/** A new pull proof or a changed work result independently retires verification. */
export function runReceipt(run: FlowRunPage | null | undefined) {
  const pull = run?.pull;
  return [
    run?.task, run?.crew, run?.state, run?.finished, run?.commit, run?.checks,
    pull?.number, pull?.commit, pull?.head, pull?.proof,
  ];
}

/**
 * Local signature verification state machine (`POST /api/crew/flow/runs/{id}/verify`).
 * Triggered only on explicit user click; aborts and ignores stale responses on unmount,
 * task or receipt change, or retry.
 */
export function useRunVerify(taskId: string | null, disabledReason: string | null = null, run?: FlowRunPage | null) {
  // The stored checks can change on the same task. The observed forge head only controls freshness.
  const receipt = JSON.stringify(runReceipt(run));
  const [verifying, setVerifying] = useState(false);
  const [verifyView, setVerifyView] = useState<VerifyView | null>(null);
  const [verifyError, setVerifyError] = useState<string | null>(null);
  const controllerRef = useRef<AbortController | null>(null);
  const requestSeqRef = useRef(0);

  useLayoutEffect(() => {
    requestSeqRef.current += 1;
    controllerRef.current?.abort();
    controllerRef.current = null;
    setVerifying(false);
    setVerifyView(null);
    setVerifyError(null);
    return () => {
      requestSeqRef.current += 1;
      controllerRef.current?.abort();
      controllerRef.current = null;
    };
  }, [taskId, receipt]);

  const trimmedId = taskId?.trim() ?? "";
  const disabled = verifying || trimmedId === "" || disabledReason !== null;

  const verify = async () => {
    if (disabled || controllerRef.current !== null) return;
    const controller = new AbortController();
    controllerRef.current = controller;
    const seq = ++requestSeqRef.current;
    const isStale = () => seq !== requestSeqRef.current || controller.signal.aborted;
    setVerifying(true);
    setVerifyView(null);
    setVerifyError(null);
    try {
      const res = await flowApi.verifyRun(trimmedId, controller.signal);
      if (isStale()) return;
      setVerifyView({ status: res.status, signedAt: res.signed_at ?? null });
    } catch (error) {
      if (isStale()) return;
      if (error instanceof ApiFailure && error.status === 404) {
        setVerifyView({ status: "unsigned", signedAt: null });
      } else {
        setVerifyError(toFailure(error).message);
      }
    } finally {
      if (controllerRef.current === controller) {
        controllerRef.current = null;
      }
      if (!isStale()) {
        setVerifying(false);
      }
    }
  };

  return { verifying, verifyView, verifyError, disabled, verify };
}
