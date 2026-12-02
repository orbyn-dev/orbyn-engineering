// The Route card for a task whose pinned engine cannot write (Crew Designs frames `acp-status-crew-start-refused` and `-narrow`): the service
// refused the pick with its own sentence and never swapped the engine. Read-only apart from "Choose another engine", which only appears when
// the screen that draws the card has a way to pick one. One column, so the sentences wrap in a narrow window and nothing is cut.
import type { CrewRouteView } from "../../../../generated/CrewRouteView";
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

/** The pinned engine was refused: why, what was not done, and the way out when the screen has one. */
export function RoutePinnedRefused({ refusal, onChooseEngine }: { refusal: PinnedRefusal; onChooseEngine?(engine: string): void }) {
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
      {onChooseEngine ? (
        <div className="ap-route-acts"><Button small onClick={() => onChooseEngine(refusal.engine)}>Choose another engine</Button></div>
      ) : null}
      <p className="ap-muted">{GUARD_WORKERS}</p>
    </section>
  );
}
