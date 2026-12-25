import { ChevronDown, TriangleAlert } from "lucide-react";
import { useId, useState, type RefObject } from "react";
import { NativeButton } from "../../../../ui/native";
import {
  readinessActionHint,
  readinessSentence,
  recheckFailedLine,
  sessionUnverified,
  useEngineReadiness,
  useEnginesReadiness,
} from "../../../../product/engines/readiness";

/**
 * The shared readiness state of one engine inside the model picker: the first failing stage, its
 * sentence and recovery copy, and a Recheck that asks the service for a fresh probe. Renders nothing
 * when all stages are ready, when the service has no record yet, or when the engine already has an
 * existing picker gap row. A failed Recheck keeps the last record and adds its amber line, so a
 * warning is never silently dropped. Frames: picker-readiness, picker-readiness-recheck,
 * picker-readiness-narrow (designs 92818f75).
 */
export function ModelReadiness({
  engine,
  name,
  beforeRecheck,
  skipInitialLoad,
}: {
  engine: string;
  name: string;
  beforeRecheck?: () => void;
  skipInitialLoad?: boolean;
}) {
  const { readiness, loading, error, refresh } = useEngineReadiness(engine, skipInitialLoad ? { skipInitialLoad: true } : undefined);
  if (!readiness || readiness.first_failing_step == null) return null;
  const step = readiness.first_failing_step;
  const unverified = sessionUnverified(readiness);
  const hint = unverified ? null : readinessActionHint(readiness);
  const sentence = unverified ? "Session start unverified" : readinessSentence(readiness);
  const failedLine = error ? recheckFailedLine(readiness) : null;
  return (
    <div className="eh-gap model-readiness" role="status" aria-label={name} data-step={step} aria-busy={loading || undefined}>
      <span className="eh-gap-text">
        <b>{name}</b>
        <small>{hint && !sentence.includes(hint) ? `${sentence} ${hint}` : sentence}</small>
        {failedLine ? <small className="readiness-error">{failedLine}</small> : null}
      </span>
      <span className="eh-gap-end">
        {loading ? <span className="readiness-spin spin" aria-hidden="true" /> : null}
        {loading ? <span className="sr-only">Rechecking…</span> : null}
        <NativeButton size="sm" aria-label={`Recheck ${name}`} busy={loading} onClick={(event) => {
          // The probe disables this button and can remove the whole row.
          if (event.currentTarget === document.activeElement || event.detail === 0) beforeRecheck?.();
          refresh();
        }}>Recheck</NativeButton>
      </span>
    </div>
  );
}

/**
 * Collapsible provider readiness bar inside ModelPopover: when usable models are available, keeps
 * multi-provider warning cards tucked behind a single compact summary toggle so selectable models
 * stay immediately visible at the top; expanding reveals the full warning cards and Recheck buttons.
 */
export function ModelReadinessSection({
  engines,
  hasUsableModels,
  sectionRef,
  beforeRecheck,
}: {
  engines: readonly { key: string; id: string; name: string }[];
  hasUsableModels: boolean;
  sectionRef: RefObject<HTMLElement | null>;
  beforeRecheck?: () => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const listId = useId();
  const records = useEnginesReadiness(engines.map((entry) => entry.id));
  const failing = engines.filter((entry) => records[entry.id]?.first_failing_step != null);
  if (failing.length === 0) return null;

  const showDetails = expanded || !hasUsableModels;
  const issueLabel = `${failing.length} provider ${failing.length === 1 ? "issue" : "issues"}`;

  return (
    <section ref={sectionRef} className="model-readiness-section" aria-label="Provider readiness">
      {hasUsableModels ? (
        <button
          type="button"
          className="model-readiness-toggle"
          aria-expanded={showDetails}
          aria-controls={listId}
          onClick={() => setExpanded((open) => !open)}
        >
          <TriangleAlert size={13} className="model-readiness-icon" aria-hidden />
          <span className="model-readiness-summary">{issueLabel}</span>
          <span className="model-readiness-action">
            {showDetails ? "Hide" : "Review"}
            <ChevronDown size={13} className="model-readiness-chev" data-open={showDetails || undefined} aria-hidden />
          </span>
        </button>
      ) : null}
      {showDetails ? (
        <div id={listId} className="model-readiness-list">
          {failing.map((entry) => (
            <ModelReadiness key={entry.key} engine={entry.id} name={entry.name} beforeRecheck={beforeRecheck} skipInitialLoad />
          ))}
        </div>
      ) : null}
    </section>
  );
}
