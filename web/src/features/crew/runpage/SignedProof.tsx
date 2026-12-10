import { Button } from "../../../ui/controls";
import { utc } from "./runExport";
import { useRunVerify } from "./useRunVerify";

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
  const { verifying, verifyView, verifyError, disabled, verify } = useRunVerify(taskId, disabledReason);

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
