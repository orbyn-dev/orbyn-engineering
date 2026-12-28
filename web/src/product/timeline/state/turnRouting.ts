import type { JsonValue, WireThreadEvent } from "../../../api/types";
import type { RoutingChoice } from "../types";
import { jsonRecord, mutableRuns, type Fold } from "./projectionState";

function identifier(value: JsonValue | undefined): string | undefined {
  return typeof value === "string" && /^[a-zA-Z0-9._:/+-]{1,256}$/.test(value) && !value.includes("://")
    ? value : undefined;
}

function choice(value: JsonValue | undefined): RoutingChoice | null {
  const row = jsonRecord(value);
  if (!row) return null;
  const model = identifier(row.model);
  const effort = identifier(row.effort);
  if ((row.model !== undefined && !model) || (row.effort !== undefined && !effort)) return null;
  return { model, effort };
}

// Core stores the accepted selection and the redacted routing receipt in one batch.
// Older selections alone and unsourced provider usage cannot attest to a route.
export function applyTurnRouting(fold: Fold, wire: WireThreadEvent, previous?: WireThreadEvent) {
  const run = wire.run_id;
  if (!run || wire.thread_id !== fold.threadId || previous?.thread_id !== fold.threadId ||
    previous.run_id !== run || previous.seq + 1 !== wire.seq || previous.event.type !== "CUSTOM" ||
    previous.event.name !== "engine.selection" || wire.event.type !== "CUSTOM") return;
  const span = fold.runs[run];
  const route = jsonRecord(wire.event.value);
  const attempt = route?.attempt;
  if (!span || span.endedAt !== null || (attempt !== 1 && attempt !== 2) ||
    (span.routing?.at(-1)?.attempt ?? 0) >= attempt) return;
  const selected = jsonRecord(previous.event.value);
  const driver = choice(route?.driver);
  const requested = choice(route?.requested);
  // A default Harness route resolves its model only inside the driver.
  const responsesSettings = route?.responses_settings === true ? true : undefined;
  if (!selected || !requested || !driver ||
    (!responsesSettings && !driver.model && !driver.effort && !requested.model && !requested.effort) ||
    (driver.model && selected.model !== driver.model) || (driver.effort && selected.effort !== driver.effort)) return;
  const fallback = route?.fallback === "model_unavailable" ? route.fallback : undefined;
  mutableRuns(fold)[run] = { ...span, routing: [...(span.routing ?? []), { attempt, requested, driver, fallback, responsesSettings }] };
}

// Only a service-attested native Responses start can supply one completed request.
// Driver aliases can be profile-qualified. Keep wire and driver IDs independent.
export function applyResponsesSettings(fold: Fold, wire: WireThreadEvent) {
  const run = wire.run_id;
  if (!run || wire.thread_id !== fold.threadId || wire.event.type !== "CUSTOM") return;
  const span = fold.runs[run];
  const routes = span?.routing;
  const latest = routes?.at(-1);
  const value = jsonRecord(wire.event.value);
  if (!span || span.endedAt !== null || !routes || !latest?.responsesSettings || latest.sent ||
      !value || value.attempt !== latest.attempt) return;
  const sent = choice(value.sent);
  const reported = choice(value.reported);
  if (!sent || !reported || !(sent.model || sent.effort || reported.model || reported.effort)) return;
  mutableRuns(fold)[run] = { ...span, routing: [...routes.slice(0, -1), { ...latest, sent, reported }] };
}
