// K9-a Restore context dialog: choose recorded items, confirm one-shot selection, cancel pending,
// or read the current pending/applied/cancelled/unavailable/superseded state. No raw body is shown
// and no run is started; the selection applies at the next sent worker run.
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ApiFailure } from "../../../../api/client";
import { Button } from "../../../../ui/controls";
import { Dialog } from "../../../../ui/Dialog";
import {
  getRestoreCandidates,
  cancelRestore,
  digestPrefix,
  RESTORE_EXPLAINER,
  RESTORE_GROUP_LABEL,
  RESTORE_GROUP_ORDER,
  RESTORE_INSTRUCTION_NOTE,
  RESTORE_LIMITS,
  RESTORE_PLAN_NOTE,
  RESTORE_RECORDED_ONLY,
  restoreBytesText,
  restoreCandidateNote,
  restoreGroupOf,
  restoreKindLabel,
  restoreSelectionErrors,
  restoreSourceLabel,
  restoreStateBody,
  restoreStateDetail,
  restoreStateNote,
  restoreStateTitle,
  RestoreItemsList,
  selectRestore,
  type RestoreCandidate,
  type RestoreCandidates,
  type RestoreGroup,
  type RestoreSummary,
} from "./restoreContext";
import { shortClock } from "../session/sessionFormat";

function selectionIdNow(): string {
  const random = typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
    ? crypto.randomUUID()
    : Date.now().toString(36) + "-" + Math.random().toString(36).slice(2, 10);
  return "restore-" + random;
}

function failureCopy(failure: unknown, fallback: string): string {
  if (!(failure instanceof ApiFailure)) return fallback;
  if (failure.message?.trim()) return failure.message;
  switch (failure.code) {
    case "restore_no_compaction": return "No completed compaction episode is available to restore from.";
    case "restore_episode_superseded": return "A newer compaction episode replaced this selection. Nothing was restored.";
    case "restore_pending": return "Another selection is already pending for this episode. Cancel it before choosing a different one.";
    case "restore_already_applied": return "This selection was already applied. A new compaction episode is needed before restoring again.";
    case "restore_over_cap": return "The selection is over the 12,288-byte block limit. Nothing was trimmed; reduce the selection and try again.";
    case "restore_item_unavailable": return "A selected item is no longer available unchanged. Nothing was restored.";
    case "restore_invalid_request": return "That selection is not valid. Nothing was restored.";
    case "untrusted_project": return "Restoring recorded context is unavailable for an untrusted project.";
    default: return fallback;
  }
}

export function RestoreContextDialog({
  id,
  threadId,
  workerThreadId,
  restore: initialRestore,
  onClose,
  onChanged,
}: {
  id?: string;
  threadId: string;
  workerThreadId: string;
  restore: RestoreSummary | null;
  onClose(): void;
  onChanged?(): void;
}) {
  const [current, setCurrent] = useState<RestoreSummary | null>(initialRestore);
  const [choosing, setChoosing] = useState<boolean>(!initialRestore || initialRestore.state === "cancelled");
  const [candidates, setCandidates] = useState<RestoreCandidates | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [selected, setSelected] = useState<ReadonlySet<string>>(() => new Set());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [errorCode, setErrorCode] = useState<string | null>(null);
  const [cancelFailureSeq, setCancelFailureSeq] = useState(0);
  const abortRef = useRef<AbortController | null>(null);
  const mountedRef = useRef(true);
  const stateHeadingRef = useRef<HTMLHeadingElement>(null);
  const cancelSelectionRef = useRef<HTMLButtonElement>(null);
  const cancellingRef = useRef<RestoreSummary | null>(null);
  const restoreCancelFocusRef = useRef(false);
  const loadingRef = useRef<HTMLParagraphElement>(null);
  const loadErrorRef = useRef<HTMLDivElement>(null);
  const candidatesRef = useRef<HTMLDivElement>(null);
  const pendingStateFocusRef = useRef(false);
  const focusAfterLoadRef = useRef(false);
  const baseId = useId().replace(/[^A-Za-z0-9_-]/g, "");
  const explainerId = "restore-explainer-" + baseId;
  const recordedOnlyId = "restore-recorded-only-" + baseId;
  const secretId = "restore-secret-" + baseId;
  const stateDetailId = "restore-state-detail-" + baseId;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      abortRef.current?.abort();
    };
  }, []);

  const loadCandidates = () => {
    abortRef.current?.abort();
    const abort = new AbortController();
    abortRef.current = abort;
    setLoading(true);
    setLoadError(null);
    setCandidates(null);
    void getRestoreCandidates(threadId, workerThreadId, abort.signal)
      .then((result) => {
        if (!mountedRef.current || abort.signal.aborted) return;
        setCandidates(result);
        setLoading(false);
      })
      .catch((failure: unknown) => {
        if (!mountedRef.current || abort.signal.aborted) return;
        if (failure instanceof DOMException && failure.name === "AbortError") return;
        setLoadError(failureCopy(failure, "Couldn't read the recorded items for this episode."));
        setLoading(false);
      });
  };

  useEffect(() => {
    if (choosing && !candidates && !loading && !loadError) loadCandidates();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- one load per choose attempt; retry is explicit.
  }, [choosing]);

  // Focus the state heading when Confirm or Cancel selection replaces the choose controls.
  useEffect(() => {
    if (pendingStateFocusRef.current && current && !choosing) {
      pendingStateFocusRef.current = false;
      stateHeadingRef.current?.focus();
    }
  }, [current, choosing]);

  // Restore focus to Cancel selection when a cancellation fails and the person did not move focus elsewhere.
  useEffect(() => {
    if (busy || !restoreCancelFocusRef.current) return;
    restoreCancelFocusRef.current = false;
    if (!error || choosing || current?.state !== "requested") return;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement && active !== cancelSelectionRef.current && active.isConnected) return;
    const button = cancelSelectionRef.current;
    if (button && !button.disabled && button.isConnected) button.focus();
  }, [busy, cancelFailureSeq, error, current, choosing]);

  // A worker can consume the selection while this dialog stays open. Only advance
  // the matching pending selection, never roll back a local confirmation or cancellation.
  useEffect(() => {
    if (current?.state !== "requested" || !initialRestore || initialRestore.state === "requested") return;
    if (initialRestore.episode !== current.episode || initialRestore.selectionId !== current.selectionId) return;
    pendingStateFocusRef.current = document.activeElement === cancelSelectionRef.current || cancellingRef.current === current;
    cancellingRef.current = null;
    restoreCancelFocusRef.current = false;
    setBusy(false);
    setCurrent(initialRestore);
    setError(null);
    setErrorCode(null);
  }, [current, initialRestore]);

  // Retry and Choose recorded items replace their controls. Focus the result inside the dialog.
  useLayoutEffect(() => {
    if (!focusAfterLoadRef.current) return;
    if (loading) {
      loadingRef.current?.focus();
      return;
    }
    if (loadError) {
      focusAfterLoadRef.current = false;
      loadErrorRef.current?.focus();
    } else if (candidates) {
      focusAfterLoadRef.current = false;
      candidatesRef.current?.focus();
    }
  }, [loading, loadError, candidates]);

  const selectedCandidates = useMemo(
    () => (candidates?.candidates ?? []).filter((candidate) => candidate.selectable && selected.has(candidate.id)),
    [candidates, selected],
  );
  const errors = useMemo(() => restoreSelectionErrors(selectedCandidates), [selectedCandidates]);
  const selectedBytes = useMemo(() => selectedCandidates.reduce((sum, candidate) => sum + candidate.bytes, 0), [selectedCandidates]);

  const close = () => {
    if (busy) return;
    onClose();
  };

  const toggle = (candidate: RestoreCandidate) => {
    if (!candidate.selectable || busy) return;
    setError(null);
    setErrorCode(null);
    setSelected((previous) => {
      const next = new Set(previous);
      if (next.has(candidate.id)) next.delete(candidate.id);
      else next.add(candidate.id);
      return next;
    });
  };

  const confirm = async () => {
    if (!candidates || busy || errors.length > 0 || selectedCandidates.length === 0) return;
    setBusy(true);
    setError(null);
    setErrorCode(null);
    try {
      const result = await selectRestore(threadId, {
        workerThreadId,
        episode: candidates.episode,
        selectionId: selectionIdNow(),
        items: selectedCandidates.map((candidate) => ({ id: candidate.id, sourceDigest: candidate.sourceDigest })),
      });
      if (!mountedRef.current) return;
      pendingStateFocusRef.current = true;
      setCurrent(result);
      setChoosing(false);
      setSelected(new Set());
      onChanged?.();
    } catch (failure: unknown) {
      if (!mountedRef.current) return;
      setErrorCode(failure instanceof ApiFailure ? failure.code : null);
      setError(failureCopy(failure, "Couldn't save the selection. Nothing was started; check the state before retrying."));
    } finally {
      if (mountedRef.current) setBusy(false);
    }
  };

  const cancelPending = async () => {
    if (!current || busy || current.state !== "requested") return;
    cancellingRef.current = current;
    restoreCancelFocusRef.current = true;
    setBusy(true);
    setError(null);
    setErrorCode(null);
    try {
      const result = await cancelRestore(threadId, { workerThreadId, episode: current.episode, selectionId: current.selectionId });
      if (!mountedRef.current || cancellingRef.current !== current) return;
      restoreCancelFocusRef.current = false;
      pendingStateFocusRef.current = true;
      setCurrent(result);
      onChanged?.();
    } catch (failure: unknown) {
      if (!mountedRef.current || cancellingRef.current !== current) return;
      setErrorCode(failure instanceof ApiFailure ? failure.code : null);
      setError(failureCopy(failure, "Couldn't cancel the pending selection. It may still apply to the next run; check the state before retrying."));
      setCancelFailureSeq((seq) => seq + 1);
    } finally {
      if (mountedRef.current && cancellingRef.current === current) {
        cancellingRef.current = null;
        setBusy(false);
      }
    }
  };

  const reloadChoices = () => {
    focusAfterLoadRef.current = true;
    loadCandidates();
  };

  const groups = useMemo(() => {
    const grouped = new Map<RestoreGroup, RestoreCandidate[]>();
    for (const candidate of candidates?.candidates ?? []) {
      const group = restoreGroupOf(candidate.kind);
      const list = grouped.get(group) ?? [];
      list.push(candidate);
      grouped.set(group, list);
    }
    return RESTORE_GROUP_ORDER
      .map((group) => ({ group, label: RESTORE_GROUP_LABEL[group], candidates: grouped.get(group) ?? [] }))
      .filter((entry) => entry.candidates.length > 0);
  }, [candidates]);

  const statePanel = current ? (
    <div className="crew-restore-state-panel" data-restore-state-panel={current.state} data-restore-state={current.state}>
      <div className="crew-restore-state-head">
        <h3 ref={stateHeadingRef} tabIndex={-1} className="crew-restore-state-title">{restoreStateTitle(current.state)}</h3>
        <small>Compaction episode <code>{current.episode}</code></small>
      </div>
      <p id={stateDetailId} className="crew-restore-state-detail">{restoreStateBody(current)}</p>
      {current.reason ? <small className="crew-restore-reason" data-restore-reason={current.reason}>Recorded reason: {current.reason}</small> : null}
      <small>
        {current.itemCount} item{current.itemCount === 1 ? "" : "s"} · {restoreBytesText(current.bytes)}
        {current.requestedAt ? " · selected " + (shortClock(current.requestedAt) ?? "time unknown") : ""}
        {current.appliedAt ? " · applied " + (shortClock(current.appliedAt) ?? "time unknown") : ""}
      </small>
      <RestoreItemsList restore={current} scope="dialog" />
      <small className="crew-restore-note">{restoreStateNote(current)}</small>
      <small className="crew-restore-note">Summaries only; tool calls aren’t replayed.</small>
    </div>
  ) : null;

  const secretLine = candidates && candidates.secretOmitted > 0
    ? candidates.secretOmitted === 1
      ? "1 secret-bearing item is not restorable."
      : candidates.secretOmitted + " secret-bearing items are not restorable."
    : null;
  const announcement = current && !choosing ? restoreStateDetail(current) : "";
  const describedBy = current && !choosing
    ? stateDetailId
    : [explainerId, recordedOnlyId, secretLine ? secretId : null].filter(Boolean).join(" ");

  const footer = current && !choosing ? (
    current.state === "requested" ? (
      <>
        <Button disabled={busy} onClick={close}>Close</Button>
        <Button ref={cancelSelectionRef} tone="primary" busy={busy} onClick={() => void cancelPending()}>Cancel selection</Button>
      </>
    ) : current.state === "cancelled" ? (
      <>
        <Button disabled={busy} onClick={close}>Close</Button>
        <Button tone="primary" disabled={busy} onClick={() => { setError(null); setErrorCode(null); setChoosing(true); reloadChoices(); }}>Choose recorded items</Button>
      </>
    ) : (
      <Button disabled={busy} onClick={close}>Close</Button>
    )
  ) : (
    <>
      <Button disabled={busy} onClick={close}>Cancel</Button>
      <Button
        tone="primary"
        busy={busy}
        disabled={busy || loading || !candidates || selectedCandidates.length === 0 || errors.length > 0}
        onClick={() => void confirm()}
      >
        Confirm restore
      </Button>
    </>
  );

  return (
    <Dialog
      id={id} describedBy={describedBy} title="Restore recorded context" onClose={close}
      busy={busy} showClose footer={footer} className="crew-restore-dialog"
      onFocusCapture={(event) => {
        if (loading && !loadingRef.current?.contains(event.target)) focusAfterLoadRef.current = false;
        if (busy && !cancelSelectionRef.current?.contains(event.target)) restoreCancelFocusRef.current = false;
      }}
    >
      <p className="crew-restore-announcement" role="status" aria-live="polite" data-restore-announcement={current && !choosing ? current.state : undefined}>{announcement}</p>
      <div className="crew-restore" data-restore-context="dialog" data-restore-mode={current && !choosing ? "state" : "choose"} data-restore-state={current && !choosing ? current.state : undefined}>
        {current && !choosing ? statePanel : (
          <>
            <p id={explainerId} className="crew-restore-explainer">{RESTORE_EXPLAINER}</p>
            <p id={recordedOnlyId} className="crew-restore-recorded-only">{RESTORE_RECORDED_ONLY}</p>
            {current?.state === "cancelled" ? (
              <p className="crew-restore-note" data-restore-cancelled-note="true">Previous selection cleared. Pick items for the next run.</p>
            ) : null}
            {loading ? <p ref={loadingRef} tabIndex={-1} className="crew-restore-loading" role="status">Reading recorded items for this episode…</p> : null}
            {loadError ? (
              <div ref={loadErrorRef} tabIndex={-1} className="crew-restore-load-error" data-restore-error="load" role="alert">
                <p>{loadError}</p>
                <Button small onClick={reloadChoices}>Retry</Button>
              </div>
            ) : null}
            {!loading && !loadError && candidates ? (
              <>
                <div ref={candidatesRef} tabIndex={-1} className="crew-restore-episode-line">
                  <small>Compaction episode <code data-restore-episode={candidates.episode}>{candidates.episode}</code></small>
                  <small>{candidates.candidates.length} recorded item{candidates.candidates.length === 1 ? "" : "s"}{candidates.truncated ? " shown of " + candidates.total : ""}</small>
                </div>
                {candidates.truncated ? (
                  <p className="crew-restore-note" data-restore-truncated="true">Showing {candidates.candidates.length} of {candidates.total} items.</p>
                ) : null}
                {secretLine ? (
                  <p id={secretId} className="crew-restore-secret" data-restore-secret-omitted={candidates.secretOmitted}>{secretLine}</p>
                ) : null}
                <div className="crew-restore-selection" data-restore-selection="true" aria-live="polite">
                  <b>{selectedCandidates.length} of {RESTORE_LIMITS.items} items · {restoreBytesText(selectedBytes)} of 12,288 bytes</b>
                  <small>Included once in the next run (12 KiB max).</small>
                </div>
                {error ? (
                  <p className="crew-restore-error" data-restore-error="server" data-restore-error-code={errorCode ?? undefined} role="alert">{error}</p>
                ) : null}
                {errors.map((entry) => (
                  <p key={entry.kind} className="crew-restore-error" data-restore-error={entry.kind} role="alert">{entry.message}</p>
                ))}
                {groups.length === 0 ? (
                  <p className="crew-restore-empty" data-restore-empty="true">Nothing to restore.</p>
                ) : (
                  groups.map((entry) => (
                    <section key={entry.group} className="crew-restore-group" data-restore-group={entry.group} aria-label={entry.label}>
                      <h3>{entry.label}</h3>
                      {entry.group === "plan" ? <p className="crew-restore-group-note">{RESTORE_PLAN_NOTE}</p> : null}
                      {entry.group === "instructions" ? <p className="crew-restore-group-note">{RESTORE_INSTRUCTION_NOTE}</p> : null}
                      <ul className="crew-restore-candidates">
                        {entry.candidates.map((candidate) => {
                          const checked = selected.has(candidate.id);
                          const note = candidate.selectable ? null : restoreCandidateNote(candidate);
                          const reasonId = note ? "restore-reason-" + candidate.id.replace(/[^A-Za-z0-9_-]/g, "-") : undefined;
                          return (
                            <li
                              key={candidate.id}
                              className={"crew-restore-candidate" + (candidate.selectable ? "" : " unavailable") + (checked ? " selected" : "")}
                              data-restore-item="true"
                              data-restore-item-id={candidate.id}
                              data-restore-kind={candidate.kind}
                              data-restore-selectable={candidate.selectable ? "true" : "false"}
                              data-restore-reason={candidate.reason ?? undefined}
                            >
                              <label className="crew-restore-check">
                                <input
                                  type="checkbox"
                                  aria-label={(candidate.selectable ? "Select " : "Unavailable ") + restoreKindLabel(candidate.kind) + " " + candidate.ref}
                                  aria-describedby={reasonId}
                                  checked={checked}
                                  disabled={!candidate.selectable || busy}
                                  onChange={() => toggle(candidate)}
                                />
                              </label>
                              <div className="crew-restore-candidate-main">
                                <div className="crew-restore-candidate-head">
                                  <b>{restoreKindLabel(candidate.kind)}</b>
                                  <code className="crew-restore-ref">{candidate.ref}</code>
                                </div>
                                {candidate.label ? <small className="crew-restore-label">{candidate.label}</small> : null}
                                {candidate.preview ? <p className="crew-restore-preview">{candidate.preview}</p> : null}
                                <small className="crew-restore-meta">
                                  {digestPrefix(candidate.sourceDigest)} · {restoreBytesText(candidate.bytes)} · recorded {shortClock(candidate.at) ?? "time unknown"} · {restoreSourceLabel(candidate.source)}
                                </small>
                                {note ? <small id={reasonId} className="crew-restore-reason-line" data-restore-reason-line={candidate.reason ?? "unavailable"}>{note}</small> : null}
                              </div>
                            </li>
                          );
                        })}
                      </ul>
                    </section>
                  ))
                )}
              </>
            ) : null}
          </>
        )}
        {current && !choosing && error ? (
          <p className="crew-restore-error" data-restore-error="server" data-restore-error-code={errorCode ?? undefined} role="alert">{error}</p>
        ) : null}
      </div>
    </Dialog>
  );
}
