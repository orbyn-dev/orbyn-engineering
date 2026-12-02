// The Route card for a task whose pinned engine cannot write (Crew Designs frames `acp-status-crew-start-refused` and `-narrow`): the service
// refused the pick with its own sentence and never swapped the engine. Read-only apart from "Choose another engine", which only appears when
// the screen that draws the card has a way to pick one. One column, so the sentences wrap in a narrow window and nothing is cut.
import type { CrewRouteView } from "../../../../generated/CrewRouteView";
import type { EngineStatus } from "../../../../generated/EngineStatus";
import type { RouteRejection } from "../../../../generated/RouteRejection";
import { Button } from "../../../../ui/controls";
import { GUARD_WORKERS } from "./copy";
import { Chip } from "./parts";

/** The refusals of a pinned engine this card draws: the engine cannot be gated, cannot ask, or is reviewer only. */
const WRITE_REFUSALS: readonly RouteRejection["why"][] = ["not_managed", "no_approvals", "missing_capability"];

interface PinnedRefusal {
  /** The service's own sentence for the refusal. */
  message: string;
  /** The engine the person pinned. */
  engine: string;
  rejected: RouteRejection[];
}

/** The refusal of a pinned engine that cannot write, or null for any other routing. */
export function pinnedRefusal(view: CrewRouteView): PinnedRefusal | null {
  if (view.decision) return null;
  const refusal = view.refusal;
  const pinned = refusal?.requested?.engine;
  if (!refusal || !pinned) return null;
  const why = refusal.rejected.find((one) => one.engine === pinned);
  if (!why || !WRITE_REFUSALS.includes(why.why)) return null;
  return { message: refusal.message, engine: pinned, rejected: refusal.rejected };
}

/** Core's sentence when the router refuses a writing pick for an engine Orbyn cannot gate (`crew/filters.rs`). */
const cannotGate = (name: string): string => `${name} can’t be gated by Orbyn, so it can’t write.`;

/** The engine the Kimi line is about: it asks before it acts, so it is missing from the list above it. */
const KIMI = "kimi";

/** The second card: every installed engine the service says Orbyn cannot gate, with the router's sentence for each. Nothing when none. */
function CannotBeGated({ engines }: { engines: readonly EngineStatus[] }) {
  const ungated = engines.filter((engine) => engine.installed && !engine.capabilities.managed);
  const kimi = engines.find((engine) => engine.id === KIMI);
  const kimiAsks = kimi !== undefined && kimi.installed && kimi.capabilities.managed;
  if (ungated.length === 0) return null;
  return (
    <div className="ap-route-col">
      <h5>The service’s sentence for each engine that cannot be gated</h5>
      <ul className="ap-rej">
        {ungated.map((engine) => (
          <li key={engine.id}><b>{engine.name}</b><small>{cannotGate(engine.name)}</small></li>
        ))}
      </ul>
      {kimiAsks ? <p className="ap-muted">{kimi.name} asks before it acts, so it is not refused for a brief that writes.</p> : null}
    </div>
  );
}

/** The pinned engine was refused: why, what was not done, and the way out when the screen has one. */
export function RoutePinnedRefused({ refusal, engines, onChooseEngine }: { refusal: PinnedRefusal; engines?: readonly EngineStatus[]; onChooseEngine?(engine: string): void }) {
  return (
    <section className="ap-route" data-frame="acp-status-crew-start-refused" aria-label="Route">
      <div className="ap-route-head"><b>Why no engine was picked</b><Chip tone="am">Needs you</Chip></div>
      <div className="ap-box ap-box-am" role="alert">
        <h4>The pinned engine can’t take this task</h4>
        <p>{refusal.message}</p>
        <p>Nothing was started. The task keeps its place in Needs you, and Crew does not swap in another engine.</p>
      </div>
      <div className="ap-route-col">
        <h5>Every engine considered, and why not</h5>
        <ul className="ap-rej">
          {refusal.rejected.map((one, at) => (
            <li key={`${at}-${one.engine}`}><b>{one.engine}</b><small>{one.text}</small></li>
          ))}
        </ul>
      </div>
      {engines ? <CannotBeGated engines={engines} /> : null}
      {onChooseEngine ? (
        <div className="ap-route-acts"><Button small onClick={() => onChooseEngine(refusal.engine)}>Choose another engine</Button></div>
      ) : null}
      <p className="ap-muted">{GUARD_WORKERS}</p>
    </section>
  );
}
