import type { JsonValue } from "../../api/types";
import type { CounterexampleFindingItem } from "./types";

function record(value: JsonValue | undefined): { [key in string]?: JsonValue } | null {
  if (value === undefined) return null;
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value : null;
}

const CONFIDENCE = new Set(["repeatable", "unstable", "inconclusive"]);

/**
 * Defensively parses a persisted `crew.counterexample_finding` custom event into a timeline item.
 * Only ids and redacted synthetic text are read; malformed payloads are ignored so the plain
 * fallback message stands instead.
 */
export function readCounterexampleFinding(
  value: JsonValue | undefined,
  base: { seq: number; ts: string; runId: string | null },
): CounterexampleFindingItem | null {
  const body = record(value);
  if (!body) return null;
  const str = (key: string): string | null => {
    const v = body[key];
    return typeof v === "string" && v.trim().length > 0 ? v : null;
  };
  const num = (key: string): number | null => {
    const v = body[key];
    return typeof v === "number" && Number.isFinite(v) ? v : null;
  };
  const findingId = str("findingId");
  const projectId = str("projectId");
  const runId = str("runId");
  const title = str("title");
  if (!findingId || !projectId || !runId || !title) return null;
  const confidence = str("confidence");
  return {
    ...base,
    key: `counterexample:${findingId}:${base.seq}`,
    kind: "counterexample_finding",
    findingId,
    digest: str("digest") ?? "",
    projectId,
    scenarioId: str("scenarioId"),
    scenarioVersion: num("scenarioVersion"),
    runId,
    title,
    summary: str("summary") ?? "",
    violation: str("violation"),
    confidence: confidence && CONFIDENCE.has(confidence) ? (confidence as CounterexampleFindingItem["confidence"]) : null,
    reducedSteps: num("reducedSteps"),
    ownerBotId: str("ownerBotId"),
    verifierBotId: str("verifierBotId"),
    fallbackMessageId: str("messageId"),
  };
}
