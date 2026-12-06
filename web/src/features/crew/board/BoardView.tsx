import { useEffect, useMemo, useRef, useState } from "react";
import type { FlowCard } from "../../../generated/FlowCard";
import type { FlowColumnId } from "../../../generated/FlowColumnId";
import type { HeldStart } from "../../../generated/HeldStart";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { ErrorState, Empty, Loading } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { useRepo } from "../autopilot/approvals/AutonomyAreas";
import { CapacityBanner } from "../autopilot/review/CapacityBanner";
import { useCapacityState } from "../capacity/live/useCapacity";
import { RESUMED_CARD, wasResumed } from "../flow/live/model";
import { WORKER_MAY_RUN } from "../needsyou/assemble";
import { useCrewPreview } from "../autopilot/approvals/useCrew";
import { useFlowCrews } from "../flow/live/useFlow";
import { addReviewLane } from "../writes/api";
import { useTaskWrite, WriteStatus } from "../writes/TaskWrite";
import { runWrite, useWrites } from "../writes/store";
import { CapacityPausedDialog, heldKindLabel, pausedClock } from "./CapacityPausedDialog";
import { CardMenu } from "./CardMenu";
import { ReviewerPicker } from "./ReviewerPicker";
import { useBoardFocus } from "./focus";
import { ago, checksLine, COLUMNS, modelLine, moreOf, stopLine, waitingLine, workingLine, type ColumnSpec } from "./model";
import { useBoard } from "./useBoard";
import { useNarrow } from "./useWidth";
import "./board.css";

/**
 * The Board tab of the Crew view on the board route. Nothing is drawn while Crew Preview is off (a service with it off answers 404,
 * and so does one with no Crew routes: both read as off, and no other route is read). The writes are the person's own: a card's
 * Stop again, and its menu's Cancel and Re-run checks. Nothing here reassigns or moves a card (Crew moves cards, never the person).
 * The service's own text is drawn as plain text.
 */
export function BoardView() {
  // A request the Board never consumed must not wait for a later visit. React's dev double-mount runs this cleanup too, so
  // the clear waits a tick and is skipped when the Board is already back.
  const live = useRef(false);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
      setTimeout(() => {
        if (!live.current) useBoardFocus.getState().clear();
      }, 0);
    };
  }, []);
  return useCrewPreview() ? <Board /> : null;
}

function Board() {
  const crews = useFlowCrews();
  // A map node may have asked for one of its crew's cards: that crew is the one shown first.
  const [picked, setPicked] = useState<string | null>(() => useBoardFocus.getState().crew);
  const pick = (id: string) => {
    // Choosing another crew drops any card still asked for.
    useBoardFocus.getState().clear();
    setPicked(id);
  };
  if (crews.status === "loading") return <Loading label="Reading the board" rows={4} />;
  if (crews.status === "error" && !crews.data) return <ErrorState title="Can’t read the board" failure={crews.error} onRetry={() => void crews.reload()} />;
  const list = crews.data ?? [];
  if (list.length === 0) return <Empty title="No crews running" />;
  const crew = list.find((one) => one.id === picked) ?? list[0]!;
  return (
    <section className="bd-root" aria-label="Taskboard">
      <div className="bd-crew">
        <label htmlFor="bd-crew-pick">Crew</label>
        <select id="bd-crew-pick" value={crew.id} onChange={(event) => pick(event.target.value)}>
          {list.map((one) => (
            <option key={one.id} value={one.id}>
              {one.label} · {one.tasks} {one.tasks === 1 ? "task" : "tasks"}, {one.finished} finished
            </option>
          ))}
        </select>
      </div>
      <CrewBoard key={crew.id} crew={crew.id} />
    </section>
  );
}

function CrewBoard({ crew }: { crew: string }) {
  // Reassign offers every engine the service reports as installed (the composer picker's list), not only the engines the board routes cards to.
  // Add reviewer lane offers all workspace engines (including reviewer_only and unmanaged).
  const engineList = useWorkspace((state) => state.engines.data);
  const usable = useMemo(() => (engineList ?? []).filter((entry) => entry.installed).map((entry) => entry.id), [engineList]);
  const allEngines = useMemo(() => (engineList ?? []).map((entry) => entry.id), [engineList]);
  const [engine, setEngine] = useState<string | null>(null);
  const [kind, setKind] = useState<string | null>(null);
  const [overrides, setOverrides] = useState<Partial<Record<FlowColumnId, boolean>>>({});
  const [ref, narrow] = useNarrow();
  const { first, board, cardsOf, nextOf, showMore, busy, failure } = useBoard({ crew, engine, kind });
  const repo = useRepo();
  const projectId = repo !== "loading" && repo !== null ? repo.id : "";
  const capacity = useCapacityState(projectId, projectId !== "");
  const [openedHeld, setOpenedHeld] = useState<{ item: HeldStart; rank: number } | null>(null);
  const asked = useBoardFocus((state) => (state.crew === crew ? state.task : null));
  const [missing, setMissing] = useState(false);
  const [movedIds, setMovedIds] = useState<Record<string, boolean>>({});
  const [reviewerCard, setReviewerCard] = useState<FlowCard | null>(null);
  const [laneNotices, setLaneNotices] = useState<Record<string, string>>({});
  const moveTimers = useRef<Map<string, ReturnType<typeof setTimeout>>>(new Map());

  useEffect(() => {
    const timers = moveTimers.current;
    return () => {
      for (const timer of timers.values()) clearTimeout(timer);
      timers.clear();
    };
  }, []);

  const handleChanged = (taskId: string) => {
    void first.reload();
    const op = useWrites.getState().ops[taskId];
    if (op?.phase === "done" && op.kind === "reassign") {
      const prior = moveTimers.current.get(taskId);
      if (prior) clearTimeout(prior);
      setMovedIds((now) => ({ ...now, [taskId]: true }));
      const timer = setTimeout(() => {
        moveTimers.current.delete(taskId);
        setMovedIds((now) => {
          const { [taskId]: _gone, ...rest } = now;
          return rest;
        });
      }, 2000);
      moveTimers.current.set(taskId, timer);
    }
  };

  // A card asked for by a map node: open its column, scroll to it and focus it; if it is not on the page read, say so.
  useEffect(() => {
    if (!asked || !board) return;
    const found = COLUMNS.find((spec) => cardsOf(spec.id).some((card) => card.id === asked));
    if (!found) {
      setMissing(true);
      useBoardFocus.getState().clear();
      return;
    }
    setOverrides((now) => ({ ...now, [found.id]: true }));
    const frame = requestAnimationFrame(() => {
      const element = [...document.querySelectorAll<HTMLElement>("[data-task]")].find((one) => one.getAttribute("data-task") === asked);
      element?.scrollIntoView?.({ block: "center" });
      element?.focus();
      useBoardFocus.getState().clear();
    });
    return () => cancelAnimationFrame(frame);
    // `cardsOf` is rebuilt every render; the cards are in `board`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [asked, board]);

  if (first.status === "loading") return <Loading label="Reading the board" rows={4} />;
  if (first.status === "error" && !board) return <ErrorState title="Can’t read the board" failure={first.error} onRetry={() => void first.reload()} />;
  if (!board) return null;

  const heldItems = capacity.status === "ready" ? capacity.data.held.filter((row) => row.state === "held") : [];

  // Wide, every column but the two rails is open; narrow, Needs you and Running open first (plus Queued when paused starts wait) and the rest are collapsed with their counts.
  const isOpen = (spec: ColumnSpec) =>
    overrides[spec.id] ?? (narrow ? spec.id === "needs_you" || spec.id === "running" || (spec.id === "queued" && heldItems.length > 0) : !spec.rail);

  return (
    <div ref={ref} className="bd-body" data-narrow={narrow || undefined}>
      {capacity.status === "ready" ? <CapacityBanner state={capacity.data} surface="board" /> : null}
      <div className="bd-chips" role="group" aria-label="Filter the board">
        <button type="button" className="bd-chip" aria-pressed={engine === null && kind === null} onClick={() => { setEngine(null); setKind(null); }}>
          All {board.total}
        </button>
        {board.engines.map((one) => (
          <button key={`e-${one.name}`} type="button" className="bd-chip" aria-pressed={engine === one.name} onClick={() => setEngine(engine === one.name ? null : one.name)}>
            {one.name} {one.count}
          </button>
        ))}
        {board.kinds.map((one) => (
          <button key={`k-${one.name}`} type="button" className="bd-chip" aria-pressed={kind === one.name} onClick={() => setKind(kind === one.name ? null : one.name)}>
            {one.name} {one.count}
          </button>
        ))}
      </div>
      {missing ? (
        <p className="bd-note-line" role="status">
          That task’s card isn’t on the current page of its column. Use “+N more” in its column to find it.
        </p>
      ) : null}
      {board.truncated ? (
        <p className="bd-note-line" role="note">
          This crew has more tasks than one read covers; the newest are shown.
        </p>
      ) : null}
      {board.total === 0 && heldItems.length === 0 ? (
        <Empty title="No tasks yet">Cards are briefs the lead writes; a person can ask the lead for one.</Empty>
      ) : (
        <div className="bd-cols">
          {COLUMNS.map((spec) => {
            const column = board.columns.find((one) => one.column === spec.id);
            const baseCount = column?.count ?? 0;
            const count = spec.id === "queued" ? baseCount + heldItems.length : baseCount;
            const cards = cardsOf(spec.id);
            const open = isOpen(spec);
            const header = (
              <button type="button" className="bd-head" aria-expanded={open} onClick={() => setOverrides((now) => ({ ...now, [spec.id]: !open }))}>
                <span className={`bd-st bd-${spec.tone}`}>
                  {spec.working ? <i className="bd-spin" aria-hidden /> : null}
                  {spec.label}
                </span>
                <span className="bd-n">{count}</span>
              </button>
            );
            return (
              <section key={spec.id} className="bd-col" data-open={open || undefined} data-rail={(spec.rail && !open) || undefined} aria-label={`${spec.label}, ${count}`}>
                {header}
                {open ? (
                  <>
                    <ul className="bd-cards">
                      {cards.map((card) => (
                        <Card
                          key={card.id}
                          card={card}
                          engines={usable}
                          moved={Boolean(movedIds[card.id])}
                          laneNotice={laneNotices[card.id] ?? null}
                          onDismissLaneNotice={() =>
                            setLaneNotices((now) => {
                              const { [card.id]: _gone, ...rest } = now;
                              return rest;
                            })
                          }
                          onAddReviewer={() => setReviewerCard(card)}
                          onChanged={() => handleChanged(card.id)}
                        />
                      ))}
                      {spec.id === "queued"
                        ? heldItems.map((item, idx) => (
                            <HeldCapacityCard
                              key={item.id}
                              item={item}
                              rank={idx + 1}
                              onOpen={() => setOpenedHeld({ item, rank: idx + 1 })}
                            />
                          ))
                        : null}
                    </ul>
                    {spec.id === "needs_you" && count === 0 ? (
                      <div className="bd-empty">Nothing waits for you. The Inbox, the Review queue and the sidebar say the same.</div>
                    ) : null}
                    {nextOf(spec.id) !== null ? (
                      <Button small busy={busy[spec.id]} onClick={() => void showMore(spec.id)}>
                        +{moreOf(baseCount, cards.length)} more
                      </Button>
                    ) : null}
                    {failure?.column === spec.id ? <ErrorState compact title="Can’t read more cards" failure={failure.error} onRetry={() => void showMore(spec.id)} /> : null}
                  </>
                ) : null}
              </section>
            );
          })}
        </div>
      )}
      {openedHeld ? (
        <CapacityPausedDialog item={openedHeld.item} rank={openedHeld.rank} onClose={() => setOpenedHeld(null)} />
      ) : null}
      {reviewerCard ? (
        <ReviewerPicker
          name={reviewerCard.name}
          engines={allEngines}
          narrow={narrow}
          taskState={reviewerCard.state}
          onClose={() => setReviewerCard(null)}
          onSubmit={async (body) => {
            const result = await addReviewLane(reviewerCard.id, body);
            const queued = result.when === "next_round" || result.state === "queued";
            const message = queued
              ? `Queued ${result.lane} reviewer lane for the next round.`
              : `Added ${result.lane} reviewer lane.`;
            setLaneNotices((now) => ({ ...now, [reviewerCard.id]: message }));
            setReviewerCard(null);
            void first.reload();
          }}
        />
      ) : null}
    </div>
  );
}

function HeldCapacityCard({ item, rank, onOpen }: { item: HeldStart; rank: number; onOpen: () => void }) {
  return (
    <li className="bd-card" data-held={item.id}>
      <div className="bd-held-head">
        <span className="bd-st">Waiting for capacity</span>
        <span className="bd-fifo">{`#${rank}`}</span>
      </div>
      <div className="bd-t">{heldKindLabel(item.kind)}</div>
      <div className="bd-ln">{`Paused since ${pausedClock(item.first_seen_unix)} · review queue over its limit`}</div>
      <div className="bd-ca">
        <Button small onClick={onOpen}>
          Open
        </Button>
      </div>
    </li>
  );
}

function Card({
  card,
  engines,
  moved = false,
  laneNotice = null,
  onDismissLaneNotice,
  onAddReviewer,
  onChanged,
}: {
  card: FlowCard;
  engines: string[];
  moved?: boolean;
  laneNotice?: string | null;
  onDismissLaneNotice?(): void;
  onAddReviewer?: () => void;
  onChanged(): void;
}) {
  const write = useTaskWrite({
    id: card.id,
    name: card.name,
    allowCancel: card.can_cancel,
    allowRerun: card.can_rerun,
    allowReassign: card.could_not_start || card.can_reassign,
    onDone: onChanged,
  });
  const remote = useConnection((state) => state.remote);
  // A task refused at its start waits for no decision: it says so, and is not drawn as one that does.
  // A task whose worker could not be stopped is cancelled and final: it says so instead of carrying a question's amber line, and
  // keeps the Needs you card's amber ground.
  const stuck = card.needs_you === "could_not_stop";
  // The one needs-you field names a waiting card wherever its run state sits (a merge that waits belongs to a passed task); a
  // dismissed field leaves the task reading needs_person. A stop kind (trip wire, worker stopped twice) is not a wait.
  const needs = !stuck && !card.could_not_start && (card.state === "needs_person" || card.needs_you === "task_needs_person" || card.needs_you === "merge_waiting" || card.needs_you === "manual_check");
  const waiting = needs ? waitingLine(card) : null;
  const working = needs || stuck || card.could_not_start ? null : workingLine(card.working);
  const checks = checksLine(card);
  const model = modelLine(card);
  const stopOff = remote ? "Not available from another computer" : write.op?.phase === "busy" ? "Waiting for the answer" : null;
  const reassigningOp = write.op?.phase === "busy" && write.op.kind === "reassign" ? write.op : null;
  const reassigning = reassigningOp !== null;
  const reassigningTo = reassigningOp?.engine ?? null;
  return (
    <li
      className={moved ? "bd-card bd-card-moved" : "bd-card"}
      data-needs={needs || stuck || undefined}
      data-moved={moved ? "true" : undefined}
      data-optimistic={reassigning ? "true" : undefined}
      data-task={card.id}
      tabIndex={-1}
    >
      <div className="bd-k">
        <b>{card.kind || "task"}</b>
        <span>updated {ago(card.updated_at)}</span>
        <CardMenu card={card} actions={write} engines={engines} onAddReviewer={onAddReviewer} />
      </div>
      <div className="bd-t">{card.name || "Untitled task"}</div>
      <div className="bd-e">
        <b>{card.engine ?? "Not routed yet"}</b>
        {model ? <span>{model}</span> : null}
      </div>
      {card.owner ? <div className="bd-ln">owner {card.owner}</div> : null}
      {checks ? <div className="bd-ln">{checks}</div> : null}
      {wasResumed(card) ? <div className="bd-ln bd-resumed">↻ {RESUMED_CARD}</div> : null}
      {card.could_not_start ? <div className="bd-ln">{card.reason?.trim() ? <><b>Could not start</b> · {card.reason}</> : <b>Stopped</b>}</div> : null}
      {!card.could_not_start && !stuck && stopLine(card) ? <div className="bd-ln">{stopLine(card)}</div> : null}
      {stuck ? (
        <>
          <div className="bd-ln bd-amber"><b>Could not stop</b> · {card.reason?.trim() || WORKER_MAY_RUN}</div>
          <div className="bd-ln">
            <Button
              small
              tone="primary"
              aria-label={`Stop again: ${card.name}`}
              title={stopOff ?? undefined}
              disabled={stopOff !== null}
              onClick={() => void runWrite("cancel", card.id, "", onChanged)}
            >
              Stop again
            </Button>
          </div>
        </>
      ) : null}
      {working ? <div className="bd-ln bd-working">{working}</div> : null}
      {waiting ? (
        <div className="bd-ln bd-amber">
          {waiting.lead ? <b>{waiting.lead}</b> : null}
          {waiting.lead && waiting.text ? " · " : null}
          {waiting.text}
        </div>
      ) : null}
      {reassigning ? (
        <div className="bd-ln bd-optimistic" role="status">
          {reassigningTo ? `Reassigning to ${reassigningTo}…` : "Reassigning…"}
        </div>
      ) : null}
      <WriteStatus id={card.id} op={reassigning ? undefined : write.op} />
      {laneNotice ? (
        <div className="tw-status" role="status">
          <span>{laneNotice}</span>
          {onDismissLaneNotice ? (
            <button type="button" className="tw-dismiss" onClick={onDismissLaneNotice}>
              Dismiss
            </button>
          ) : null}
        </div>
      ) : null}
      {write.dialog}
    </li>
  );
}
