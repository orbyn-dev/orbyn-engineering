import { Ellipsis } from "lucide-react";
import { useRef, useState } from "react";
import type { FlowCard } from "../../../generated/FlowCard";
import { useConnection } from "../../../product/state/connection";
import { Menu, type MenuItem } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { ReassignPicker } from "./ReassignPicker";
import type { Can } from "../writes/TaskWrite";

const AFTER = "Planned";
const FINAL_STATES = new Set(["passed", "stopped", "cancelled"]);

const inert = (label: string, note: string): MenuItem => ({
  label,
  disabled: true,
  title: `${label}: ${note}`,
  content: (
    <>
      {label} <span className="bd-note">{note}</span>
    </>
  ),
});

/** Cancel and Re-run checks, as the card's flags and the write state allow them. `ask` opens the confirm; nothing is sent by it. */
function write(label: string, can: Can, ask: () => void): MenuItem {
  if (can.enabled) return { label, onSelect: ask };
  return can.why ? inert(label, can.why) : inert(label, "Not available for this task");
}

/**
 * Reassign is the keyboard and menu way to reassign a task to another engine (either a task that could not start, or an active
 * non-final task). It opens the writer picker (frame acp-status-crew-writer-picker); the picked engine then opens a single confirm.
 * The service decides (409 when the task has ended or the engine cannot run it).
 */
function reassignItems(
  card: Pick<FlowCard, "state" | "could_not_start" | "engine"> & { can_reassign?: boolean },
  actions: { can(kind: "cancel" | "rerun"): Can; reassign(engine: string, active?: boolean): void },
  pick: () => void,
  engines: string[],
  remote: boolean,
): MenuItem[] {
  if (remote || actions.can("cancel").why === "Not available from another computer") {
    return [inert("Reassign engine", "Not available from another computer")];
  }
  if (!(card.could_not_start || card.can_reassign)) {
    const note = FINAL_STATES.has(card.state) ? "Task has already finished" : "Not available for this task";
    return [inert("Reassign engine", note)];
  }
  if (actions.can("cancel").why === "Waiting for the answer") {
    return [inert("Reassign engine", "Waiting for the answer")];
  }
  if (engines.every((one) => one === card.engine)) {
    return [inert("Reassign engine", "No other engine is listed")];
  }
  return [{ label: "Reassign engine", onSelect: pick }];
}

function addReviewerItems(
  card: Pick<FlowCard, "state" | "could_not_start">,
  actions: { can(kind: "cancel" | "rerun"): Can },
  addReviewer: (() => void) | undefined,
  remote: boolean,
): MenuItem[] {
  if (!addReviewer) return [inert("Add reviewer lane", AFTER)];
  if (remote || actions.can("cancel").why === "Not available from another computer") {
    return [inert("Add reviewer lane", "Not available from another computer")];
  }
  if (card.could_not_start || card.state === "stopped" || card.state === "cancelled") {
    return [inert("Add reviewer lane", "Task has already ended")];
  }
  if (actions.can("cancel").why === "Waiting for the answer") {
    return [inert("Add reviewer lane", "Waiting for the answer")];
  }
  return [{ label: "Add reviewer lane", onSelect: addReviewer }];
}

export function cardItems(
  card: Pick<FlowCard, "can_cancel" | "can_rerun" | "state" | "could_not_start" | "engine"> & { can_reassign?: boolean },
  actions: { can(kind: "cancel" | "rerun"): Can; ask(kind: "cancel" | "rerun"): void; reassign(engine: string, active?: boolean): void },
  engines: string[] = [],
  pick: () => void = () => {},
  addReviewer?: () => void,
  remote = false,
): MenuItem[] {
  return [
    ...(card.can_cancel ? [write("Cancel", actions.can("cancel"), () => actions.ask("cancel"))] : []),
    ...(card.can_rerun ? [write("Re-run checks", actions.can("rerun"), () => actions.ask("rerun"))] : []),
    ...reassignItems(card, actions, pick, engines, remote),
    inert("Message into a lane", AFTER),
    ...addReviewerItems(card, actions, addReviewer, remote),
    ...(card.state === "needs_person" ? [inert("Answer a worker’s question", AFTER)] : []),
    inert("Propose a check", AFTER),
  ];
}

export function CardMenu({
  card,
  actions,
  engines,
  onAddReviewer,
}: {
  card: FlowCard;
  actions: Parameters<typeof cardItems>[1];
  engines: string[];
  onAddReviewer?: () => void;
}) {
  const remote = useConnection((state) => state.remote);
  const button = useRef<HTMLButtonElement>(null);
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  const [picking, setPicking] = useState(false);
  return (
    <>
      <button
        ref={button}
        type="button"
        className="bd-more"
        aria-label={`Actions for ${card.name || "this task"}`}
        aria-haspopup="menu"
        aria-expanded={at !== null}
        onClick={() => {
          const box = button.current?.getBoundingClientRect();
          setAt(at ? null : { x: box?.left ?? 0, y: (box?.bottom ?? 0) + 4 });
        }}
      >
        <Ellipsis size={14} aria-hidden />
      </button>
      <Presence>
        {at ? (
          <Menu
            x={at.x}
            y={at.y}
            label="Task actions"
            items={cardItems(card, actions, engines, () => setPicking(true), onAddReviewer, remote)}
            onClose={() => setAt(null)}
          />
        ) : null}
      </Presence>
      {picking ? (
        <ReassignPicker
          name={card.name}
          current={card.engine ?? null}
          engines={engines}
          onClose={() => setPicking(false)}
          onPick={(engine) => {
            setPicking(false);
            actions.reassign(engine, !card.could_not_start);
          }}
        />
      ) : null}
    </>
  );
}
