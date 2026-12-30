import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { NETWORK_ERROR, type ApiFailure } from "../../../../api/client";
import type { Project } from "../../../../api/types";
import type { EscapeGap } from "../../../../generated/EscapeGap";
import type { EscapeRow } from "../../../../generated/EscapeRow";
import { Menu, type MenuItem } from "../../../../ui/Menu";
import { Presence } from "../../../../ui/Presence";
import { Ic } from "../../shared/parts";
import "./escape-live.css";
import { dayMoment, gapText, nameOf, sourceLabel, stateLabel } from "./model";
import type { EscapeReturnTarget, LoadMoreResult } from "./useEscapes";

/** The state chip: a possible escape is neutral, a confirmed one strong, a dismissed one plain. */
export function StateChip({ row }: { row: Pick<EscapeRow, "state"> }) {
  const strong = row.state === "confirmed" ? " cx-no" : "";
  return <span className={`cx-apchip${strong}`}>{stateLabel[row.state]}</span>;
}

export function GapChip({ gap, by }: { gap: EscapeGap | null; by: EscapeRow["gap_by"] }) {
  return gap ? <span className="cx-apchip">{gapText(gap, by)}</span> : <small>Not set</small>;
}

/** The project chip. With several projects it opens a short menu: the one shown is checked, and choosing another reads that project. */
export function ProjectChip({ name, projects, current, onPick }: { name: string; projects: readonly Project[]; current: string; onPick(id: string): void }) {
  const [at, setAt] = useState<{ x: number; y: number; trigger: HTMLButtonElement } | null>(null);
  if (projects.length < 2) return <span className="cx-t10sel"><Ic n="folder" sm /><span className="cx-t10lbl">{name}</span></span>;
  const items: MenuItem[] = projects.map((entry) => ({
    label: entry.name,
    icon: <Ic n="folder" sm />,
    selected: entry.id === current,
    leadCheck: true,
    onSelect: () => onPick(entry.id),
  }));
  return (
    <>
      <button
        type="button"
        className="cx-t10sel"
        aria-haspopup="menu"
        aria-expanded={at !== null}
        onClick={(event) => {
          const trigger = event.currentTarget;
          const rect = trigger.getBoundingClientRect();
          setAt(at ? null : { x: rect.left, y: rect.bottom + 4, trigger });
        }}
      >
        <Ic n="folder" sm />
        <span className="cx-t10lbl">{name}</span>
        <Ic n="down" sm />
      </button>
      <Presence>{at ? <Menu x={at.x} y={at.y} trigger={at.trigger} label="Project" items={items} minWidth={230} onClose={() => setAt(null)} /> : null}</Presence>
    </>
  );
}

const COLUMNS = "minmax(0,.9fr) minmax(0,1.7fr) minmax(0,1.1fr) minmax(0,.7fr) minmax(0,1fr)";

/** One escape row of the log's table: what the read carries, and nothing it does not (no merge title, no merge time). */
function Row({ row, onOpen }: { row: EscapeRow; onOpen(id: string): void }) {
  return (
    <>
      <div>
        <b>{dayMoment(row.found_unix)}</b>
        <small>{sourceLabel(row.source)}</small>
      </div>
      <div>
        <button type="button" className="cx-linkname" data-escape-id={row.id} onClick={() => onOpen(row.id)}>
          <b>{nameOf(row)}</b>
        </button>
        {row.reason ? <small>{row.line}</small> : null}
      </div>
      <div>
        <StateChip row={row} />
        {row.state === "possible" ? (
          <small>Waiting for you</small>
        ) : row.decided_unix && row.decided_by === "person" ? (
          <small>
            {row.state === "confirmed" ? "Confirmed" : "Dismissed"} by you, {dayMoment(row.decided_unix)}
          </small>
        ) : null}
      </div>
      <div>
        <span className="cx-esc-wide"><GapChip gap={row.gap} by={row.gap_by} /></span>
        <small className="cx-esc-narrow">Gap: {row.gap ? gapText(row.gap, row.gap_by) : "Not set"}</small>
      </div>
      <div>
        <b className="cx-esc-wide">{row.engine}</b>
        {row.areas.length ? <small className="cx-esc-wide">{row.areas.join(" · ")}</small> : null}
        <small className="cx-esc-narrow">Counts against: {row.engine}{row.areas.length ? ` · ${row.areas.join(" · ")}` : ""}</small>
      </div>
    </>
  );
}

/**
 * The log's table of escapes, newest found first. A row's name opens the escape's own page.
 *
 * Its columns are this table's own words — When found, What escaped, State, Gap, Counts against — not the backtest
 * report's (Lane, Escapes it would have caught, Findings raised, Findings that matched an escape). Below the shared
 * 460 px rule the header row is hidden, so Gap and Counts against repeat their column's words in a .cx-esc-narrow
 * label: the date, the escape's name and its state chip already say themselves, as the backtest's lane cell does.
 */
export function EscapeTable({ rows, onOpen }: { rows: readonly EscapeRow[]; onOpen(id: string): void }) {
  return (
    <div className="cx-aptb cx-esc-table" style={{ gridTemplateColumns: COLUMNS }}>
      <div className="cx-h">When found</div>
      <div className="cx-h">What escaped</div>
      <div className="cx-h">State</div>
      <div className="cx-h">Gap</div>
      <div className="cx-h">Counts against</div>
      {rows.map((row) => (
        <Row key={row.id} row={row} onOpen={onOpen} />
      ))}
    </div>
  );
}

/** Keyboard-accessible paging footer for older escape log rows, keeping focus on newly loaded rows or retry on failure. */
export function EscapeLogPager({
  hasMore,
  loading,
  error,
  shown,
  onLoadMore,
  listRootRef,
}: {
  hasMore: boolean;
  loading: boolean;
  error: ApiFailure | null;
  shown: number;
  onLoadMore: () => Promise<LoadMoreResult>;
  listRootRef: RefObject<HTMLElement | null>;
}) {
  const loadRef = useRef<HTMLButtonElement>(null);
  const retryRef = useRef<HTMLButtonElement>(null);
  const movedRef = useRef(false);
  const focusTargetRef = useRef<{ kind: "added"; id: string } | { kind: "retry" } | { kind: "exhausted" } | null>(null);
  const [focusTick, setFocusTick] = useState(0);

  useEffect(() => {
    if (!loading) return;
    const onFocusIn = (event: FocusEvent) => {
      if (event.target !== loadRef.current && event.target !== retryRef.current) movedRef.current = true;
    };
    document.addEventListener("focusin", onFocusIn);
    return () => document.removeEventListener("focusin", onFocusIn);
  }, [loading]);

  useEffect(() => {
    if (loading || !focusTargetRef.current) return;
    const target = focusTargetRef.current;
    focusTargetRef.current = null;
    const active = document.activeElement;
    const stayed =
      !active ||
      active === document.body ||
      active === document.documentElement ||
      !active.isConnected ||
      active === loadRef.current ||
      active === retryRef.current;
    if (!stayed) return;
    if (target.kind === "retry") {
      retryRef.current?.focus();
      return;
    }
    const buttons = [...(listRootRef.current?.querySelectorAll<HTMLButtonElement>("button[data-escape-id]") ?? [])];
    const next = target.kind === "added" ? buttons.find((btn) => btn.dataset.escapeId === target.id) : buttons[buttons.length - 1];
    next?.focus();
  }, [focusTick, loading, shown, error, hasMore, listRootRef]);

  if (!hasMore && !error) return null;

  const trigger = () => {
    movedRef.current = false;
    void onLoadMore().then((result) => {
      if (result.cancelled || movedRef.current) return;
      focusTargetRef.current = result.failed
        ? { kind: "retry" }
        : result.firstAddedId
          ? { kind: "added", id: result.firstAddedId }
          : { kind: "exhausted" };
      setFocusTick((tick) => tick + 1);
    });
  };

  if (error) {
    const detail = error.code === NETWORK_ERROR ? error.message : `${error.code}: ${error.message}`;
    return (
      <div className="cx-cwbn cx-red" style={{ margin: "0" }} role="alert">
        <Ic n="alert" sm />
        <span>Couldn’t load older escapes. {detail}</span>
        <span className="cx-acts">
          <button ref={retryRef} type="button" className="cx-btn" disabled={loading} onClick={trigger}>
            {loading ? "Loading…" : "Try again"}
          </button>
        </span>
      </div>
    );
  }

  return (
    <div className="cx-t14r">
      <button ref={loadRef} type="button" className="cx-ghost" disabled={loading} aria-busy={loading || undefined} onClick={trigger}>
        {loading ? "Loading older escapes…" : "Load more"}
      </button>
    </div>
  );
}

function focusRestoredElement(target: HTMLElement) {
  target.setAttribute("data-focus-kept", "true");
  target.addEventListener("blur", () => target.removeAttribute("data-focus-kept"), { once: true });
  target.focus({ preventScroll: true });
  target.scrollIntoView?.({ block: "nearest", inline: "nearest" });
}

/** Restores focus to the previously opened escape row on history Back, falling back to a nearby row or list heading if gone. */
export function useEscapeReturnFocus(opts: {
  returnTarget: EscapeReturnTarget | null;
  ready: boolean;
  settling: boolean;
  rows: readonly EscapeRow[];
  listRootRef: RefObject<HTMLElement | null>;
  hidden?: boolean;
  layoutKey?: unknown;
}) {
  const { returnTarget, ready, settling, rows, listRootRef, hidden = false, layoutKey } = opts;
  const prevTargetRef = useRef<EscapeReturnTarget | null>(returnTarget);
  const doneRef = useRef(false);
  const restoredBtnRef = useRef<HTMLElement | null>(null);

  useLayoutEffect(() => {
    if (prevTargetRef.current !== returnTarget) {
      prevTargetRef.current = returnTarget;
      doneRef.current = false;
      restoredBtnRef.current = null;
    }
    const root = listRootRef.current;
    if (!returnTarget || !ready || doneRef.current || !root) return;
    const active = document.activeElement;
    const canMove =
      !active || active === document.body || active === document.documentElement || !active.isConnected ||
      active === restoredBtnRef.current || (active instanceof HTMLElement && active.hasAttribute("data-page-title"));
    if (!canMove) {
      if (!settling) doneRef.current = true;
      return;
    }
    const buttons = [...root.querySelectorAll<HTMLButtonElement>("button[data-escape-id]")];
    const exact = hidden ? undefined : buttons.find((btn) => btn.dataset.escapeId === returnTarget.id);
    if (exact) {
      restoredBtnRef.current = exact;
      if (document.activeElement !== exact) focusRestoredElement(exact);
      else exact.scrollIntoView?.({ block: "nearest", inline: "nearest" });
      if (!settling) doneRef.current = true;
      return;
    }
    if (settling) return;
    doneRef.current = true;
    const fallbackRow = !hidden && rows.length > 0 ? rows[Math.min(returnTarget.index, rows.length - 1)] : undefined;
    const target =
      (fallbackRow ? buttons.find((btn) => btn.dataset.escapeId === fallbackRow.id) : undefined) ??
      root.querySelector<HTMLElement>('[data-escape-heading="list"]') ??
      root.querySelector<HTMLElement>('[data-escape-heading="head"]');
    if (target) focusRestoredElement(target);
  }, [returnTarget, ready, settling, rows, listRootRef, hidden, layoutKey]);
}
