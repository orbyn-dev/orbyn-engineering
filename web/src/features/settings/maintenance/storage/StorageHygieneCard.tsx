import { Check } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { toFailure } from "../../../../lib/useAsync";
import { NativeButton, NativeSelect } from "../../../../ui/native";
import { SettingsBanner } from "../../rows/SettingsBanner";
import { SettingGroup, SettingRow } from "../../rows/SettingRow";
import { useSettingsScope } from "../../rows/SettingsScopeContext";
import {
  previewStorageHygiene,
  pruneStorageHygiene,
  RETENTION_WINDOWS,
  type RetentionWindowDays,
  type ToolCallHygieneReport,
} from "./storageHygieneApi";

function formatMegabytes(bytes: number): string {
  const mb = bytes / (1024 * 1024);
  if (bytes === 0) return "0.0 MB";
  return mb < 0.1 ? "< 0.1 MB" : `${mb.toFixed(1)} MB`;
}

export function StorageHygieneCard() {
  const scope = useSettingsScope();
  if (!scope || scope.error || scope.loading || scope.catalog?.selection.kind !== "all_projects") {
    return null;
  }
  return <StorageHygieneCardBody />;
}

function StorageHygieneCardBody() {
  const [retentionDays, setRetentionDays] = useState<RetentionWindowDays>(30);
  const [report, setReport] = useState<ToolCallHygieneReport | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [pruning, setPruning] = useState(false);
  const [lastPrune, setLastPrune] = useState<ToolCallHygieneReport | null>(null);
  const pruneTriggerRef = useRef<HTMLButtonElement | null>(null);
  const cancelButtonRef = useRef<HTMLButtonElement | null>(null);
  const pendingFocusRef = useRef<"cancel" | "trigger" | null>(null);

  const loadPreview = useCallback(async (days: RetentionWindowDays, signal?: AbortSignal) => {
    setLoading(true);
    setError(null);
    try {
      const next = await previewStorageHygiene(days, signal);
      if (!signal?.aborted) {
        setReport(next);
        setLoading(false);
      }
    } catch (failure) {
      if (!signal?.aborted) {
        setError(toFailure(failure).message);
        setLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    const controller = new AbortController();
    void loadPreview(retentionDays, controller.signal);
    return () => controller.abort();
  }, [loadPreview, retentionDays]);

  const candidateRows = report ? report.candidate_events + report.candidate_items : 0;

  useLayoutEffect(() => {
    const pending = pendingFocusRef.current;
    if (!pending) return;
    const active = document.activeElement;
    const droppedToBody = !active || active === document.body || active === document.documentElement;
    if (pending === "cancel") {
      if (!confirming) return;
      pendingFocusRef.current = null;
      if (droppedToBody && cancelButtonRef.current && !cancelButtonRef.current.disabled) {
        cancelButtonRef.current.focus();
      }
      return;
    }
    if (confirming || loading || pruning) return;
    pendingFocusRef.current = null;
    if (droppedToBody && pruneTriggerRef.current && !pruneTriggerRef.current.disabled) {
      pruneTriggerRef.current.focus();
    }
  }, [confirming, loading, pruning, candidateRows]);

  const handlePrune = async () => {
    if (pruning) return;
    setPruning(true);
    setError(null);
    try {
      const result = await pruneStorageHygiene(retentionDays, false);
      pendingFocusRef.current = "trigger";
      setLastPrune(result);
      setConfirming(false);
      await loadPreview(retentionDays);
    } catch (failure) {
      setLastPrune(null);
      setError(toFailure(failure).message);
    } finally {
      setPruning(false);
    }
  };

  return (
    <SettingGroup title="Database & tool-call hygiene">
      <SettingRow
        title="Tool-call payload retention"
        description="Preview and prune old tool-call arguments and outputs on settled threads. Active threads and receipts are never touched."
      >
        <NativeSelect
          ariaLabel="Tool-call retention window"
          value={String(retentionDays)}
          disabled={pruning}
          options={RETENTION_WINDOWS.map((days) => ({
            value: String(days),
            label: `Older than ${days} days`,
          }))}
          onChange={(value) => {
            const next = Number(value) as RetentionWindowDays;
            pendingFocusRef.current = null;
            setRetentionDays(next);
            setConfirming(false);
            setLastPrune(null);
          }}
        />
      </SettingRow>

      {error ? <SettingsBanner tone="err">{error}</SettingsBanner> : null}

      {lastPrune ? (
        <SettingsBanner tone="info" icon={<Check size={16} aria-hidden />}>
          Pruned {lastPrune.deleted_events + lastPrune.deleted_items} tool-call rows (
          {lastPrune.deleted_events} events, {lastPrune.deleted_items} items), freeing{" "}
          {formatMegabytes(lastPrune.reclaimable_bytes)} for SQLite reuse. Run database repair to
          shrink the file on disk.
        </SettingsBanner>
      ) : null}

      <SettingRow
        title="Eligible tool-call payloads"
        description={
          loading
            ? "Scanning settled threads…"
            : report
              ? `${candidateRows} candidate rows (${report.candidate_events} events, ${report.candidate_items} items) · ${formatMegabytes(report.reclaimable_bytes)} reclaimable of ${formatMegabytes(report.total_tool_payload_bytes)} · ${report.protected_active_threads} active threads protected`
              : "Preview unavailable."
        }
      >
        {confirming ? (
          <div
            className="unit-field"
            role="group"
            aria-label="Confirm tool-call prune"
            onKeyDown={(event) => {
              if (event.key !== "Escape") return;
              event.preventDefault();
              event.stopPropagation();
              if (pruning) return;
              pendingFocusRef.current = "trigger";
              setConfirming(false);
            }}
          >
            <NativeButton
              size="sm"
              variant="primary"
              disabled={pruning}
              onClick={() => void handlePrune()}
            >
              {pruning ? "Pruning…" : "Confirm prune"}
            </NativeButton>
            <NativeButton
              ref={cancelButtonRef}
              size="sm"
              disabled={pruning}
              onClick={() => {
                pendingFocusRef.current = "trigger";
                setConfirming(false);
              }}
            >
              Cancel
            </NativeButton>
          </div>
        ) : (
          <NativeButton
            ref={pruneTriggerRef}
            size="sm"
            disabled={loading || pruning || !report || candidateRows === 0}
            onClick={() => {
              pendingFocusRef.current = "cancel";
              setConfirming(true);
            }}
          >
            Prune old tool calls
          </NativeButton>
        )}
      </SettingRow>
    </SettingGroup>
  );
}
