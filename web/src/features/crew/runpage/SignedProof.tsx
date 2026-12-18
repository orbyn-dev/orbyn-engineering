import { Button } from "../../../ui/controls";
import { utc } from "./runExport";
import { useRunVerify } from "./useRunVerify";

/** The Verify button and its status line, shared by the legacy Signed proof section and the Pass 643 Run proof detail. */
export function VerifyAction({
  verifying,
  disabled,
  disabledReason,
  onVerify,
  status,
  statusClass,
  statusRole,
}: {
  verifying: boolean;
  disabled: boolean;
  disabledReason: string | null;
  onVerify(): void;
  status: string | null;
  statusClass?: string;
  statusRole?: "status";
}) {
  return (
    <div className="rp-verify-row">
      <Button
        small
        busy={verifying}
        disabled={disabled}
        title={disabledReason ?? undefined}
        onClick={onVerify}
      >
        Verify
      </Button>
      {status !== null ? (
        <span role={statusRole} className={statusClass ?? "rp-muted"}>
          {status}
        </span>
      ) : null}
    </div>
  );
}

/**
 * Legacy Signed proof section and `Verify` action (`POST /api/crew/flow/runs/{id}/verify`, frame `runpage-verify`).
 * Verification runs only on explicit click, never blocks reading the run page, and stays disabled with a plain
 * reason when the live task is absent on this device (`runpage-other-device`). The Run page now renders the
 * Pass 643 Run proof detail instead; `VerifyAction` above is reused there.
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
      <VerifyAction
        verifying={verifying}
        disabled={disabled}
        disabledReason={disabledReason}
        onVerify={() => void verify()}
        status={
          verifyView
            ? verifyView.status === "verified"
              ? `Verified · signed at ${verifyView.signedAt ? utc(verifyView.signedAt) : "this device"}`
              : verifyView.status === "mismatch"
                ? "Proof does not match"
                : "Not signed on this device"
            : null
        }
        statusClass={
          verifyView?.status === "verified"
            ? "rp-verify-ok"
            : verifyView?.status === "mismatch"
              ? "rp-verify-bad"
              : "rp-muted"
        }
        statusRole="status"
      />
      {verifyError ? (
        <p className="rp-verify-bad" role="status">
          {verifyError}
        </p>
      ) : null}
    </div>
  );
}
