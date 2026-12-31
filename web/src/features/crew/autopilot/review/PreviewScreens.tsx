import "../../shared/design.css";
import "./review.css";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { BatchScreen } from "./Batch";
import { DigestScreen } from "./Digest";
import { ForecastScreen, MergeQueueEmptyScreen, MergeQueueScreen } from "./MergeQueue";
import { CrewPanel } from "./Panel";
import { ReviewItemScreen } from "./ReviewItem";
import { ReviewQueueScreen, queueCounts, type QueueFocusRequest } from "./ReviewQueue";
import {
  RiskBoardScreen,
  RiskDemotedScreen,
  RiskHighFullScreen,
  RiskHighOnScreen,
  RiskPopoverScreen,
  RiskRaisedScreen,
  RiskReasonsScreen,
} from "./Risk";
import type { ReviewFrameId } from "./names";
import type { QueueData, QueueEntry } from "./model";
import { watchAsks, watchBisecting, watchBroke, watchFlaky, watchReverted, digestDaily, digestQuiet } from "./sampleWatch";
import { forecast, mergeItem, mergeItemWithDependents, mergeQueue, mergeQueueRemoved, sampleMergeItemFor } from "./sampleMerge";
import {
  batch,
  batchFour,
  queue,
  queueDemoted,
  queueEmpty,
  queueOverdue,
  queueOverdueHigh,
  queuePromoted,
  queueReverted,
} from "./sampleQueue";
import { WatchScreen } from "./Watch";
import { FlowAfterMergeScreen } from "./FlowAfterMerge";

const QUEUE_FRAMES = new Set<ReviewFrameId>([
  "review-queue",
  "review-empty",
  "review-overdue",
  "review-overdue-high",
  "review-reverted",
  "review-demoted",
  "review-promoted",
  "review-narrow-window",
]);

const DETAIL_FRAMES = new Set<ReviewFrameId>([
  "review-item",
  "review-comment",
  "review-revert",
  "review-batch",
]);

const frameFromHash = (hash: string): ReviewFrameId | null => {
  const match = /^#\/preview\/crew\/([a-z0-9-]+)(?:\?[^\s#]+)?$/.exec(hash);
  return (match?.[1] as ReviewFrameId | undefined) ?? null;
};

let rememberedEntryId: string | null = null;
let pendingReturn: { id: string; seq: number; target: ReviewFrameId } | null = null;
let returnSeq = 0;
let transitionMovedFocus = false;
let stopFocusWatch: (() => void) | null = null;

function stopTransitionFocusWatch() {
  stopFocusWatch?.();
}

function startTransitionFocusWatch(target: ReviewFrameId) {
  stopTransitionFocusWatch();
  transitionMovedFocus = false;
  const onFocusIn = () => {
    transitionMovedFocus = true;
    document.removeEventListener("focusin", onFocusIn, true);
  };
  const onHashChange = () => {
    if (frameFromHash(window.location.hash) !== target) {
      clearQueueReturnState();
    }
  };
  document.addEventListener("focusin", onFocusIn, true);
  window.addEventListener("hashchange", onHashChange);
  stopFocusWatch = () => {
    document.removeEventListener("focusin", onFocusIn, true);
    window.removeEventListener("hashchange", onHashChange);
    stopFocusWatch = null;
  };
}

function clearQueueReturnState() {
  rememberedEntryId = null;
  pendingReturn = null;
  stopTransitionFocusWatch();
  transitionMovedFocus = false;
}

const go = (target: string) => {
  window.location.hash = `#/preview/crew/${target}`;
};

const selectedEntry = (): string | null => new URLSearchParams(window.location.hash.split("?")[1] ?? "").get("entry");

function openQueueEntry(entry: QueueEntry, dialog?: "comment" | "revert") {
  const target =
    entry.batchSize && !dialog
      ? `review-batch?entry=${encodeURIComponent(entry.id)}`
      : (() => {
          const frame = dialog === "comment" ? "review-comment" : dialog === "revert" ? "review-revert" : "review-item";
          return entry.id === "redirect-impl" ? frame : `${frame}?entry=${encodeURIComponent(entry.id)}`;
        })();
  rememberedEntryId = entry.id;
  pendingReturn = null;
  stopTransitionFocusWatch();
  transitionMovedFocus = false;
  go(target);
}

function returnToQueue(fallbackEntryId?: string | null) {
  const id = fallbackEntryId || rememberedEntryId || "";
  rememberedEntryId = null;
  pendingReturn = { id, seq: ++returnSeq, target: "review-queue" };
  startTransitionFocusWatch("review-queue");
  go("review-queue");
}

function queueScreen(data: QueueData, focusRequest?: QueueFocusRequest | null) {
  return (
    <ReviewQueueScreen
      data={data}
      onOpen={openQueueEntry}
      onDigest={() => go("digest-daily")}
      focusRequest={focusRequest}
    />
  );
}

function PanelFrame({ initial }: { initial: "review" | "merge" }) {
  const [view, setView] = useState(initial);
  return (
    <div className="crew-panel-stage">
      <CrewPanel view={view} onView={setView} onOpenInCrew={() => go(view === "review" ? "review-queue" : "mergequeue-main")} />
    </div>
  );
}

const itemScreen = (item: typeof mergeItem, entryId: string | null, dialog: "comment" | "revert" | null) => (
  <ReviewItemScreen item={item} initialDialog={dialog} reviewCount={queueCounts(queue)["to-review"]} onBack={() => returnToQueue(entryId)} />
);

const SCREENS: Record<ReviewFrameId, (entryId: string | null, focusRequest: QueueFocusRequest | null) => ReactNode> = {
  "risk-reasons": () => <RiskReasonsScreen />,
  "risk-popover": () => <RiskPopoverScreen />,
  "risk-high-full": () => <RiskHighFullScreen />,
  "risk-high-on": () => <RiskHighOnScreen />,
  "risk-raised": () => <RiskRaisedScreen />,
  "risk-board-card": () => <RiskBoardScreen />,
  "risk-demoted": () => <RiskDemotedScreen />,
  "mergequeue-main": () => <MergeQueueScreen data={mergeQueue} />,
  "mergequeue-forecast": () => <ForecastScreen data={forecast} />,
  "mergequeue-removed": () => <MergeQueueScreen data={mergeQueueRemoved} />,
  "mergequeue-empty": () => <MergeQueueEmptyScreen />,
  "mergequeue-narrow-panel": () => <PanelFrame initial="merge" />,
  "review-queue": (_entryId, focusRequest) => queueScreen(queue, focusRequest),
  "review-item": (entryId) => itemScreen(sampleMergeItemFor(entryId), entryId, null),
  "review-comment": (entryId) => itemScreen(sampleMergeItemFor(entryId), entryId, "comment"),
  "review-revert": (entryId) => itemScreen(sampleMergeItemFor(entryId), entryId, "revert"),
  "review-revert-dependents": (entryId) => itemScreen(mergeItemWithDependents, entryId, "revert"),
  "review-empty": (_entryId, focusRequest) => queueScreen(queueEmpty, focusRequest),
  "review-overdue": (_entryId, focusRequest) => queueScreen(queueOverdue, focusRequest),
  "review-overdue-high": (_entryId, focusRequest) => queueScreen(queueOverdueHigh, focusRequest),
  "review-reverted": (_entryId, focusRequest) => queueScreen(queueReverted, focusRequest),
  "review-batch": (entryId) => <BatchScreen data={entryId === "low-batch" ? batchFour : batch} onBack={entryId ? () => returnToQueue(entryId) : undefined} />,
  "review-narrow-panel": () => <PanelFrame initial="review" />,
  "review-narrow-window": (_entryId, focusRequest) => <div className="crew-window-640">{queueScreen(queue, focusRequest)}</div>,
  "review-demoted": (_entryId, focusRequest) => queueScreen(queueDemoted, focusRequest),
  "review-promoted": (_entryId, focusRequest) => queueScreen(queuePromoted, focusRequest),
  "watch-broke": () => <WatchScreen data={watchBroke} />,
  "watch-bisecting": () => <WatchScreen data={watchBisecting} />,
  "watch-reverted": () => <WatchScreen data={watchReverted} />,
  "watch-asks": () => <WatchScreen data={watchAsks} />,
  "watch-flow": () => <FlowAfterMergeScreen />,
  "watch-flaky": () => <WatchScreen data={watchFlaky} />,
  "digest-daily": () => <DigestScreen data={digestDaily} onReview={() => go("review-queue")} />,
  "digest-empty": () => <DigestScreen data={digestQuiet} onReview={() => go("review-queue")} />,
};

/** Loaded only through `crew/index.ts`, so a production build never includes it. */
export default function ReviewPreviewScreens({ name }: { name: ReviewFrameId }) {
  const [entryId, setEntryId] = useState<string | null>(selectedEntry);
  const activeReturnRef = useRef<{ name: ReviewFrameId; request: QueueFocusRequest | null } | null>(null);
  if (!activeReturnRef.current || activeReturnRef.current.name !== name) {
    const request = QUEUE_FRAMES.has(name) && pendingReturn && pendingReturn.target === name
      ? (() => {
          const { id, seq } = pendingReturn;
          return {
            id,
            seq,
            wasMoved: () => transitionMovedFocus,
            onHandled: () => {
              if (pendingReturn?.seq !== seq) return;
              pendingReturn = null;
              stopTransitionFocusWatch();
              transitionMovedFocus = false;
            },
          };
        })()
      : null;
    activeReturnRef.current = { name, request };
  }
  const focusRequest = activeReturnRef.current.request;

  useEffect(() => {
    const sync = () => setEntryId(selectedEntry());
    sync();
    window.addEventListener("hashchange", sync);
    return () => window.removeEventListener("hashchange", sync);
  }, [name]);

  useEffect(() => {
    if (DETAIL_FRAMES.has(name)) {
      const mountedEntryId = name === "review-batch" ? entryId : (entryId ?? "redirect-impl");
      if (rememberedEntryId !== null && rememberedEntryId !== mountedEntryId) {
        rememberedEntryId = null;
      }
      const onPopState = () => {
        const nextFrame = frameFromHash(window.location.hash);
        const returnId = entryId ?? rememberedEntryId;
        if (returnId && nextFrame && QUEUE_FRAMES.has(nextFrame)) {
          pendingReturn = { id: returnId, seq: ++returnSeq, target: nextFrame };
          rememberedEntryId = null;
          startTransitionFocusWatch(nextFrame);
        }
      };
      window.addEventListener("popstate", onPopState);
      return () => window.removeEventListener("popstate", onPopState);
    }
    if (QUEUE_FRAMES.has(name)) {
      if (!focusRequest) clearQueueReturnState();
      return;
    }
    clearQueueReturnState();
  }, [name, focusRequest, entryId]);

  return <main className="crew-root">{SCREENS[name](entryId, focusRequest)}</main>;
}
