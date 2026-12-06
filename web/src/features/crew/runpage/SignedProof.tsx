import { useEffect, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import type { FlowRunVerifyStatus } from "../../../generated/FlowRunVerifyStatus";
import { toFailure } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { flowApi } from "../flow/live/api";
import { utc } from "./runExport";

type VerifyView = { status: FlowRunVerifyStatus; signedAt: string | null };

/**
 * Signed proof section and `Verify` action (`POST /api/crew/flow/runs/{id}/verify`, frame `runpage-verify`).
 * Verification runs only on explicit click, never blocks reading the run page, and stays disabled with a plain
 * reason when the live task is absent on this device (`runpage-other-device`).
 */
export function SignedProof({
  taskId,
  disabledReason,
}: {
  taskId: string;
  disabledReason: string | null;
}) {
  const [verifying, setVerifying] = useState(false);
  const [verifyView, setVerifyView] = useState<VerifyView | null>(null);
  const [verifyError, setVerifyError] = useState<string | null>(null);
  const controllerRef = useRef<AbortController | null>(null);
  const requestSeqRef = useRef(0);

  useEffect(() => {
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
  }, [taskId]);

  const disabled = verifying || disabledReason !== null;
  const verify = async () => {
    if (disabled) return;
    controllerRef.current?.abort();
    const controller = new AbortController();
    controllerRef.current = controller;
    const seq = ++requestSeqRef.current;
    const isStale = () => seq !== requestSeqRef.current || controller.signal.aborted;
    setVerifying(true);
    setVerifyView(null);
    setVerifyError(null);
    try {
      const res = await flowApi.verifyRun(taskId, controller.signal);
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
      if (!isStale()) {
        if (controllerRef.current === controller) {
          controllerRef.current = null;
        }
        setVerifying(false);
      }
    }
  };

  return (
    <div className="rp-sec">
      <h3>Signed proof</h3>
      <p className="rp-muted">
        This page is a snapshot of this device’s records.
      </p>
      <div className="rp-verify-row">
        <Button
          small
          busy={verifying}
          disabled={disabled}
          title={disabledReason ?? undefined}
          onClick={() => void verify()}
        >
          Verify
        </Button>
        {verifyView ? (
          <span
            role="status"
            className={
              verifyView.status === "verified"
                ? "rp-verify-ok"
                : verifyView.status === "mismatch"
                  ? "rp-verify-bad"
                  : "rp-muted"
            }
          >
            {verifyView.status === "verified"
              ? `Verified · signed at ${verifyView.signedAt ? utc(verifyView.signedAt) : "this device"}`
              : verifyView.status === "mismatch"
                ? "Proof does not match"
                : "Not signed on this device"}
          </span>
        ) : null}
      </div>
      {verifyError ? (
        <p className="rp-verify-bad" role="status">
          {verifyError}
        </p>
      ) : null}
    </div>
  );
}
