import { Info } from "lucide-react";
import { useState } from "react";
import type { CapacityState } from "../../../../generated/CapacityState";
import { navigate } from "../../../../product/state/route";
import { Button } from "../../../../ui/controls";
import { changes } from "../../capacity/live/model";
import { capacityBannerOf, dismissedResumedAt, dismissResumedAt, type CapacityBanner as BannerState } from "./capacityBannerModel";

/** Unix seconds as the viewer's own clock, 24 h: "16:48". */
const timeOf = (unix: number) => new Date(unix * 1000).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });

function Over({
  banner,
  surface,
  onOpenOldest,
}: {
  banner: Extract<BannerState, { kind: "over" }>;
  surface: "review" | "board";
  onOpenOldest?: () => void;
}) {
  if (surface === "board") {
    return (
      <>
        <span>
          <b>New low-priority starts are paused: your review queue is over its limit.</b>
          {` ${changes(banner.waiting)} ${banner.waiting === 1 ? "is" : "are"} waiting; your limit is ${banner.limit}.`}
        </span>
        <span className="crew-bn-acts">
          <Button small onClick={() => navigate({ name: "crew", tab: "review" })}>
            Open the Review queue
          </Button>
        </span>
      </>
    );
  }
  return (
    <>
      <span>
        <b>New low-priority starts are paused: your review queue is over its limit.</b>
        {` ${changes(banner.waiting)} ${banner.waiting === 1 ? "is" : "are"} waiting for your review and your limit is ${banner.limit}. Running work carries on, and tasks you start and High-priority work are not paused.`}
      </span>
      <span className="crew-bn-acts">
        <Button small onClick={() => navigate({ name: "settings", section: "crew", crewPage: "capacity" })}>
          Change the limit
        </Button>
        {onOpenOldest ? (
          <Button small tone="primary" onClick={onOpenOldest}>
            Open the oldest
          </Button>
        ) : null}
      </span>
    </>
  );
}

function Resumed({
  banner,
  surface,
  onDismiss,
}: {
  banner: Extract<BannerState, { kind: "resumed" }>;
  surface: "review" | "board";
  onDismiss(): void;
}) {
  const limit = banner.waiting === banner.limit ? "at" : "under";
  return (
    <>
      <span>
        <b>New low-priority starts have resumed.</b>
        {` ${changes(banner.waiting)} ${banner.waiting === 1 ? "is" : "are"} waiting for your review, ${limit} your limit of ${banner.limit}. ${banner.began} paused ${banner.began === 1 ? "task" : "tasks"} began at ${timeOf(banner.at)}.`}
      </span>
      <span className="crew-bn-acts">
        <Button small onClick={() => navigate({ name: "crew", tab: surface === "board" ? "review" : "board" })}>
          {surface === "board" ? "Open the Review queue" : "Open the Board"}
        </Button>
        <Button small tone="quiet" onClick={onDismiss}>
          Dismiss
        </Button>
      </span>
    </>
  );
}

/**
 * The capacity state's one banner above the Review queue or the Board, or nothing when the read has nothing to say.
 * A resumed banner can be dismissed for the one resume it describes; the over banner cannot. It sends no write.
 */
export function CapacityBanner({
  state,
  surface = "review",
  onOpenOldest,
}: {
  state: CapacityState;
  surface?: "review" | "board";
  onOpenOldest?: () => void;
}) {
  const [dismissedAt, setDismissedAt] = useState<number | null>(dismissedResumedAt);
  const banner = capacityBannerOf(state);
  if (!banner) return null;
  if (banner.kind === "resumed" && dismissedAt === banner.at) return null;
  const dismiss = (at: number) => {
    setDismissedAt(at);
    dismissResumedAt(at);
  };
  return (
    <div className="crew-bn crew-bn-plain" role="status">
      <Info size={14} aria-hidden />
      {banner.kind === "over" ? (
        <Over banner={banner} surface={surface} onOpenOldest={onOpenOldest} />
      ) : (
        <Resumed banner={banner} surface={surface} onDismiss={() => dismiss(banner.at)} />
      )}
    </div>
  );
}
