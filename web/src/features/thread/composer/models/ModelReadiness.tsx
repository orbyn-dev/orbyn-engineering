import { NativeButton } from "../../../../ui/native";
import {
  readinessActionHint,
  readinessSentence,
  readinessStepLabel,
  recheckFailedLine,
  sessionUnverified,
  useEngineReadiness,
} from "../../../../product/engines/readiness";

/**
 * The shared readiness state of one engine inside the model picker: the first failing stage, its
 * sentence and recovery copy, and a Recheck that asks the service for a fresh probe. Renders nothing
 * when all stages are ready, when the service has no record yet, or when the engine already has an
 * existing picker gap row. A failed Recheck keeps the last record and adds its amber line, so a
 * warning is never silently dropped. Frames: picker-readiness, picker-readiness-recheck,
 * picker-readiness-narrow (designs 92818f75).
 */
export function ModelReadiness({ engine }: { engine: string }) {
  const { readiness, loading, error, refresh } = useEngineReadiness(engine);
  if (!readiness || readiness.first_failing_step == null) return null;
  const step = readiness.first_failing_step;
  const unverified = sessionUnverified(readiness);
  const title = unverified ? "Ready · session unverified" : `Not ready · ${readinessStepLabel(step)}`;
  const hint = unverified ? null : readinessActionHint(readiness);
  const sentence = readinessSentence(readiness);
  const failedLine = error ? recheckFailedLine(readiness) : null;
  return (
    <div className="eh-gap model-readiness" role="status" data-step={step} aria-busy={loading || undefined}>
      <span className="eh-gap-text">
        <b>{title}</b>
        <small>{hint && !sentence.includes(hint) ? `${sentence} ${hint}` : sentence}</small>
        {failedLine ? <small className="readiness-error">{failedLine}</small> : null}
      </span>
      <span className="eh-gap-end">
        {loading ? <span className="readiness-spin spin" aria-hidden="true" /> : null}
        {loading ? <span className="sr-only">Rechecking…</span> : null}
        <NativeButton size="sm" busy={loading} onClick={refresh}>Recheck</NativeButton>
      </span>
    </div>
  );
}
