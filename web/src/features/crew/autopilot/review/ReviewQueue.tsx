import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Button } from "../../../../ui/controls";
import { Banner } from "./Banner";
import { CrewFrame } from "./CrewFrame";
import { EmptyState } from "./Parts";
import { ReviewCard, type OpenDialog } from "./ReviewCard";
import type { QueueData, QueueEntry, QueueFilter } from "./model";

export interface QueueFocusRequest {
  id: string;
  seq: number;
  wasMoved?(): boolean;
  onHandled?(): void;
}

function isLostFocus(active: Element | null): boolean {
  return active === null || active === document.body || active === document.documentElement || !active.isConnected;
}

function focusWithReveal(target: HTMLElement | null) {
  if (!target) return;
  target.focus({ preventScroll: true });
  target.scrollIntoView?.({ block: "nearest", inline: "nearest" });
}

function resolveQueueReturnTarget(root: ParentNode, id: string): HTMLElement | null {
  const card = id
    ? [...root.querySelectorAll<HTMLElement>("[data-review-task]")].find(
        (node) => node.getAttribute("data-review-task") === id,
      )
    : undefined;
  if (card) {
    return card.querySelector<HTMLElement>("button.crew-link, button:not(:disabled), a[href]") ?? card;
  }
  return root.querySelector<HTMLElement>("[data-crew-heading], [data-page-title]");
}

const FILTERS: { id: QueueFilter; label: string }[] = [
  { id: "to-review", label: "To review" },
  { id: "high", label: "High" },
  { id: "overdue", label: "Overdue" },
  { id: "reverted", label: "Reverted" },
];

const weight = (entry: QueueEntry) => entry.batchSize ?? 1;

/** Counts come from the entries unless the frame is a clipped sample that states them. The tab count is the same number. */
export function queueCounts(data: QueueData): Record<QueueFilter, number> {
  const live = data.entries.filter((entry) => entry.state !== "reverted");
  const sum = (list: QueueEntry[]) => list.reduce((total, entry) => total + weight(entry), 0);
  return {
    "to-review": data.counts?.["to-review"] ?? sum(live),
    high: data.counts?.high ?? sum(live.filter((entry) => entry.tier === "high")),
    overdue: data.counts?.overdue ?? sum(live.filter((entry) => entry.state === "overdue")),
    reverted: data.counts?.reverted ?? data.entries.filter((entry) => entry.state === "reverted").length,
  };
}

function visible(data: QueueData, filter: QueueFilter): QueueEntry[] {
  switch (filter) {
    case "to-review":
      return data.entries;
    case "high":
      return data.entries.filter((entry) => entry.tier === "high" && entry.state !== "reverted");
    case "overdue":
      return data.entries.filter((entry) => entry.state === "overdue");
    case "reverted":
      return data.entries.filter((entry) => entry.state === "reverted");
  }
}

/** Ranked by risk, then by the time left. Items are never invented: an empty queue says so. */
export function ReviewQueue({
  data,
  onOpen,
  onAnswer,
  onLooksGood,
  onProposeCheck,
  answering,
  focusRequest,
}: {
  data: QueueData;
  onOpen?(entry: QueueEntry, dialog?: OpenDialog): void;
  onAnswer?(entry: QueueEntry, dialog: OpenDialog): void;
  onLooksGood?(entry: QueueEntry): void | Promise<void>;
  onProposeCheck?(entry: QueueEntry): void;
  answering?: boolean;
  focusRequest?: QueueFocusRequest | null;
}) {
  const [filter, setFilter] = useState<QueueFilter>("to-review");
  const listRef = useRef<HTMLDivElement>(null);
  const handledSeqRef = useRef<number | null>(null);
  const notifiedSeqRef = useRef<number | null>(null);
  const restoredTargetRef = useRef<HTMLElement | null>(null);
  const counts = queueCounts(data);
  const list = visible(data, filter);

  useLayoutEffect(() => {
    if (!focusRequest || handledSeqRef.current === focusRequest.seq) return;
    if (focusRequest.wasMoved?.()) {
      handledSeqRef.current = focusRequest.seq;
      return;
    }
    const active = document.activeElement;
    if (!isLostFocus(active) && active !== restoredTargetRef.current) {
      handledSeqRef.current = focusRequest.seq;
      return;
    }
    const hasEntry = Boolean(focusRequest.id) && data.entries.some((entry) => entry.id === focusRequest.id);
    if (hasEntry && filter !== "to-review" && !list.some((entry) => entry.id === focusRequest.id)) {
      setFilter("to-review");
      return;
    }
    const scope: ParentNode = listRef.current?.closest(".crew-page") ?? listRef.current?.parentElement ?? document;
    const target = resolveQueueReturnTarget(scope, focusRequest.id);
    handledSeqRef.current = focusRequest.seq;
    if (!target) return;
    restoredTargetRef.current = target;
    focusWithReveal(target);
  }, [focusRequest, data, filter, list]);

  useEffect(() => {
    if (!focusRequest || handledSeqRef.current !== focusRequest.seq || notifiedSeqRef.current === focusRequest.seq) return;
    notifiedSeqRef.current = focusRequest.seq;
    focusRequest.onHandled?.();
  }, [focusRequest, data, filter, list]);

  return (
    <>
      {data.banner ? (
        <Banner tone={data.banner.tone === "amber" ? "amber" : "plain"} heading={data.banner.heading} text={data.banner.text} actions={data.banner.actions.map((label) => ({ label }))} />
      ) : null}
      <div className="crew-tool crew-tool-flat">
        <div className="crew-chips" role="group" aria-label="Filter the Review queue">
          {FILTERS.map(({ id, label }) => (
            <button
              key={id}
              type="button"
              className={`crew-chip${filter === id ? " on" : ""}`}
              aria-pressed={filter === id}
              aria-disabled={counts[id] === 0 && id !== "to-review" ? true : undefined}
              disabled={counts[id] === 0 && id !== "to-review"}
              onClick={() => setFilter(id)}
            >
              {label} {counts[id]}
            </button>
          ))}
          <button type="button" className="crew-chip" aria-disabled disabled>
            Engine: any
          </button>
        </div>
        <span className="crew-health">Ranked by risk, then by the time you have left</span>
      </div>
      <div ref={listRef} className="crew-list" role="list" aria-label="Merges to review">
        {list.map((entry) => (
          <div role="listitem" key={entry.id}>
            <ReviewCard entry={entry} onOpen={onOpen} onAnswer={onAnswer} onLooksGood={onLooksGood} onProposeCheck={onProposeCheck} answering={answering} />
          </div>
        ))}
      </div>
    </>
  );
}

export function ReviewQueueScreen({
  data,
  onOpen,
  onDigest,
  focusRequest,
}: {
  data: QueueData;
  onOpen(entry: QueueEntry, dialog?: OpenDialog): void;
  onDigest(): void;
  focusRequest?: QueueFocusRequest | null;
}) {
  const counts = queueCounts(data);
  const empty = data.entries.length === 0;
  const pageRef = useRef<HTMLDivElement>(null);
  const emptyHandledRef = useRef<number | null>(null);
  const emptyNotifiedRef = useRef<number | null>(null);

  useLayoutEffect(() => {
    if (!empty || !focusRequest || emptyHandledRef.current === focusRequest.seq) return;
    emptyHandledRef.current = focusRequest.seq;
    if (focusRequest.wasMoved?.() || !isLostFocus(document.activeElement)) return;
    const heading = (pageRef.current ?? document).querySelector<HTMLElement>("[data-crew-heading], [data-page-title]");
    focusWithReveal(heading);
  }, [empty, focusRequest]);

  useEffect(() => {
    if (!empty || !focusRequest || emptyHandledRef.current !== focusRequest.seq || emptyNotifiedRef.current === focusRequest.seq) return;
    emptyNotifiedRef.current = focusRequest.seq;
    focusRequest.onHandled?.();
  }, [empty, focusRequest]);

  return (
    <CrewFrame rootRef={pageRef} tab="Review" tool="review" reviewCount={counts["to-review"]} mergeCount={3} health={data.health}>
      {empty ? (
        <EmptyState
          heading="Nothing to review"
          text="Every change that reached main has been looked at. When Crew merges the next one it appears here, ranked by risk, with its proof and what wasn’t verified."
          action={
            <Button small onClick={onDigest}>
              Open the daily digest
            </Button>
          }
        />
      ) : (
        <ReviewQueue data={data} onOpen={onOpen} focusRequest={focusRequest} />
      )}
    </CrewFrame>
  );
}
