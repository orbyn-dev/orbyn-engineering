import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import { api } from "../../../../api/client";
import { isOrbynHarnessEngine } from "../../../../product/engines/harnessModel";
import { useUi } from "../../../../product/state/ui";
import { supportsVoiceFeature } from "../../state/voiceCapabilities";
import { useVoiceStore } from "../../state/voiceStore";
import { useDictationStore } from "../../state/dictationStore";
import { insertSpeech, refineSpeech, replaceSpeech, SMART_DICTATION_TIMEOUT_MS } from "../../state/smartDictation";
import { captureSmartPrefsRevision, readSmartPrefs, resolveSmartChat, resolveSmartModel, watchSmartPrefs, type SmartPrefs } from "../../state/smartDictationPrefs";
import { SpeechReview, SpeechStatus, type ReviewPhase } from "./SpeechReview";

interface Owner {
  id: string;
  project: string | null;
  engine?: string;
  model?: string | null;
  field: RefObject<HTMLTextAreaElement | null>;
  caret: RefObject<number | null>;
  plain?: (text: string) => void;
}

interface Review {
  span: ReturnType<typeof insertSpeech>;
  phase: ReviewPhase;
  suggestion?: string;
}

async function resolveModel(owner: Owner, prefs: SmartPrefs, signal: AbortSignal) {
  const profiles = (await api.listHarnessProfiles(signal)).profiles;
  if (prefs.model) return resolveSmartModel(profiles, prefs, null);
  if (!owner.project || !isOrbynHarnessEngine(owner.engine)) return null;
  const explicit = resolveSmartChat(profiles, owner.model);
  if (explicit) return resolveSmartModel(profiles, prefs, explicit);
  const { effective } = await api.getEffectiveHarnessModel({ project_id: owner.project }, signal);
  return resolveSmartModel(profiles, prefs, resolveSmartChat(profiles, owner.model, effective));
}

export function useSmartDictation(owner: Owner) {
  const { id, project, engine, model, field, caret, plain } = owner;
  const enabled = useVoiceStore(state => state.voiceEnabled);
  const [review, setReview] = useState<Review | null>(null);
  const inflight = useRef<AbortController | null>(null);
  const writing = useRef(false);
  const changed = useRef(false);
  const capture = useRef<{ prefsCurrent: () => boolean; inheritsChat: boolean } | null>(null);
  const selection = useRef<{ start: number; end: number } | null>(null);
  const active = useRef(false);

  useLayoutEffect(() => {
    active.current = true;
    const stop = useDictationStore.subscribe((next, prior) => {
      if (!next.active || prior.active || next.threadId !== id) return;
      // A later opt-in or provider change applies only to the next recording.
      capture.current = project ? {
        prefsCurrent: captureSmartPrefsRevision(project),
        inheritsChat: readSmartPrefs(project).model === null,
      } : null;
      inflight.current?.abort();
      setReview(null);
      const el = field.current;
      selection.current = el ? { start: el.selectionStart, end: el.selectionEnd } : null;
    });
    const watch = useUi.subscribe((next, prior) => {
      if (writing.current || next.drafts[id] === prior.drafts[id]) return;
      changed.current = true;
      selection.current = null;
      if (!next.drafts[id]) inflight.current?.abort();
      setReview(r => !next.drafts[id] || !r ? null :
        r.phase === "pending" || r.phase === "conflict" ? r : null);
    });
    return () => {
      active.current = false;
      const recording = useDictationStore.getState();
      if (recording.threadId === id && (recording.active || recording.error)) recording.cancelDictation();
      stop();
      watch();
      inflight.current?.abort();
      capture.current = null;
      selection.current = null;
    };
  }, [id, project, field]);

  // Final recognition can still hold the previous render's insert callback.
  // Invalidate the shared recording even when the chat switches away and back.
  useLayoutEffect(() => {
    if (capture.current?.inheritsChat) capture.current = null;
  }, [engine, model]);

  useLayoutEffect(() => {
    setReview(null);
    return () => inflight.current?.abort();
  }, [id, project, engine, model, enabled]);

  const current = () => useUi.getState().drafts[id] ?? "";
  const write = (span: Review["span"]) => {
    writing.current = true;
    try {
      caret.current = span.to;
      useUi.getState().setDraft(id, span.value);
    } finally {
      writing.current = false;
    }
  };

  const run = async (span: Review["span"], prefs: SmartPrefs) => {
    const expiresAt = performance.now() + SMART_DICTATION_TIMEOUT_MS;
    inflight.current?.abort();
    if (!project || !prefs.enabled) return;
    const job = new AbortController();
    inflight.current = job;
    const invalidate = () => {
      if (job.signal.aborted) return;
      job.abort();
      setReview(null);
    };
    const watch = watchSmartPrefs(project, invalidate);
    job.signal.addEventListener("abort", watch.dispose, { once: true });
    const stale = () => {
      if (job.signal.aborted) return true;
      if (!watch.current() || !useVoiceStore.getState().voiceEnabled) invalidate();
      return job.signal.aborted;
    };
    let supported = false;
    const expire = () => {
      if (stale()) return;
      job.abort();
      setReview(!supported || changed.current ? null : { span, phase: "timeout" });
    };
    const deadline = setTimeout(expire, Math.ceil(expiresAt - performance.now()));
    const finished = () => {
      if (stale()) return true;
      if (performance.now() < expiresAt) return false;
      expire();
      return true;
    };
    try {
      const status = await api.voiceStatus(job.signal);
      if (finished() || !supportsVoiceFeature(status, "smart_dictation")) return;
      supported = true;
      setReview({ span, phase: "pending" });
      const resolved = await resolveModel(owner, prefs, job.signal);
      if (finished()) return;
      if (JSON.stringify(readSmartPrefs(project)) !== JSON.stringify(prefs)) {
        setReview(null);
        return;
      }
      const result = await refineSpeech(span.original, prefs, resolved, job.signal);
      if (finished()) return;
      if (result.outcome !== "refined") {
        setReview(changed.current ? null : { span, phase: result.outcome === "timeout" ? "timeout" :
          result.outcome === "unchanged" ? "original" : "unavailable" });
        return;
      }
      const corrected = !changed.current && replaceSpeech(span, current(), { suggestion: result.text });
      if (finished()) return;
      if (!corrected) {
        setReview({ span, phase: "conflict", suggestion: result.text });
        return;
      }
      write(corrected);
      setReview({ span: corrected, phase: "review" });
    } catch {
      if (!finished()) setReview(!supported || changed.current ? null : { span, phase: "unavailable" });
    } finally {
      job.signal.removeEventListener("abort", watch.dispose);
      watch.dispose();
      clearTimeout(deadline);
    }
  };

  const insert = (text: string) => {
    if (!active.current || !text.trim()) return;
    const recording = capture.current;
    capture.current = null;
    const prefs = project && recording?.prefsCurrent() ? readSmartPrefs(project) : null;
    if (!useVoiceStore.getState().voiceEnabled || !prefs?.enabled) {
      if (plain) return plain(text);
      const existing = current().trimEnd();
      const next = existing ? existing + " " + text.trim() : text.trim();
      caret.current = next.length;
      useUi.getState().setDraft(id, next);
      field.current?.focus();
      return;
    }
    const range = selection.current;
    selection.current = null;
    const span = insertSpeech(current(), text, range?.start, range?.end);
    changed.current = false;
    write(span);
    field.current?.focus();
    void run(span, prefs);
  };

  const act = (action: "undo" | "discard" | "stop" | "dismiss" | "retry") => {
    if (!review) return;
    inflight.current?.abort();
    setReview(null);
    if (action === "dismiss" || changed.current) return;
    if (action === "retry") {
      if (project) void run(review.span, readSmartPrefs(project));
      return;
    }
    if (action === "stop") {
      setReview({ span: review.span, phase: "original" });
      return;
    }
    const updated = replaceSpeech(review.span, current(), action);
    if (updated) {
      write(updated);
      if (action === "undo") setReview({ span: updated, phase: "original" });
    }
  };

  return {
    insertDictatedTranscript: insert,
    speechReview: enabled && <>
      <SpeechStatus phase={review?.phase} />
      {review && <SpeechReview key={review.phase} field={field} phase={review.phase} original={review.span.original}
        suggestion={review.suggestion} act={act} />}
    </>,
  };
}
