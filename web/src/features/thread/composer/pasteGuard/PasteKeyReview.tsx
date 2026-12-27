import { Shield } from "lucide-react";
import { useEffect, useId, useRef } from "react";
import { NativeSelect, type NativeSelectOption } from "../../../../ui/native";
import type { PasteKeyGuardController } from "./usePasteKeyGuard";
import "../secretGuard/guardCard.css";
import "./pasteKeyReview.css";

/**
 * Inline API key paste review card rendered above the composer and new-thread input (#4285).
 * Matches `chat-paste-key-review` and `chat-paste-key-review-narrow` design frames.
 */
export function PasteKeyReview({ guard }: { guard: PasteKeyGuardController }) {
  const headingRef = useRef<HTMLDivElement>(null);
  const candidateRefs = useRef<Map<string, HTMLDivElement>>(new Map());
  const prevActiveRef = useRef(false);
  const prevIdsRef = useRef<string[]>([]);
  const pendingIndexRef = useRef<number | null>(null);
  const idPrefix = useId();
  const candidateIdsKey = guard.pendingCandidates.map((cand) => cand.id).join("\0");

  useEffect(() => {
    if (guard.hasPending && !prevActiveRef.current) {
      headingRef.current?.focus();
    }
    prevActiveRef.current = guard.hasPending;
  }, [guard.hasPending]);

  useEffect(() => {
    const currentIds = candidateIdsKey ? candidateIdsKey.split("\0") : [];
    const prevIds = prevIdsRef.current;
    prevIdsRef.current = currentIds;
    const removedIdx = prevIds.findIndex((id) => !currentIds.includes(id));
    if (removedIdx < 0 || currentIds.length === 0) {
      pendingIndexRef.current = null;
      return;
    }
    const targetIdx = Math.min(pendingIndexRef.current ?? removedIdx, currentIds.length - 1);
    pendingIndexRef.current = null;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement && active.isConnected) return;
    const nextCard = candidateRefs.current.get(currentIds[targetIdx]!);
    const nextAction = nextCard?.querySelector<HTMLButtonElement>("button:not(:disabled)");
    (nextAction ?? headingRef.current)?.focus();
  }, [candidateIdsKey]);

  if (!guard.hasPending) return null;

  const count = guard.pendingCandidates.length;
  const headingText =
    count === 1
      ? "1 possible API key detected in paste"
      : `${count} possible API keys detected in paste`;

  const destinationOptions: NativeSelectOption[] = guard.destinations.map((dest) => ({
    value: dest.id,
    label: dest.hasExistingKey ? `${dest.label} (existing key)` : dest.label,
  }));

  const summary = guard.storeSummary;
  const hasFailures = Boolean(summary && summary.failed.length > 0);

  return (
    <div
      className="paste-key-card"
      role="region"
      aria-label="API key paste review"
      data-paste-key-review="active"
    >
      <div className="paste-key-head" ref={headingRef} tabIndex={-1}>
        <strong>{headingText}</strong>
        <span className="paste-key-pill waiting">Not saved or uploaded</span>
      </div>
      <p className="paste-key-muted">
        Review pasted credentials before draft persistence or upload. Nothing has been written to draft storage or sent.
      </p>

      {guard.notice ? (
        <div className="paste-key-notice" role="alert" data-paste-notice="true">
          <span>{guard.notice}</span>
        </div>
      ) : null}

      {guard.pendingCandidates.map((cand, index) => {
        const selectedDest = guard.destinations.find((dest) => dest.id === cand.destinationId) ?? null;
        const needsOverwrite = Boolean(selectedDest?.hasExistingKey);
        const storeDisabled =
          cand.storing ||
          guard.busyStoring ||
          !selectedDest ||
          (needsOverwrite && !cand.overwriteConfirmed);
        const selectId = `${idPrefix}-dest-${cand.id}`;

        return (
          <div
            key={cand.id}
            ref={(el) => {
              if (el) candidateRefs.current.set(cand.id, el);
              else candidateRefs.current.delete(cand.id);
            }}
            className="paste-key-item"
            data-key-candidate={cand.providerHint}
          >
            <div className="paste-key-head">
              <strong>
                {cand.label} · <span className="paste-key-mono">{cand.masked}</span>
              </strong>
              <span className="paste-key-pill waiting">Line {cand.line}</span>
            </div>

            {destinationOptions.length > 0 ? (
              <div className="paste-key-field">
                <label htmlFor={selectId}>Destination connection</label>
                <NativeSelect
                  id={selectId}
                  className="paste-key-select"
                  options={destinationOptions}
                  value={cand.destinationId}
                  placeholder="Select destination…"
                  onChange={(value) => guard.setDestination(cand.id, value)}
                  aria-label={`Destination connection for ${cand.masked}`}
                  disabled={cand.storing || guard.busyStoring}
                />
              </div>
            ) : (
              <p className="paste-key-muted" role={guard.destinationsError ? "alert" : undefined}>
                {guard.destinationsLoading
                  ? "Checking keychain connections…"
                  : guard.destinationsError
                    ? `Couldn’t load keychain connections: ${guard.destinationsError} Remove the key from the message or retry after the host reconnects.`
                    : "No keychain-enabled connections are available on this host. Remove the key from the message or configure a connection in Settings → Connections."}
              </p>
            )}

            {needsOverwrite && selectedDest ? (
              <label className="paste-key-check">
                <input
                  type="checkbox"
                  checked={cand.overwriteConfirmed}
                  disabled={cand.storing || guard.busyStoring}
                  data-key-overwrite="true"
                  onChange={(event) => guard.setOverwriteConfirmed(cand.id, event.target.checked)}
                />
                <span>
                  Confirm overwriting the existing keychain secret for {selectedDest.label}
                </span>
              </label>
            ) : null}

            <div className="paste-key-row">
              <button
                type="button"
                className="paste-key-btn primary"
                data-key-action="store"
                aria-label={cand.storing ? `Storing… (${cand.masked})` : `Store in connection keychain (${cand.masked})`}
                disabled={storeDisabled}
                onClick={() => { pendingIndexRef.current = index; void guard.storeCandidate(cand.id); }}
              >
                {cand.storing ? "Storing…" : "Store in connection keychain"}
              </button>
              <button
                type="button"
                className="paste-key-btn danger"
                data-key-action="remove"
                aria-label={`Remove from message (${cand.masked})`}
                disabled={cand.storing || guard.busyStoring}
                onClick={() => { pendingIndexRef.current = index; guard.removeCandidate(cand.id); }}
              >
                Remove from message
              </button>
              <button
                type="button"
                className="paste-key-btn"
                data-key-action="keep"
                aria-label={`Keep as text (${cand.masked})`}
                disabled={cand.storing || guard.busyStoring}
                onClick={() => { pendingIndexRef.current = index; guard.keepCandidate(cand.id); }}
              >
                Keep as text
              </button>
            </div>
          </div>
        );
      })}

      {hasFailures && summary ? (
        <div className="paste-key-failure" role="alert" data-paste-partial-failure="true">
          <div className="paste-key-head">
            <strong>
              {summary.stored > 0
                ? `Stored ${summary.stored} of ${summary.attempted} keys`
                : `Couldn’t store ${summary.failed.length === 1 ? "key" : `${summary.failed.length} keys`}`}
            </strong>
            <span className="paste-key-pill failed">
              {summary.stored > 0 ? "Partial failure" : "Store failed"}
            </span>
          </div>
          {summary.failed.map((entry) => (
            <p key={entry.id} className="paste-key-muted">
              <span className="paste-key-mono">{entry.masked}</span> could not be saved because{" "}
              {entry.reason}. Retry storing or remove it from the message before sending.
            </p>
          ))}
          <div className="paste-key-row">
            <button
              type="button"
              className="paste-key-btn primary"
              data-key-action="retry-failed"
              disabled={guard.busyStoring}
              onClick={() => void guard.retryFailed()}
            >
              Retry failed
            </button>
            <button
              type="button"
              className="paste-key-btn danger"
              data-key-action="remove-remaining"
              disabled={guard.busyStoring}
              onClick={() => guard.removeRemaining()}
            >
              Remove remaining
            </button>
          </div>
        </div>
      ) : null}

      <div className="paste-key-row" data-paste-batch-actions="true">
        <button
          type="button"
          className="paste-key-btn danger"
          data-batch-action="remove-all"
          disabled={guard.busyStoring}
          onClick={() => guard.removeAll()}
        >
          Remove all from message
        </button>
        <button
          type="button"
          className="paste-key-btn primary"
          data-batch-action="store-selected"
          disabled={guard.busyStoring || !guard.canStoreAnySelected}
          onClick={() => void guard.storeSelected()}
        >
          Store selected in keychain
        </button>
        <button
          type="button"
          className="paste-key-btn"
          data-batch-action="keep-all"
          disabled={guard.busyStoring}
          onClick={() => guard.keepAll()}
        >
          Keep all as text
        </button>
      </div>

      <div className="paste-key-foot">
        <Shield size={13} aria-hidden />
        <span>Draft persistence paused while secrets are under review</span>
      </div>
    </div>
  );
}
