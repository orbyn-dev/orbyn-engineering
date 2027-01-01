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

interface ScopedPreview {
  retentionDays: RetentionWindowDays;
  report: ToolCallHygieneReport;
}

function StorageHygieneCardBody() {
  const [retentionDays, setRetentionDays] = useState<RetentionWindowDays>(30);
  const [preview, setPreview] = useState<ScopedPreview | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [pruning, setPruning] = useState(false);
  const [lastPrune, setLastPrune] = useState<ToolCallHygieneReport | null>(null);
  const selectTriggerRef = useRef<HTMLButtonElement | null>(null);
  const pruneTriggerRef = useRef<HTMLButtonElement | null>(null);
  const cancelButtonRef = useRef<HTMLButtonElement | null>(null);
  const retryButtonRef = useRef<HTMLButtonElement | null>(null);
  const pendingFocusRef = useRef<"cancel" | "trigger" | "retry" | null>(null);
  const retentionDaysRef = useRef<RetentionWindowDays>(retentionDays);
  const requestSeqRef = useRef(0);
  const previewAbortRef = useRef<AbortController | null>(null);
  const mountedRef = useRef(true);

  const loadPreview = useCallback(async (days: RetentionWindowDays) => {
    previewAbortRef.current?.abort();
    const controller = new AbortController();
    previewAbortRef.current = controller;
    const requestId = ++requestSeqRef.current;

    setPreview(null);
    setConfirming(false);
    setLoading(true);
    setError(null);

    try {
      const next = await previewStorageHygiene(days, controller.signal);
      if (
        controller.signal.aborted ||
        requestId !== requestSeqRef.current ||
        retentionDaysRef.current !== days
      ) {
        return;
      }
      if (next.retention_days !== days) {
        setPreview(null);
        setError(
          `Preview returned ${next.retention_days}-day counts instead of ${days}-day counts. Try again.`,
        );
        setLoading(false);
        return;
      }
      setPreview({ retentionDays: days, report: next });
      setLoading(false);
    } catch (failure) {
      if (
        controller.signal.aborted ||
        requestId !== requestSeqRef.current ||
        retentionDaysRef.current !== days
      ) {
        return;
      }
      setPreview(null);
      setError(toFailure(failure).message);
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    retentionDaysRef.current = retentionDays;
    void loadPreview(retentionDays);
    return () => {
      mountedRef.current = false;
      requestSeqRef.current += 1;
      previewAbortRef.current?.abort();
      previewAbortRef.current = null;
    };
  }, [loadPreview, retentionDays]);

  const activeReport =
    preview &&
    preview.retentionDays === retentionDays &&
    preview.report.retention_days === retentionDays
      ? preview.report
      : null;
  const candidateRows = activeReport
    ? activeReport.candidate_events + activeReport.candidate_items
    : 0;

  useLayoutEffect(() => {
    const pending = pendingFocusRef.current;
    if (!pending) return;
    const active = document.activeElement;
    const droppedToBody = !active || active === document.body || active === document.documentElement;
    if (pending === "cancel") {
      if (!confirming || !activeReport || loading) return;
      pendingFocusRef.current = null;
      if (droppedToBody && cancelButtonRef.current && !cancelButtonRef.current.disabled) {
        cancelButtonRef.current.focus();
      }
      return;
    }
    if (pending === "retry") {
      if (loading || pruning) return;
      pendingFocusRef.current = null;
      if (!droppedToBody) return;
      if (error && retryButtonRef.current && !retryButtonRef.current.disabled) {
        retryButtonRef.current.focus();
      } else if (pruneTriggerRef.current && !pruneTriggerRef.current.disabled) {
        pruneTriggerRef.current.focus();
      } else if (selectTriggerRef.current && !selectTriggerRef.current.disabled) {
        selectTriggerRef.current.focus();
      }
      return;
    }
    if (confirming || loading || pruning) return;
    pendingFocusRef.current = null;
    if (!droppedToBody) return;
    if (pruneTriggerRef.current && !pruneTriggerRef.current.disabled) {
      pruneTriggerRef.current.focus();
    } else if (error && retryButtonRef.current && !retryButtonRef.current.disabled) {
      retryButtonRef.current.focus();
    } else if (selectTriggerRef.current && !selectTriggerRef.current.disabled) {
      selectTriggerRef.current.focus();
    }
  }, [confirming, loading, pruning, candidateRows, activeReport, error]);

  const handlePrune = async () => {
    if (pruning || loading || !activeReport || candidateRows === 0) return;
    const targetDays = activeReport.retention_days as RetentionWindowDays;
    const pruneGen = requestSeqRef.current;
    setPruning(true);
    setError(null);
    try {
      const result = await pruneStorageHygiene(targetDays, false);
      if (
        !mountedRef.current ||
        retentionDaysRef.current !== targetDays ||
        requestSeqRef.current !== pruneGen
      ) {
        return;
      }
      pendingFocusRef.current = "trigger";
      setLastPrune(result);
      setConfirming(false);
      setPreview(null);
      await loadPreview(targetDays);
    } catch (failure) {
      if (
        !mountedRef.current ||
        retentionDaysRef.current !== targetDays ||
        requestSeqRef.current !== pruneGen
      ) {
        return;
      }
      setLastPrune(null);
      setError(toFailure(failure).message);
    } finally {
      if (mountedRef.current) {
        setPruning(false);
      }
    }
  };

  return (
    <SettingGroup title="Database & tool-call hygiene">
      <SettingRow
        title="Tool-call payload retention"
        description="Preview and prune old tool-call arguments and outputs on settled threads. Active threads and receipts are never touched."
      >
        <NativeSelect
          ref={selectTriggerRef}
          ariaLabel="Tool-call retention window"
          value={String(retentionDays)}
          disabled={pruning}
          options={RETENTION_WINDOWS.map((days) => ({
            value: String(days),
            label: `Older than ${days} days`,
          }))}
          onChange={(value) => {
            const next = Number(value) as RetentionWindowDays;
            if (next === retentionDaysRef.current) return;
            pendingFocusRef.current = null;
            retentionDaysRef.current = next;
            setRetentionDays(next);
            setPreview(null);
            setConfirming(false);
            setLastPrune(null);
            setError(null);
          }}
        />
      </SettingRow>

      {error ? (
        <SettingsBanner
          tone="err"
          actions={
            !activeReport ? (
              <NativeButton
                ref={retryButtonRef}
                size="sm"
                disabled={loading || pruning}
                onClick={() => {
                  pendingFocusRef.current = "retry";
                  void loadPreview(retentionDays);
                }}
              >
                Retry
              </NativeButton>
            ) : undefined
          }
        >
          {error}
        </SettingsBanner>
      ) : null}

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
            : activeReport
              ? `${candidateRows} candidate rows (${activeReport.candidate_events} events, ${activeReport.candidate_items} items) · ${formatMegabytes(activeReport.reclaimable_bytes)} reclaimable of ${formatMegabytes(activeReport.total_tool_payload_bytes)} · ${activeReport.protected_active_threads} active threads protected`
              : "Preview unavailable."
        }
      >
        {confirming && activeReport && !loading ? (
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
            disabled={loading || pruning || !activeReport || candidateRows === 0}
            onClick={() => {
              if (!activeReport || loading || pruning || candidateRows === 0) return;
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
