import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import {
  buildResolvedPasteText,
  detectApiKeys,
  type CandidateResolution,
  type ProviderHint,
} from "./detectApiKeys";
import {
  loadKeychainDestinations,
  pickDefaultDestination,
  storeCandidateInKeychain,
  type KeychainDestination,
} from "./keychainDestinations";

export interface PasteCandidateState {
  id: string;
  providerHint: ProviderHint;
  label: string;
  masked: string;
  line: number;
  start: number;
  end: number;
  raw: string;
  resolution: CandidateResolution;
  destinationId: string;
  overwriteConfirmed: boolean;
  storing: boolean;
  failureReason: string | null;
}

export interface PasteStoreSummary {
  attempted: number;
  stored: number;
  failed: Array<{ id: string; masked: string; reason: string }>;
}

export interface PasteCommitPayload {
  text: string;
  selectionStart: number;
  selectionEnd: number;
  asAttachment: boolean;
}

interface PendingPasteSession {
  draftAtPaste: string | undefined;
  rawText: string;
  selectionStart: number;
  selectionEnd: number;
  asAttachment: boolean;
  candidates: PasteCandidateState[];
}

export interface PasteKeyGuardController {
  hasPending: boolean;
  pendingCandidates: PasteCandidateState[];
  totalDetected: number;
  destinations: KeychainDestination[];
  destinationsLoading: boolean;
  destinationsError: string | null;
  storeSummary: PasteStoreSummary | null;
  notice: string | null;
  busyStoring: boolean;
  canStoreAnySelected: boolean;
  inspectPaste(
    text: string,
    meta: { selectionStart: number; selectionEnd: number; asAttachment: boolean },
  ): boolean;
  setDestination(candidateId: string, destinationId: string): void;
  setOverwriteConfirmed(candidateId: string, confirmed: boolean): void;
  removeCandidate(candidateId: string): void;
  keepCandidate(candidateId: string): void;
  storeCandidate(candidateId: string): Promise<void>;
  removeAll(): void;
  keepAll(): void;
  storeSelected(): Promise<void>;
  retryFailed(): Promise<void>;
  removeRemaining(): void;
}

export function usePasteKeyGuard({
  scopeKey,
  fieldRef,
  onCommit,
}: {
  scopeKey: string;
  fieldRef: RefObject<HTMLTextAreaElement | null>;
  onCommit: (payload: PasteCommitPayload) => void;
}): PasteKeyGuardController {
  const [session, setSession] = useState<PendingPasteSession | null>(null);
  const [destinations, setDestinations] = useState<KeychainDestination[]>([]);
  const [destinationsLoading, setDestinationsLoading] = useState(false);
  const [destinationsError, setDestinationsError] = useState<string | null>(null);
  const [storeSummary, setStoreSummary] = useState<PasteStoreSummary | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const sessionRef = useRef<PendingPasteSession | null>(null);
  const destinationsRef = useRef<KeychainDestination[]>([]);
  const onCommitRef = useRef(onCommit);
  const abortRef = useRef<AbortController | null>(null);
  const sessionEpochRef = useRef(0);

  sessionRef.current = session;
  destinationsRef.current = destinations;
  onCommitRef.current = onCommit;

  // Discard any unreviewed in-memory secrets and invalidate in-flight async writes on thread switch or unmount.
  useEffect(() => {
    sessionEpochRef.current += 1;
    abortRef.current?.abort();
    abortRef.current = null;
    sessionRef.current = null;
    setSession(null);
    setStoreSummary(null);
    setNotice(null);
    return () => {
      sessionEpochRef.current += 1;
      abortRef.current?.abort();
      abortRef.current = null;
      sessionRef.current = null;
    };
  }, [scopeKey]);

  const restoreFocus = useCallback(() => {
    queueMicrotask(() => {
      const el = fieldRef.current;
      if (el && el.isConnected) el.focus();
    });
  }, [fieldRef]);

  const finalizeIfComplete = useCallback(
    (next: PendingPasteSession | null) => {
      if (!next) return;
      const remaining = next.candidates.some((item) => item.resolution === "pending");
      if (remaining) {
        sessionRef.current = next;
        setSession(next);
        return;
      }
      sessionEpochRef.current += 1;
      const resolvedText = buildResolvedPasteText(next.rawText, next.candidates);
      sessionRef.current = null;
      setSession(null);
      setStoreSummary(null);
      setNotice(null);
      // Only the original draft may have its selected text replaced.
      const field = fieldRef.current;
      const unchanged = field && field.value === next.draftAtPaste;
      const caret = field?.selectionDirection === "backward" ? field.selectionStart : field?.selectionEnd;
      const insertAt = caret ?? next.selectionStart;
      onCommitRef.current({
        text: resolvedText,
        selectionStart: unchanged ? next.selectionStart : insertAt,
        selectionEnd: unchanged ? next.selectionEnd : insertAt,
        asAttachment: next.asAttachment,
      });
      restoreFocus();
    },
    [fieldRef, restoreFocus],
  );

  const refreshDestinations = useCallback((expectedEpoch: number) => {
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    setDestinationsLoading(true);
    setDestinationsError(null);
    void loadKeychainDestinations(controller.signal).then(({ destinations: loaded, error }) => {
      if (controller.signal.aborted || expectedEpoch !== sessionEpochRef.current) return;
      destinationsRef.current = loaded;
      setDestinations(loaded);
      setDestinationsError(error);
      setDestinationsLoading(false);
      setSession((current) => {
        if (!current) return null;
        const updated: PendingPasteSession = {
          ...current,
          candidates: current.candidates.map((cand) => {
            if (cand.resolution !== "pending") return cand;
            const stillValid = loaded.some((dest) => dest.id === cand.destinationId);
            if (stillValid) return cand;
            return {
              ...cand,
              destinationId: pickDefaultDestination(loaded, cand.providerHint),
              overwriteConfirmed: false,
            };
          }),
        };
        sessionRef.current = updated;
        return updated;
      });
    });
  }, []);

  const inspectPaste = useCallback(
    (
      text: string,
      meta: { selectionStart: number; selectionEnd: number; asAttachment: boolean },
    ): boolean => {
      const detected = detectApiKeys(text);
      if (detected.length === 0) return false;

      // Never overwrite an active review session when another secret-bearing paste arrives.
      if (sessionRef.current?.candidates.some((cand) => cand.resolution === "pending")) {
        setNotice("Resolve the current pasted keys before pasting more credentials.");
        return true;
      }

      sessionEpochRef.current += 1;
      const epoch = sessionEpochRef.current;
      const currentDestinations = destinationsRef.current;
      const candidates: PasteCandidateState[] = detected.map((item) => ({
        ...item,
        resolution: "pending",
        destinationId: pickDefaultDestination(currentDestinations, item.providerHint),
        overwriteConfirmed: false,
        storing: false,
        failureReason: null,
      }));

      const nextSession: PendingPasteSession = {
        draftAtPaste: fieldRef.current?.value,
        rawText: text,
        selectionStart: meta.selectionStart,
        selectionEnd: meta.selectionEnd,
        asAttachment: meta.asAttachment,
        candidates,
      };
      sessionRef.current = nextSession;
      setSession(nextSession);
      setStoreSummary(null);
      setNotice(null);
      refreshDestinations(epoch);
      return true;
    },
    [fieldRef, refreshDestinations],
  );

  const setDestination = useCallback((candidateId: string, destinationId: string) => {
    setNotice(null);
    setSession((current) => {
      if (!current) return null;
      const next: PendingPasteSession = {
        ...current,
        candidates: current.candidates.map((cand) =>
          cand.id === candidateId
            ? { ...cand, destinationId, overwriteConfirmed: false, failureReason: null }
            : cand,
        ),
      };
      sessionRef.current = next;
      return next;
    });
  }, []);

  const setOverwriteConfirmed = useCallback((candidateId: string, confirmed: boolean) => {
    setNotice(null);
    setSession((current) => {
      if (!current) return null;
      const next: PendingPasteSession = {
        ...current,
        candidates: current.candidates.map((cand) =>
          cand.id === candidateId ? { ...cand, overwriteConfirmed: confirmed } : cand,
        ),
      };
      sessionRef.current = next;
      return next;
    });
  }, []);

  const resolveCandidates = useCallback(
    (ids: ReadonlySet<string>, resolution: "removed" | "kept") => {
      const current = sessionRef.current;
      if (!current) return;
      setNotice(null);
      const next: PendingPasteSession = {
        ...current,
        candidates: current.candidates.map((cand) =>
          ids.has(cand.id) && cand.resolution === "pending"
            ? {
                ...cand,
                resolution,
                raw: resolution === "removed" ? "" : cand.raw,
                failureReason: null,
              }
            : cand,
        ),
      };
      setStoreSummary((prev) => {
        if (!prev) return null;
        const remainingFailed = prev.failed.filter((entry) => !ids.has(entry.id));
        return remainingFailed.length > 0 ? { ...prev, failed: remainingFailed } : null;
      });
      finalizeIfComplete(next);
    },
    [finalizeIfComplete],
  );

  const removeCandidate = useCallback(
    (candidateId: string) => resolveCandidates(new Set([candidateId]), "removed"),
    [resolveCandidates],
  );

  const keepCandidate = useCallback(
    (candidateId: string) => resolveCandidates(new Set([candidateId]), "kept"),
    [resolveCandidates],
  );

  const removeAll = useCallback(() => {
    const current = sessionRef.current;
    if (!current) return;
    resolveCandidates(
      new Set(current.candidates.filter((c) => c.resolution === "pending").map((c) => c.id)),
      "removed",
    );
  }, [resolveCandidates]);

  const keepAll = useCallback(() => {
    const current = sessionRef.current;
    if (!current) return;
    resolveCandidates(
      new Set(current.candidates.filter((c) => c.resolution === "pending").map((c) => c.id)),
      "kept",
    );
  }, [resolveCandidates]);

  const canStoreCandidate = useCallback(
    (cand: PasteCandidateState, destList: readonly KeychainDestination[]): boolean => {
      if (cand.resolution !== "pending" || cand.storing || !cand.destinationId) return false;
      const dest = destList.find((item) => item.id === cand.destinationId);
      if (!dest) return false;
      if (dest.hasExistingKey && !cand.overwriteConfirmed) return false;
      return true;
    },
    [],
  );

  const runStoreBatch = useCallback(
    async (candidateIds: readonly string[]) => {
      const initial = sessionRef.current;
      if (!initial || candidateIds.length === 0) return;

      const epoch = sessionEpochRef.current;
      const idSet = new Set(candidateIds);
      const targets = initial.candidates.filter(
        (cand) => idSet.has(cand.id) && canStoreCandidate(cand, destinationsRef.current),
      );
      if (targets.length === 0) return;

      setNotice(null);
      const targetIds = new Set(targets.map((c) => c.id));
      const marking: PendingPasteSession = {
        ...initial,
        candidates: initial.candidates.map((cand) =>
          targetIds.has(cand.id) ? { ...cand, storing: true, failureReason: null } : cand,
        ),
      };
      sessionRef.current = marking;
      setSession(marking);

      let attemptedCount = 0;
      let storedCount = 0;
      const failed: Array<{ id: string; masked: string; reason: string }> = [];
      const skippedOverwrite: string[] = [];

      for (const target of targets) {
        if (epoch !== sessionEpochRef.current || !sessionRef.current) return;

        // Re-check against live destination state so a prior write in the same batch cannot be silently overwritten.
        const liveCandidate = sessionRef.current.candidates.find((cand) => cand.id === target.id);
        if (!liveCandidate || liveCandidate.resolution !== "pending") continue;
        const liveDest = destinationsRef.current.find((dest) => dest.id === liveCandidate.destinationId);
        if (!liveDest || (liveDest.hasExistingKey && !liveCandidate.overwriteConfirmed)) {
          skippedOverwrite.push(
            liveDest
              ? `${liveCandidate.masked} (${liveDest.label})`
              : liveCandidate.masked,
          );
          const clearedSession: PendingPasteSession = {
            ...sessionRef.current,
            candidates: sessionRef.current.candidates.map((cand) =>
              cand.id === target.id ? { ...cand, storing: false } : cand,
            ),
          };
          sessionRef.current = clearedSession;
          setSession(clearedSession);
          continue;
        }

        attemptedCount += 1;
        const outcome = await storeCandidateInKeychain(liveCandidate.destinationId, liveCandidate.raw);
        if (epoch !== sessionEpochRef.current || !sessionRef.current) return;
        const live = sessionRef.current;

        if (outcome.ok) {
          storedCount += 1;
          const updatedDest = outcome.updated;
          const nextDests = destinationsRef.current.map((dest) =>
            dest.id === updatedDest.id ? updatedDest : dest,
          );
          destinationsRef.current = nextDests;
          setDestinations(nextDests);

          const updatedSession: PendingPasteSession = {
            ...live,
            candidates: live.candidates.map((cand) =>
              cand.id === target.id
                ? {
                    ...cand,
                    resolution: "stored",
                    raw: "",
                    storing: false,
                    failureReason: null,
                  }
                : cand,
            ),
          };
          sessionRef.current = updatedSession;
          setSession(updatedSession);
        } else {
          failed.push({ id: target.id, masked: target.masked, reason: outcome.reason });
          const updatedSession: PendingPasteSession = {
            ...live,
            candidates: live.candidates.map((cand) =>
              cand.id === target.id
                ? { ...cand, storing: false, failureReason: outcome.reason }
                : cand,
            ),
          };
          sessionRef.current = updatedSession;
          setSession(updatedSession);
        }
      }

      if (epoch !== sessionEpochRef.current) return;

      if (skippedOverwrite.length > 0) {
        setNotice(
          `Skipped overwriting an existing keychain secret for ${skippedOverwrite.join(", ")}. Confirm overwrite or choose another destination.`,
        );
      }

      if (failed.length > 0) {
        setStoreSummary({
          attempted: attemptedCount,
          stored: storedCount,
          failed,
        });
      } else {
        setStoreSummary(null);
      }

      finalizeIfComplete(sessionRef.current);
    },
    [canStoreCandidate, finalizeIfComplete],
  );

  const storeCandidate = useCallback(
    async (candidateId: string) => {
      await runStoreBatch([candidateId]);
    },
    [runStoreBatch],
  );

  const storeSelected = useCallback(async () => {
    const current = sessionRef.current;
    if (!current) return;
    const readyIds = current.candidates
      .filter((cand) => canStoreCandidate(cand, destinationsRef.current))
      .map((cand) => cand.id);
    await runStoreBatch(readyIds);
  }, [canStoreCandidate, runStoreBatch]);

  const retryFailed = useCallback(async () => {
    const current = sessionRef.current;
    if (!current) return;
    const failedIds = current.candidates
      .filter((cand) => cand.resolution === "pending" && cand.failureReason !== null)
      .map((cand) => cand.id);
    await runStoreBatch(failedIds);
  }, [runStoreBatch]);

  const pendingCandidates = useMemo(
    () => (session ? session.candidates.filter((cand) => cand.resolution === "pending") : []),
    [session],
  );

  const busyStoring = useMemo(
    () => pendingCandidates.some((cand) => cand.storing),
    [pendingCandidates],
  );

  const canStoreAnySelected = useMemo(
    () => pendingCandidates.some((cand) => canStoreCandidate(cand, destinations)),
    [pendingCandidates, canStoreCandidate, destinations],
  );

  return {
    hasPending: pendingCandidates.length > 0,
    pendingCandidates,
    totalDetected: session?.candidates.length ?? 0,
    destinations,
    destinationsLoading,
    destinationsError,
    storeSummary,
    notice,
    busyStoring,
    canStoreAnySelected,
    inspectPaste,
    setDestination,
    setOverwriteConfirmed,
    removeCandidate,
    keepCandidate,
    storeCandidate,
    removeAll,
    keepAll,
    storeSelected,
    retryFailed,
    removeRemaining: removeAll,
  };
}
