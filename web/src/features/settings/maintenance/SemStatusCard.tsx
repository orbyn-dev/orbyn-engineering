import { Lock } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { SemBinarySource } from "../../../generated/SemBinarySource";
import type { SemStatus } from "../../../generated/SemStatus";
import { Button } from "../../../ui/controls";
import { semStatus } from "../api";
import { settingsLabel } from "../settingsSearch";
import "./semStatus.css";

const FALLBACK_UNAVAILABLE_REASON =
  "Semantic diff falls back cleanly to standard Git line diff until sem is bundled.";

const SOURCE_LABELS: Record<SemBinarySource, string> = {
  bundled: "Bundled helper",
  env_override: "Env override",
  path: "System PATH",
  unavailable: "Unavailable",
};

function stripLeadingV(version: string): string {
  return version.replace(/^v/i, "");
}

function formatPinned(version: string, commit: string): string {
  const shortCommit = commit.trim().slice(0, 7);
  const v = stripLeadingV(version);
  return shortCommit ? `Pinned v${v} (${shortCommit})` : `Pinned v${v}`;
}

function formatVersionSource(status: SemStatus): string {
  const sourceLabel = SOURCE_LABELS[status.source] ?? "Bundled helper";
  if (status.version && status.version.trim().length > 0) {
    return `v${stripLeadingV(status.version.trim())} · ${sourceLabel}`;
  }
  return sourceLabel;
}

function unavailableBadgeLabel(status: SemStatus): string {
  const reason = status.reason?.toLowerCase() ?? "";
  if (status.source === "unavailable" || reason.includes("dev") || reason.includes("missing")) {
    return "Not bundled in dev";
  }
  return "Unavailable";
}

/**
 * Local-only bundled `sem` status card (Pass 606 · Settings → Advanced → Maintenance).
 * Reads `GET /api/sem/status` on mount and on demand via `Verify`, degrading cleanly when
 * `sem` is not bundled or the request fails.
 */
export function SemStatusCard() {
  const [status, setStatus] = useState<SemStatus | null>(null);
  const [failed, setFailed] = useState(false);
  const [loading, setLoading] = useState(true);
  const controllerRef = useRef<AbortController | null>(null);

  const load = useCallback(() => {
    controllerRef.current?.abort();
    const controller = new AbortController();
    controllerRef.current = controller;
    setLoading(true);
    setFailed(false);

    semStatus(controller.signal)
      .then((result) => {
        if (controller.signal.aborted) return;
        setStatus(result);
        setFailed(false);
        setLoading(false);
      })
      .catch(() => {
        if (controller.signal.aborted) return;
        setStatus(null);
        setFailed(true);
        setLoading(false);
      });
  }, []);

  useEffect(() => {
    load();
    return () => {
      controllerRef.current?.abort();
    };
  }, [load]);

  const title = settingsLabel("maintenance-sem-status");

  return (
    <div
      className="sem-status-card"
      id="maintenance-sem-status"
      tabIndex={-1}
      role="region"
      aria-label="Semantic VCS (sem) local status"
    >
      <div className="sem-status-head">
        <div className="sem-status-title">
          <b>{title}</b>
          <span className="sem-status-offline-pill">
            <Lock size={10} aria-hidden />
            100% local · Offline
          </span>
        </div>
        <div className="sem-status-right">
          {status?.available ? (
            <span className="sem-status-ver">{formatVersionSource(status)}</span>
          ) : status && !status.available ? (
            <span className="sem-status-muted-pill">{unavailableBadgeLabel(status)}</span>
          ) : failed ? (
            <span className="sem-status-muted-pill">Not bundled in dev</span>
          ) : null}
          <Button small className="sem-status-verify" disabled={loading} onClick={load}>
            {loading ? "Verifying…" : "Verify"}
          </Button>
        </div>
      </div>
      <p className="sem-status-sub">
        Bundled local-only entity diff, caller impact, and review certificates across 32 languages. Zero setup; never uploads code.
      </p>
      <div className="sem-status-meta">
        {status?.available ? (
          <>
            <span>{formatPinned(status.pinned_version, status.pinned_commit)}</span>
            <span>32 languages · zero cloud client</span>
          </>
        ) : status && !status.available ? (
          <>
            <span>{status.reason?.trim() || FALLBACK_UNAVAILABLE_REASON}</span>
            <span>{formatPinned(status.pinned_version, status.pinned_commit)}</span>
          </>
        ) : failed ? (
          <>
            <span>Could not check local sem status</span>
            <span>32 languages · zero cloud client</span>
          </>
        ) : (
          <>
            <span>Checking local sem helper…</span>
            <span>32 languages · zero cloud client</span>
          </>
        )}
      </div>
    </div>
  );
}
