import { useLayoutEffect, useRef, useState } from "react";
import type { Project } from "../../../../api/types";
import { ApiFailure, NETWORK_ERROR } from "../../../../api/client";
import { useRoute } from "../../../../product/state/route";
import { Loading } from "../../../../product/ui/states";
import type { EscapeRow } from "../../../../generated/EscapeRow";
import { useNarrow } from "../../shared/useWidth";
import { Frame } from "../../shared/Frame";
import { useCrewHref } from "../../shared/nav";
import { Ic } from "../../shared/parts";
import { againstOf, count, dayMoment, sourceLabel } from "./model";
import { LogHead, PanelHead, type LogVariant } from "./LogHead";
import { EscapeLogPager, EscapeTable, StateChip, useEscapeReturnFocus } from "./parts";
import { escapeApi } from "./api";
import { rememberEscapeOpen, useEscapeLog, useEscapeLogPages, usePossible } from "./useEscapes";

/** What a card says under its acts when a write could not be made: the service's own plain words, so nothing is invented here. */
const why = (failure: ApiFailure) => (failure.code === NETWORK_ERROR ? failure.message : failure.code === "stale" ? failure.message : `${failure.code}: ${failure.message}`);

/** One possible escape: a question, not a failure, so it is neutral and blocks nothing. The two acts are the person's alone. */
function Card({
  row,
  busy,
  cardRef,
  onDecide,
}: {
  row: EscapeRow;
  busy: boolean;
  cardRef(node: HTMLDivElement | null): void;
  onDecide(id: string, kind: "confirm" | "dismiss"): void;
}) {
  const against = againstOf(row);
  return (
    <div ref={cardRef} className="cx-fbx">
      <div className="cx-t14r">
        <b>{row.line}</b>
        <StateChip row={row} />
        <span className="cx-apchip">{sourceLabel(row.source)}</span>
      </div>
      <p>{against} · found {dayMoment(row.found_unix)}</p>
      <div className="cx-fkv">
        <span>Why this one</span>
        <b>{row.reason ?? row.line}</b>
        <span>If you confirm</span>
        <b>
          It becomes a confirmed escape and counts against {against}. You can then set its gap and ask Crew to propose a check
        </b>
        <span>If you dismiss</span>
        <b>Nothing is counted and this merge is not offered again. Final; cannot be undone</b>
      </div>
      <div className="cx-t14r">
        <button type="button" className="cx-btn" aria-label={`Confirm escape: ${row.line}`} disabled={busy} onClick={() => onDecide(row.id, "confirm")}>
          Confirm
        </button>
        <button type="button" className="cx-ghost" aria-label={`Dismiss escape: ${row.line}`} disabled={busy} onClick={() => onDecide(row.id, "dismiss")}>
          Dismiss
        </button>
      </div>
    </div>
  );
}

/**
 * Crew Designs v79, `escape-possible`: what Crew's scan found and nobody has decided, on the real possible read, with the
 * confirmed escapes of the same project below. Confirm and Dismiss are the person's own clicks and the only writes this
 * screen ever sends; both are final in v1, so each asks for no reason. The scan itself runs on the service's tick: this
 * page only reads.
 */
export function LiveEscapePossible({ project, name, projects, onPick, panel = false }: { project: string; name: string; projects: readonly Project[]; onPick(id: string): void; panel?: boolean }) {
  const href = useCrewHref();
  const [measure, narrow] = useNarrow();
  const variant: LogVariant = panel ? "panel" : narrow ? "window" : "full";
  const possible = usePossible(project);
  // The tab strip's count and the window the empty state names come from the log read, as the log's own Possible tile does.
  const all = useEscapeLog(project);
  const confirmedPages = useEscapeLogPages(project, "confirmed", panel ? undefined : "possible");
  const confirmed = confirmedPages.read;
  const pageRootRef = useRef<HTMLDivElement>(null);
  const confirmedListRef = useRef<HTMLDivElement>(null);
  const [busyIds, setBusyIds] = useState<ReadonlySet<string>>(() => new Set());
  const inFlight = useRef(new Set<string>());
  const cardRefs = useRef(new Map<string, HTMLDivElement>());
  const emptyHeadingRef = useRef<HTMLElement>(null);
  const pendingFocusRef = useRef<{ removedId: string; fallbackId: string | null } | null>(null);
  const [refused, setRefused] = useState<{ id: string; why: string; stale: boolean } | null>(null);
  const rows = possible.status === "ready" ? possible.data.rows : null;
  const total = possible.status === "ready" ? possible.data.total : 0;

  useEscapeReturnFocus({
    returnTarget: confirmedPages.returnTarget,
    ready: confirmed.status === "ready",
    settling: confirmedPages.settling || possible.status === "loading",
    rows: confirmedPages.rows,
    listRootRef: pageRootRef,
    hidden: Boolean(rows && total === 0),
    layoutKey: `${possible.status}:${total}`,
  });

  useLayoutEffect(() => {
    const pending = pendingFocusRef.current;
    if (!pending) return;
    if (possible.status === "error") {
      pendingFocusRef.current = null;
      return;
    }
    if (!rows || rows.some((one) => one.id === pending.removedId)) return;
    pendingFocusRef.current = null;
    const active = document.activeElement;
    if (active !== null && active !== document.body) return;
    const orderedIds = pending.fallbackId
      ? [pending.fallbackId, ...rows.map((one) => one.id).filter((id) => id !== pending.fallbackId)]
      : rows.map((one) => one.id);
    const nextBtn = orderedIds
      .map((id) => cardRefs.current.get(id)?.querySelector<HTMLElement>("button:not(:disabled)") ?? null)
      .find((btn): btn is HTMLElement => btn !== null);
    (nextBtn ?? emptyHeadingRef.current)?.focus({ preventScroll: true });
  }, [rows, possible.status]);

  const decide = (id: string, kind: "confirm" | "dismiss") => {
    const idx = rows?.findIndex((one) => one.id === id) ?? -1;
    const row = idx >= 0 ? rows?.[idx] : undefined;
    if (!row || inFlight.current.has(id)) return;
    const fallbackId = rows?.[idx + 1]?.id ?? rows?.[idx - 1]?.id ?? null;
    inFlight.current.add(id);
    setBusyIds((current) => new Set(current).add(id));
    setRefused((current) => (current?.id === id ? null : current));
    const body = { project, seen: { state: row.state, gap: row.gap } };
    const settle = () => {
      inFlight.current.delete(id);
      setBusyIds((current) => {
        if (!current.has(id)) return current;
        const next = new Set(current);
        next.delete(id);
        return next;
      });
    };
    void (kind === "confirm" ? escapeApi.confirm(id, body) : escapeApi.dismiss(id, body))
      .then(() => {
        pendingFocusRef.current = { removedId: id, fallbackId };
        settle();
        void possible.reload();
        void confirmed.reload();
        void all.reload();
      })
      .catch((error: unknown) => {
        settle();
        const failure = error instanceof ApiFailure ? error : new ApiFailure("unexpected", "Something went wrong.", 0);
        setRefused({ id, why: why(failure), stale: failure.code === "stale" });
        // A refusal may mean the page's copy is out of date: read both lists again.
        void possible.reload();
        void confirmed.reload();
        void all.reload();
      });
  };

  const route = useRoute();
  const inSettings = route.name === "settings";
  const days = all.status === "ready" ? all.data.window_days : null;
  return (
    <Frame live panel={panel}>
      {panel ? <PanelHead onOpen={() => { window.location.hash = href({ page: "possible", project }); }} /> : null}
      <div className="cx-cwpg" ref={measure}>
        {variant === "full" && !inSettings ? (
          <div className="cx-flcr">
            <span>Dashboard</span>
            <Ic n="right" sm />
            <b>Escape log</b>
          </div>
        ) : null}
        <div ref={pageRootRef} className="cx-t14pg">
          <LogHead variant={variant} project={project} name={name} projects={projects} onPick={onPick} read={all} tab="possible" coverage={false} />
          {possible.status === "loading" ? <Loading label="Reading possible escapes" rows={4} /> : null}
          {possible.status === "error" ? (
            <div className="cx-cwbn cx-red" style={{ margin: "0" }} role="alert">
              <Ic n="alert" sm />
              <span>Can’t read the possible escapes on this device. Nothing was changed, and no escape was counted or removed.</span>
              <span className="cx-acts">
                <button type="button" className="cx-btn" onClick={() => void possible.reload()}>Try again</button>
              </span>
            </div>
          ) : null}
          {rows && total === 0 ? (
            <div className="cx-cwstate" style={{ margin: "48px auto 0" }}>
              <b ref={emptyHeadingRef} data-escape-heading="list" tabIndex={-1}>Nothing waits for you</b>
              {days === null ? null : <p>{`${count(days)}-day window.`}</p>}
            </div>
          ) : null}
          {rows && total > 0 ? (
            <>
              <div className="cx-cwbn">
                <Ic n="info" sm />
                <span>
                  <b>
                    {count(total)} possible {total === 1 ? "escape" : "escapes"}.
                  </b>{" "}
                  Crew is not sure. They aren’t counted unless you confirm them.
                </span>
              </div>
              {rows.map((row) => (
                <div key={row.id} style={{ display: "contents" }}>
                  <Card
                    row={row}
                    busy={busyIds.has(row.id)}
                    cardRef={(node) => {
                      if (node) cardRefs.current.set(row.id, node);
                      else cardRefs.current.delete(row.id);
                    }}
                    onDecide={decide}
                  />
                  {refused?.id === row.id ? (
                    <div className="cx-cwbn cx-red" style={{ margin: "0" }} role="alert">
                      <Ic n="alert" sm />
                      <span>{refused.why}{refused.stale ? " Look again." : ""}</span>
                    </div>
                  ) : null}
                </div>
              ))}
            </>
          ) : null}
          {confirmed.status === "error" ? (
            <div className="cx-cwbn cx-red" style={{ margin: "0" }} role="alert">
              <Ic n="alert" sm />
              <span>Can’t read the confirmed escapes on this device. Nothing was changed, and no escape was counted or removed.</span>
              <span className="cx-acts">
                <button type="button" className="cx-btn" onClick={() => void confirmed.reload()}>Try again</button>
              </span>
            </div>
          ) : null}
          {confirmed.status === "ready" && !(rows && total === 0) ? (
            <div ref={confirmedListRef} style={{ display: "contents" }}>
              <h5 className="cx-t10h5" data-escape-heading="list" tabIndex={-1}>
                Confirmed escapes <span className="cx-t10r">{count(confirmedPages.total)} in all</span>
                {confirmedPages.total > confirmedPages.rows.length ? <span className="cx-t10r"> · Showing {count(confirmedPages.rows.length)} of {count(confirmedPages.total)}</span> : null}
              </h5>
              <EscapeTable
                rows={confirmedPages.rows}
                onOpen={(id) => {
                  const snapshot = confirmedPages.snapshotState();
                  if (!panel && snapshot) {
                    rememberEscapeOpen({ view: "possible", project, state: "confirmed", lastOpenedId: id, snapshot });
                  }
                  window.location.hash = href({ page: "escape", id });
                }}
              />
              <EscapeLogPager
                hasMore={confirmedPages.hasMore}
                loading={confirmedPages.loadingMore}
                error={confirmedPages.moreError}
                shown={confirmedPages.rows.length}
                onLoadMore={confirmedPages.loadMore}
                listRootRef={confirmedListRef}
              />
            </div>
          ) : null}
        </div>
      </div>
    </Frame>
  );
}
