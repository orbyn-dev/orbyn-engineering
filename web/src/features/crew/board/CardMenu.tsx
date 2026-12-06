import { Ellipsis } from "lucide-react";
import { useRef, useState } from "react";
import type { FlowCard } from "../../../generated/FlowCard";
import { Menu, type MenuItem } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { ReassignPicker } from "./ReassignPicker";
import type { Can } from "../writes/TaskWrite";

const AFTER = "Planned";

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
 * What the card's menu draws. Cancel and Re-run checks are drawn only for a task they could apply to (the card's advisory flags: the
 * service decides) and, chosen, open a confirm first. The rest are target design: Planned, and inert.
 */
/**
 * Reassign is the keyboard and menu way to the drop on an engine chip: only a task that could not start moves. It is one item that
 * opens the writer picker (frame acp-status-crew-writer-picker); the picked engine then opens the confirm. The service decides (409
 * when the engine may not run it).
 */
function reassignItems(card: Pick<FlowCard, "could_not_start" | "engine">, pick: () => void, engines: string[]): MenuItem[] {
  if (!card.could_not_start) return [inert("Reassign engine", "Only a task that could not start")];
  if (engines.every((one) => one === card.engine)) return [inert("Reassign engine", "No other engine is listed")];
  return [{ label: "Reassign engine", onSelect: pick }];
}

export function cardItems(
  card: Pick<FlowCard, "can_cancel" | "can_rerun" | "state" | "could_not_start" | "engine">,
  actions: { can(kind: "cancel" | "rerun"): Can; ask(kind: "cancel" | "rerun"): void; reassign(engine: string): void },
  engines: string[] = [],
  pick: () => void = () => {},
  addReviewer?: () => void,
): MenuItem[] {
  return [
    ...(card.can_cancel ? [write("Cancel", actions.can("cancel"), () => actions.ask("cancel"))] : []),
    ...(card.can_rerun ? [write("Re-run checks", actions.can("rerun"), () => actions.ask("rerun"))] : []),
    ...reassignItems(card, pick, engines),
    inert("Message into a lane", AFTER),
    addReviewer ? { label: "Add reviewer lane", onSelect: addReviewer } : inert("Add reviewer lane", AFTER),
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
      <Presence>{at ? <Menu x={at.x} y={at.y} label="Task actions" items={cardItems(card, actions, engines, () => setPicking(true), onAddReviewer)} onClose={() => setAt(null)} /> : null}</Presence>
      {picking ? (
        <ReassignPicker
          name={card.name}
          current={card.engine ?? null}
          engines={engines}
          onClose={() => setPicking(false)}
          onPick={(engine) => {
            setPicking(false);
            actions.reassign(engine);
          }}
        />
      ) : null}
    </>
  );
}
