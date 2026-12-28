import { useEffect, useRef, useState } from "react";
import { ApiFailure } from "../../../../api/client";
import { toFailure } from "../../../../lib/useAsync";
import { Frame } from "../../shared/Frame";
import "../live/capacity-live.css";
import {
  formatCostMicros,
  windowCapacityApi,
  type EvidenceClass,
  type OperatingWindowSnapshot,
  type PlatformQualificationMatrix,
  type QualificationStatus,
  type TargetPlatform,
} from "./windowCapacityApi";

const PLATFORMS: readonly { id: TargetPlatform; label: string }[] = [
  { id: "macos", label: "macOS" },
  { id: "linux", label: "Linux" },
  { id: "windows", label: "Windows" },
];

const QUALIFICATION_COLUMNS: readonly { id: EvidenceClass; label: string }[] = [
  { id: "browser_session", label: "BrowserSession" },
  { id: "guest_desktop_contract", label: "GuestDesktopContract" },
  { id: "live_guest_desktop_hardware", label: "LiveGuestDesktopHardware" },
];

function statusLabel(status: QualificationStatus | undefined): string {
  switch (status) {
    case "qualified":
      return "Qualified";
    case "contract_only":
      return "Contract only";
    case "blocked":
      return "Blocked";
    case "unverified":
    default:
      return "Unverified";
  }
}

function headroom(limit: number, used: number): number {
  return Math.max(0, limit - used);
}

function formatCount(value: number): string {
  return value.toLocaleString("en-US");
}

function isNotFound(error: unknown): boolean {
  return error instanceof ApiFailure && error.status === 404;
}

export function WindowCapacityDrawer({
  projectId,
  projectName,
}: {
  projectId: string;
  projectName?: string;
}) {
  const [snapshot, setSnapshot] = useState<OperatingWindowSnapshot | null>(null);
  const [matrix, setMatrix] = useState<PlatformQualificationMatrix | null>(null);
  const [unavailable, setUnavailable] = useState(false);
  const [loadError, setLoadError] = useState<ApiFailure | null>(null);
  const [expanded, setExpanded] = useState(true);
  const [confirming, setConfirming] = useState<"pause" | "resume" | null>(null);
  const [reason, setReason] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [actionError, setActionError] = useState<ApiFailure | null>(null);
  const admissionTriggerRef = useRef<HTMLButtonElement>(null);
  const reasonInputRef = useRef<HTMLInputElement>(null);
  const confirmBtnRef = useRef<HTMLButtonElement>(null);
  const focusIntentRef = useRef<"open" | "close" | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    setSnapshot(null);
    setMatrix(null);
    setUnavailable(false);
    setLoadError(null);
    setConfirming(null);
    setReason("");
    setActionError(null);

    void windowCapacityApi
      .snapshot(projectId, controller.signal)
      .then((data) => {
        if (!controller.signal.aborted) setSnapshot(data);
      })
      .catch((error: unknown) => {
        if (controller.signal.aborted) return;
        if (isNotFound(error)) {
          setUnavailable(true);
          return;
        }
        setLoadError(toFailure(error));
      });

    void windowCapacityApi
      .platformQualification(controller.signal)
      .then((data) => {
        if (!controller.signal.aborted) setMatrix(data);
      })
      .catch((error: unknown) => {
        if (controller.signal.aborted || isNotFound(error)) return;
        // Qualification read is advisory; keep the capacity drawer usable if it fails.
      });

    return () => controller.abort();
  }, [projectId]);

  useEffect(() => {
    const intent = focusIntentRef.current;
    if (!intent) return;
    focusIntentRef.current = null;
    const active = document.activeElement;
    const lost = !active || active === document.body || active === document.documentElement || !active.isConnected;
    if (intent === "open" && confirming) {
      if (lost || active === admissionTriggerRef.current) {
        (confirming === "pause" ? reasonInputRef.current : confirmBtnRef.current)?.focus();
      }
    } else if (intent === "close" && !confirming && lost) {
      admissionTriggerRef.current?.focus();
    }
  }, [confirming, snapshot?.paused]);

  if (unavailable) return null;

  if (loadError) {
    return (
      <Frame sheet live>
        <section className="cx-cap-panel" aria-label="Operating window capacity">
          <div className="cx-cwbn cx-red" style={{ margin: 0 }} role="alert">
            <span className="cx-why">
              <b>Can’t read operating-window capacity</b>
              <span>{loadError.message}</span>
            </span>
          </div>
        </section>
      </Frame>
    );
  }

  if (!snapshot) return null;

  const { effective_budget: budget, committed, reserved } = snapshot;
  const workerHeadroom = headroom(budget.max_concurrent_workers, reserved.active_workers);
  const computerHeadroom = headroom(budget.max_active_computers, reserved.active_computers);
  const inputHeadroom = headroom(budget.max_input_tokens, committed.input_tokens + reserved.input_tokens);
  const outputHeadroom = headroom(budget.max_output_tokens, committed.output_tokens + reserved.output_tokens);
  const totalCostMicros = committed.cost_micros + reserved.cost_micros;
  const costHeadroom = budget.max_cost_micros !== null ? headroom(budget.max_cost_micros, totalCostMicros) : null;

  const submitToggle = (nextPaused: boolean) => {
    if (submitting) return;
    setSubmitting(true);
    setActionError(null);
    const trimmed = reason.trim();
    const payload = nextPaused && trimmed ? { paused: true, reason: trimmed } : { paused: nextPaused };
    void windowCapacityApi
      .setPaused(projectId, payload)
      .then((updated) => {
        setSubmitting(false);
        setSnapshot(updated);
        focusIntentRef.current = "close";
        setConfirming(null);
        setReason("");
      })
      .catch((error: unknown) => {
        setSubmitting(false);
        setActionError(toFailure(error));
      });
  };

  return (
    <Frame sheet live>
      <section className="cx-cap-panel" aria-label="Operating window capacity">
        <div className="cx-t10hd" style={{ justifyContent: "space-between", flexWrap: "wrap", gap: "8px" }}>
          <div>
            <b>Operating window &amp; safe pause</b>
            <div className="cx-cap-card-meta">
              <span>{projectName ? `${projectName} · ` : ""}Window {snapshot.window_id}</span>
              <span>Timezone: {snapshot.timezone}</span>
              <span data-testid="window-admission-status" role="status">
                {snapshot.paused ? "Admission paused" : "Admission open"}
              </span>
            </div>
          </div>
          <div style={{ display: "flex", gap: "8px", alignItems: "center" }}>
            <button
              type="button"
              className="cx-ghost"
              aria-expanded={expanded}
              onClick={() => setExpanded((open) => !open)}
            >
              {expanded ? "Hide drawer" : "Show drawer"}
            </button>
            {snapshot.paused ? (
              <button
                ref={admissionTriggerRef}
                type="button"
                className="cx-ghost"
                disabled={submitting}
                onClick={() => {
                  setActionError(null);
                  focusIntentRef.current = "open";
                  setConfirming("resume");
                }}
              >
                Resume admission
              </button>
            ) : (
              <button
                ref={admissionTriggerRef}
                type="button"
                className="cx-ghost"
                disabled={submitting}
                onClick={() => {
                  setActionError(null);
                  focusIntentRef.current = "open";
                  setConfirming("pause");
                }}
              >
                Pause admission
              </button>
            )}
          </div>
        </div>

        {snapshot.paused && snapshot.pause_reason ? (
          <div className="cx-cwbn" style={{ margin: 0 }} role="status">
            <span className="cx-why">
              <b>Admission is paused</b>
              <span>{snapshot.pause_reason}</span>
            </span>
          </div>
        ) : null}

        {confirming ? (
          <div className="cx-cap-card" role="region" aria-label="Confirm admission change">
            <b>
              {confirming === "pause"
                ? "Pause new operating-window admissions?"
                : "Resume operating-window admissions?"}
            </b>
            <small style={{ display: "block", marginTop: "4px" }}>
              {confirming === "pause"
                ? "New runs will be held while active reservations continue to settle cleanly."
                : "New runs will be admitted again up to the remaining window headroom."}
            </small>
            {confirming === "pause" ? (
              <label style={{ display: "block", marginTop: "8px" }}>
                <small>Reason (optional)</small>
                <input
                  ref={reasonInputRef}
                  type="text"
                  aria-label="Pause reason"
                  maxLength={240}
                  value={reason}
                  onChange={(event) => setReason(event.target.value)}
                  placeholder="e.g. maintenance or rollback drill"
                  style={{
                    display: "block",
                    width: "100%",
                    marginTop: "4px",
                    padding: "6px 8px",
                    borderRadius: "6px",
                    border: "1px solid var(--color-border)",
                    background: "var(--color-surface)",
                    color: "var(--color-text)",
                    fontSize: "12.5px",
                  }}
                />
              </label>
            ) : null}
            {actionError ? (
              <div className="cx-cwbn cx-red" role="alert" style={{ margin: "8px 0 0" }}>
                <span className="cx-why">
                  <b>Couldn’t update admission state</b>
                  <span>{actionError.message}</span>
                </span>
              </div>
            ) : null}
            <div style={{ display: "flex", gap: "8px", marginTop: "8px" }}>
              <button
                ref={confirmBtnRef}
                type="button"
                className="cx-ghost"
                disabled={submitting}
                onClick={() => submitToggle(confirming === "pause")}
              >
                {confirming === "pause" ? "Confirm pause" : "Confirm resume"}
              </button>
              <button
                type="button"
                className="cx-ghost"
                disabled={submitting}
                onClick={() => {
                  focusIntentRef.current = "close";
                  setConfirming(null);
                  setActionError(null);
                }}
              >
                Cancel
              </button>
            </div>
          </div>
        ) : null}

        {expanded ? (
          <>
            <ul className="cx-cap-cards" aria-label="Operating window reservations and headroom">
              <li className="cx-cap-card">
                <b>Workers</b>
                <div className="cx-cap-card-meta">
                  <span>{reserved.active_workers} active</span>
                  <span>Limit: {budget.max_concurrent_workers}</span>
                  <span>Headroom: {workerHeadroom}</span>
                </div>
              </li>
              <li className="cx-cap-card">
                <b>Computers</b>
                <div className="cx-cap-card-meta">
                  <span>{reserved.active_computers} active</span>
                  <span>Limit: {budget.max_active_computers}</span>
                  <span>Headroom: {computerHeadroom}</span>
                </div>
              </li>
              <li className="cx-cap-card">
                <b>Tokens</b>
                <div className="cx-cap-card-meta">
                  <span>
                    Input: {formatCount(committed.input_tokens)} committed · {formatCount(reserved.input_tokens)} reserved · Headroom: {formatCount(inputHeadroom)}
                  </span>
                  <span>
                    Output: {formatCount(committed.output_tokens)} committed · {formatCount(reserved.output_tokens)} reserved · Headroom: {formatCount(outputHeadroom)}
                  </span>
                </div>
              </li>
              <li className="cx-cap-card">
                <b>Spend</b>
                <div className="cx-cap-card-meta">
                  <span>Committed: {formatCostMicros(committed.cost_micros)}</span>
                  <span>Reserved: {formatCostMicros(reserved.cost_micros)}</span>
                  <span>
                    {budget.max_cost_micros !== null && costHeadroom !== null
                      ? `Limit: ${formatCostMicros(budget.max_cost_micros)} · Headroom: ${formatCostMicros(costHeadroom)}`
                      : "No spend cap configured"}
                  </span>
                  {snapshot.unknown_cost_runs > 0 || reserved.unknown_cost_reservations > 0 ? (
                    <span>
                      Unknown-cost runs: {snapshot.unknown_cost_runs} settled · {reserved.unknown_cost_reservations} active
                    </span>
                  ) : null}
                </div>
              </li>
            </ul>

            {matrix ? (
              <div className="cx-cap-card" aria-label="Platform qualification matrix">
                <b>Platform qualification</b>
                <small style={{ display: "block", marginBottom: "6px" }}>
                  Software contract checks never promote live guest desktop hardware qualification.
                </small>
                <div style={{ overflowX: "auto" }}>
                  <table style={{ width: "100%", borderCollapse: "collapse", fontSize: "12px" }}>
                    <thead>
                      <tr>
                        <th style={{ textAlign: "left", padding: "4px 6px" }}>Platform</th>
                        {QUALIFICATION_COLUMNS.map((col) => (
                          <th key={col.id} style={{ textAlign: "left", padding: "4px 6px" }}>
                            {col.label}
                          </th>
                        ))}
                      </tr>
                    </thead>
                    <tbody>
                      {PLATFORMS.map((platform) => {
                        const entry = matrix.entries[platform.id];
                        return (
                          <tr key={platform.id}>
                            <td style={{ padding: "4px 6px", fontWeight: 500 }}>{platform.label}</td>
                            {QUALIFICATION_COLUMNS.map((col) => (
                              <td key={col.id} style={{ padding: "4px 6px" }}>
                                {statusLabel(entry?.capabilities[col.id]?.status)}
                              </td>
                            ))}
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>
                <ul className="cx-cap-cards" style={{ marginTop: "6px" }}>
                  {PLATFORMS.map((platform) => {
                    const restrictions = matrix.entries[platform.id]?.restrictions ?? [];
                    if (restrictions.length === 0) return null;
                    return (
                      <li key={platform.id}>
                        <small>
                          <b>{platform.label}:</b> {restrictions.join(" ")}
                        </small>
                      </li>
                    );
                  })}
                </ul>
              </div>
            ) : null}
          </>
        ) : null}
      </section>
    </Frame>
  );
}
