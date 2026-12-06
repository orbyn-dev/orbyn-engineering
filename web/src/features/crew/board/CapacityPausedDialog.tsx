import type { HeldStart } from "../../../generated/HeldStart";
import { navigate } from "../../../product/state/route";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { momentOf } from "../capacity/live/model";

const KIND_LABEL: Record<HeldStart["kind"], string> = {
  comment_fix: "Comment fix",
  review_fix: "Review fix",
  escape_check: "Escape check",
  background: "Background crew",
  unknown: "Crew start",
};

export function heldKindLabel(kind: HeldStart["kind"]): string {
  return KIND_LABEL[kind];
}

export function pausedClock(unix: number): string {
  return new Date(unix * 1000).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
}

/** Detail dialog for one Crew-started trigger held back because the review queue is over its limit. Read-only; no unbacked start button. */
export function CapacityPausedDialog({
  item,
  rank,
  onClose,
}: {
  item: HeldStart;
  rank: number;
  onClose: () => void;
}) {
  return (
    <Dialog
      title="Waiting for capacity"
      className="rp-dialog"
      onClose={onClose}
      footer={
        <>
          <Button
            onClick={() => {
              onClose();
              navigate({ name: "settings", section: "crew", crewPage: "capacity" });
            }}
          >
            Change the limit
          </Button>
          <Button
            tone="primary"
            onClick={() => {
              onClose();
              navigate({ name: "crew", tab: "review" });
            }}
          >
            Open the Review queue
          </Button>
        </>
      }
    >
      <p className="rp-sub">
        New low-priority Crew starts stay paused while your review queue is over its limit. Nothing here runs on a background timer; the trigger starts on its next pass once waiting merges are at or under the limit.
      </p>
      <dl className="bd-paused-kv">
        <dt>Kind</dt>
        <dd>{heldKindLabel(item.kind)}</dd>
        <dt>Queue position</dt>
        <dd>{`#${rank} (FIFO)`}</dd>
        <dt>Waiting vs limit</dt>
        <dd>{`${item.waiting} waiting · limit ${item.limit}`}</dd>
        <dt>First seen</dt>
        <dd>{momentOf(item.first_seen_unix)}</dd>
        <dt>Last seen</dt>
        <dd>{momentOf(item.last_seen_unix)}</dd>
      </dl>
    </Dialog>
  );
}
