import { api } from "../../../api/client";
import type { VoiceRefineOutcome } from "../../../generated/VoiceRefineOutcome";
import type { SmartPrefs, resolveSmartModel } from "./smartDictationPrefs";

export const SMART_DICTATION_TIMEOUT_MS = 3000;

type Model = ReturnType<typeof resolveSmartModel>;
type Result = { outcome: VoiceRefineOutcome; text: string };

export async function refineSpeech(
  text: string,
  prefs: SmartPrefs,
  model: Model,
  signal: AbortSignal,
): Promise<Result> {
  const expiresAt = performance.now() + SMART_DICTATION_TIMEOUT_MS;
  const fallback: Result = { outcome: "unavailable", text };
  if (!prefs.enabled || signal.aborted || !text.trim() || !model ||
    (prefs.model && (prefs.model.profileId !== model.profileId || prefs.model.modelId !== model.modelId)) ||
    (!model.local && (prefs.consent !== model.consentKey || !navigator.onLine))) return fallback;

  const controller = new AbortController();
  let timedOut = false;
  const cancel = () => controller.abort();
  signal.addEventListener("abort", cancel, { once: true });
  const timer = setTimeout(() => { timedOut = true; cancel(); }, Math.ceil(expiresAt - performance.now()));
  try {
    const cancelled = new Promise<null>(resolve => {
      controller.signal.addEventListener("abort", () => resolve(null), { once: true });
    });
    const result = await Promise.race([cancelled, api.voiceRefine({
      text, level: prefs.level, profile_id: model.profileId, profile_revision: model.revision,
      model_id: model.modelId, allow_remote: !model.local, glossary: prefs.glossary,
    }, controller.signal)]);
    if (signal.aborted) return fallback;
    if (timedOut || performance.now() >= expiresAt) return { outcome: "timeout", text };
    if (!result) return fallback;
    if (result.outcome === "refined" && typeof result.text === "string" && result.text.trim()) {
      return { outcome: "refined", text: result.text };
    }
    switch (result.outcome) {
      case "unchanged":
      case "timeout":
      case "unsafe":
        return { outcome: result.outcome, text };
      default:
        return fallback;
    }
  } catch {
    return fallback;
  } finally {
    clearTimeout(timer);
    signal.removeEventListener("abort", cancel);
  }
}

interface SpeechSpan {
  value: string;
  original: string;
  from: number;
  to: number;
  prior: string;
  prefix: string;
  suffix: string;
}

export function insertSpeech(before: string, transcript: string, start = before.length, end = start): SpeechSpan {
  const from = Math.max(0, Math.min(start, before.length));
  const until = Math.max(from, Math.min(end, before.length));
  const original = transcript.trim();
  const left = before.slice(0, from);
  const right = before.slice(until);
  const prefix = /\S$/u.test(left) && !/^[,.;:!?]/u.test(original) ? " " : "";
  const suffix = /^[^\s,.;:!?]/u.test(right) ? " " : "";
  const inserted = prefix + original + suffix;
  return {
    value: left + inserted + right, original, from, to: from + inserted.length,
    prior: before.slice(from, until), prefix, suffix,
  };
}

// The owner must also invalidate the recording on navigation, cancellation
// and revision change, including edits reverted to the exact previous value.
export function replaceSpeech(
  span: SpeechSpan,
  current: string,
  choice: "undo" | "discard" | { suggestion: string },
): SpeechSpan | null {
  if (current !== span.value) return null;
  const replacement = choice === "discard" ? span.prior :
    span.prefix + (choice === "undo" ? span.original : choice.suggestion) + span.suffix;
  return {
    ...span, to: span.from + replacement.length,
    value: current.slice(0, span.from) + replacement + current.slice(span.to),
  };
}
