import { NativeButton } from "../../../../ui/native";
import {
  readinessActionHint,
  readinessSentence,
  readinessStepLabel,
  sessionUnverified,
  useEngineReadiness,
} from "../../../../product/engines/readiness";

/**
 * The shared readiness state of one engine inside the model picker: the first failing stage, its
 * sentence and recovery copy, and a Recheck that asks the service for a fresh probe. Renders nothing
 * when all stages are ready or when the service has no record yet. Existing picker gap rows already
 * cover a missing program or a signed-out agent; this adds the stages they do not (models, session start,
 * unconfirmed sign-in).
 */
export function ModelReadiness({ engine }: { engine: string }) {
  const { readiness, loading, error, refresh } = useEngineReadiness(engine);
  if (error || !readiness || readiness.first_failing_step == null) return null;
  const step = readiness.first_failing_step;
  const unverified = sessionUnverified(readiness);
  const title = unverified ? "Ready · session unverified" : `Not ready · ${readinessStepLabel(step)}`;
  const hint = unverified ? null : readinessActionHint(readiness);
  const sentence = readinessSentence(readiness);
  return (
    <div className="eh-gap model-readiness" role="status" data-step={step}>
      <span className="eh-gap-text">
        <b>{title}</b>
        <small>{hint && !sentence.includes(hint) ? `${sentence} ${hint}` : sentence}</small>
      </span>
      <span className="eh-gap-end">
        <NativeButton size="sm" busy={loading} onClick={refresh}>Recheck</NativeButton>
      </span>
    </div>
  );
}
