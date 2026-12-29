import { useRef } from "react";
import { routeHref, useRoute } from "../../../../product/state/route";
import type { Project } from "../../../../api/types";
import { NETWORK_ERROR, type ApiFailure } from "../../../../api/client";
import { Loading } from "../../../../product/ui/states";
import type { EscapeLog } from "../../../../generated/EscapeLog";
import type { EscapeRow } from "../../../../generated/EscapeRow";
import { useNarrow } from "../../shared/useWidth";
import { Frame } from "../../shared/Frame";
import { Ic } from "../../shared/parts";
import { useCrewHref } from "../../shared/nav";
import { asOf, count, dayMoment, ESCAPES_LIMIT, merges, nameOf, sourceLabel } from "./model";
import { LogHead, PanelHead, type LogVariant } from "./LogHead";
import { EscapeLogPager, EscapeTable, GapChip, StateChip, useEscapeReturnFocus } from "./parts";
import { rememberEscapeOpen, useEscapeLogPages } from "./useEscapes";

/** How many escape cards the 320 px panel draws, as `escape-narrow-panel` does: the first four, and its line says so. */
const PANEL_CARDS = 4;

/** The dash every tile shows while the log can't be read: never a zero, because nothing was measured. */
function DashTiles() {
  return (
    <div className="cx-t10g cx-t10two">
      {["Escapes", "Counted against"].map((label) => (
        <div className="cx-t10c" key={label}>
          <span className="cx-t10l">{label}</span>
          <span className="cx-t10b">—</span>
          <span className="cx-t10f">Not shown while the log can’t be read</span>
        </div>
      ))}
    </div>
  );
}

function LogError({ failure, onRetry, dash }: { failure: ApiFailure; onRetry: () => void; dash: "tiles" | "card" }) {
  const detail = failure.code === NETWORK_ERROR ? failure.message : `${failure.code}: ${failure.message}`;
  const copy = () => {
    try {
      void navigator.clipboard?.writeText(detail).catch(() => undefined);
    } catch {
      /* no clipboard here: the text stays visible below */
    }
  };
  return (
    <>
      <div className="cx-cwbn cx-red" style={{ margin: "0" }} role="alert">
        <Ic n="alert" sm />
        <span>Can’t read escapes. The escape log on this device can’t be read, so nothing is shown. Nothing was changed, and no escape was counted or removed.</span>
        <span className="cx-acts">
          <button type="button" className="cx-ghost" onClick={copy}>Copy the error</button>
          <button type="button" className="cx-btn" onClick={onRetry}>Try again</button>
        </span>
      </div>
      <small style={{ color: "var(--color-muted)" }}>{detail}</small>
      {dash === "tiles" ? (
        <DashTiles />
      ) : (
        <div className="cx-t14card">
          <b>—</b>
          <small>Not shown while the log can’t be read</small>
        </div>
      )}
    </>
  );
}

/** One engine's counts, never added together, with its own low-sample flag. */
function EngineCounts({ log }: { log: EscapeLog }) {
  return (
    <>
      <div className="cx-t10e">
        {log.engines.map((row) => (
          <span key={row.engine}>
            <i>{row.engine}</i>
            <b>
              {count(row.confirmed)} · {count(row.possible)} · {count(row.dismissed)} of {count(row.merges)}
              {row.low_sample ? " · low sample" : ""}
            </b>
          </span>
        ))}
      </div>
      <span className="cx-t10f">Last {log.window_days} days · a rate needs {log.min_merges} merges</span>
    </>
  );
}

/** The live summary tiles: counted escape states and per-engine counts. */
function Tiles({ log }: { log: EscapeLog }) {
  return (
    <div className="cx-t10g cx-t10two">
      <div className="cx-t10c">
        <span className="cx-t10l">Escapes</span>
        <span className="cx-t10b">
          {count(log.confirmed)}
          <small>confirmed</small>
        </span>
        <span className="cx-t10s">{count(log.possible)} possible · {count(log.dismissed)} dismissed, counted apart and never added</span>
        <span className="cx-t10f">
          of {count(log.merges)} merges · last {log.window_days} days{log.low_sample ? " · low sample" : ""}
        </span>
      </div>
      <div className="cx-t10c">
        <span className="cx-t10l">Counted against</span>
        <span className="cx-t10b">Per engine</span>
        <span className="cx-t10s">confirmed · possible · dismissed, of the engine’s merges</span>
        <EngineCounts log={log} />
      </div>
    </div>
  );
}

/** The two live tiles a 640 px window draws: counted states and per-engine counts. */
function WindowTiles({ log }: { log: EscapeLog }) {
  return (
    <div className="cx-t10g cx-t10two">
      <div className="cx-t10c">
        <span className="cx-t10l">Escapes</span>
        <span className="cx-t10b">
          {count(log.confirmed)}
          <small>confirmed</small>
        </span>
        <span className="cx-t10s">{count(log.possible)} possible · {count(log.dismissed)} dismissed, apart</span>
        <span className="cx-t10f">Of {count(log.merges)} merges · last {log.window_days} days{log.low_sample ? " · low sample" : ""}</span>
      </div>
      <div className="cx-t10c">
        <span className="cx-t10l">Counted against</span>
        <span className="cx-t10b">Per engine</span>
        <span className="cx-t10s">confirmed · possible · dismissed, of the engine’s merges</span>
        <EngineCounts log={log} />
      </div>
    </div>
  );
}

/** The one counts card a 320 px panel draws (Crew Designs v79, `escape-narrow-panel`). */
function PanelCountCard({ log }: { log: EscapeLog }) {
  return (
    <div className="cx-t14card">
      <b>{count(log.confirmed)} confirmed</b>
      <small>
        {count(log.possible)} possible · {count(log.dismissed)} dismissed, counted apart. Of {count(log.merges)} merges ·
        last {log.window_days} days.
      </small>
    </div>
  );
}

/** One escape as a card, the facts the read carries and nothing it does not (no merge title, no merge time). */
function EscapeCard({ row, onOpen }: { row: EscapeRow; onOpen(id: string): void }) {
  return (
    <div className="cx-t14card">
      <button type="button" className="cx-linkname" data-escape-id={row.id} onClick={() => onOpen(row.id)}>
        <b>{nameOf(row)}</b>
      </button>
      <div className="cx-t14r">
        <StateChip row={row} />
        <GapChip gap={row.gap} by={row.gap_by} />
      </div>
      <small>{dayMoment(row.found_unix)}</small>
      <small>{sourceLabel(row.source)}</small>
      <small>Counts against {row.engine} · {row.areas.join(" · ")}</small>
    </div>
  );
}

/** The narrow log's rows: one card per escape, newest found first. */
function EscapeCards({ rows, onOpen }: { rows: readonly EscapeRow[]; onOpen(id: string): void }) {
  return (
    <>
      {rows.map((row) => (
        <EscapeCard key={row.id} row={row} onOpen={onOpen} />
      ))}
    </>
  );
}

/** The limit banner, drawn when the log's total is at the core's 5,000 cap. Retention clears the oldest dismissed, then the
 * oldest possible escapes to admit a new one; confirmed escapes, escapes with a check and unclassifiable history are kept, and
 * a log of only kept history refuses. The read carries no kept count and no retention result, so those read Not measured. */
function LimitBanner() {
  return (
    <div className="cx-cwbn cx-amber" role="status">
      <Ic n="alert" sm />
      <span>
        This project holds {count(ESCAPES_LIMIT)} escapes, the limit. Oldest dismissed, then possible, escapes are removed to make room; confirmed escapes and those with checks stay. Kept count: Not measured.
      </span>
    </div>
  );
}

/** What a window with no escape says, at every width. */
function LogEmpty({ log, project }: { log: EscapeLog; project: string }) {
  return (
    <div className="cx-cwstate" style={{ margin: "48px auto 0" }}>
      <b data-escape-heading="list" tabIndex={-1}>No escapes in the last {log.window_days} days</b>
      <p>
        {merges(log.merges)}, and no possible, confirmed or dismissed escape. A revert appears here at once as a
        possible escape; so can a later fix or a failed check Crew notices. A merge you mark is confirmed at once.
      </p>
      <a className="cx-ghost" style={{ height: "28px" }} href={routeHref({ name: "crew", tab: "activity", filter: "reviewer", repo: project })}>Open Reviewer activity</a>
    </div>
  );
}

/** The "What counts as an escape" box of the full log's page. */
function WhatCounts({ log }: { log: EscapeLog }) {
  return (
    <div className="cx-fbx">
      <h6>What counts as an escape</h6>
      <div className="cx-fkv">
        <span>A possible escape</span>
        <b>
          Found by Crew and left for you to confirm: a revert (at once), a later fix on a line the merge added, or a
          repository check that failed on this device after the merge. A forge’s CI status is not read. It is not counted until you confirm it
        </b>
        <span>A confirmed escape</span>
        <b>You confirmed a possible escape, or you marked the merge. Final; cannot be undone</b>
        <span>Dismissed</span>
        <b>You said it is not an escape. It is not counted and not offered again. Final; cannot be undone</b>
        <span>A rate</span>
        <b>
          Not shown yet: the log counts only. A rate needs {log.min_merges} merges and counts confirmed escapes only; possible ones stay apart
        </b>
        <span>What it feeds</span>
        <b>
          A confirmed escape can lower Autopilot from Full to On in affected areas or restart recovery. Possible and
          dismissed escapes do not change Autopilot. The Router doesn’t use escape counts
        </b>
      </div>
    </div>
  );
}

/**
 * Crew Designs v79, `escape-log` with its empty, low-sample and unreadable states, and `escape-limit` (the banner drawn
 * when a project holds its 5,000 escapes), on the real escape log read. `escape-narrow-window`
 * is the same page below 640 px, measured (not chosen by frame id) (two tiles, one card per escape) and `escape-narrow-panel` the 320 px side panel (one counts
 * card, one card per escape), as the design's narrow frames draw. The limit is the core's own cap and the read carries
 * the count, so the page says it is reached only when the count does. Counts are shown apart and never added; there is
 * no rate in this slice, so the tiles omit rate instead of inventing one. The window is the stored one, so the header names
 * it and offers no window of its own. Nothing here sends a write: the person's acts are on the possible list and on the
 * escape's own page.
 */
export function LiveEscapeLog({
  project,
  name,
  projects,
  onPick,
  panel = false,
}: {
  project: string;
  name: string;
  projects: readonly Project[];
  onPick(id: string): void;
  /** The 320 px side panel: an explicit surface, not a width. Every other width is measured. */
  panel?: boolean;
}) {
  const [measure, narrow] = useNarrow();
  const listRootRef = useRef<HTMLDivElement>(null);
  const route = useRoute();
  const inSettings = route.name === "settings";
  const variant: LogVariant = panel ? "panel" : narrow ? "window" : "full";
  const pages = useEscapeLogPages(project, undefined, panel ? undefined : "log");
  const read = pages.read;
  const log = read.status === "ready" ? read.data : null;
  const rows = pages.rows;
  const total = pages.total;
  const href = useCrewHref();
  useEscapeReturnFocus({
    returnTarget: pages.returnTarget,
    ready: read.status === "ready",
    settling: pages.settling,
    rows,
    listRootRef,
    layoutKey: variant,
  });
  const open = (id: string) => {
    const snapshot = pages.snapshotState();
    if (!panel && snapshot) {
      rememberEscapeOpen({ view: "log", project, lastOpenedId: id, snapshot });
    }
    window.location.hash = href({ page: "escape", id });
  };
  return (
    <Frame live panel={panel}>
      {panel ? <PanelHead onOpen={() => { window.location.hash = href({ page: "escapes", project }); }} /> : null}
      <div className="cx-cwpg" ref={measure}>
        {variant === "full" && !inSettings ? (
          <div className="cx-flcr">
            <span>Dashboard</span>
            <Ic n="right" sm />
            <b>Escape log</b>
          </div>
        ) : null}
        <div ref={listRootRef} className="cx-t14pg cx-escape-log">
          <LogHead variant={variant} project={project} name={name} projects={projects} onPick={onPick} read={read} tab="all" coverage />
          {read.status === "loading" ? <Loading label="Reading escapes" rows={variant === "full" ? 4 : 2} /> : null}
          {read.status === "error" ? <LogError failure={read.error} onRetry={() => void read.reload()} dash={variant === "full" ? "tiles" : "card"} /> : null}
          {log ? (
            <>
              {variant === "full" ? (
                <span className="cx-t10f" style={{ margin: "0", color: "var(--color-muted)", fontSize: "11.5px" }}>As of {asOf(log.as_of)}</span>
              ) : null}
              {log.low_sample ? (
                <div className="cx-cwbn">
                  <Ic n="info" sm />
                  <span>
                    Fewer than {count(log.min_merges)} merges in the last {log.window_days} days ({count(log.merges)}). The log counts what is there; a rate is not shown.
                  </span>
                </div>
              ) : null}
              {total >= ESCAPES_LIMIT ? <LimitBanner /> : null}
              {total === 0 ? (
                <LogEmpty log={log} project={project} />
              ) : variant === "full" ? (
                <>
                  <Tiles log={log} />
                  <h5 className="cx-t10h5" data-escape-heading="list" tabIndex={-1}>
                    The escapes <span className="cx-t10r">{count(total)} in all</span>
                    {total > rows.length ? <span className="cx-t10r"> · Showing {count(rows.length)} of {count(total)}</span> : null}
                  </h5>
                  <EscapeTable rows={rows} onOpen={open} />
                  <EscapeLogPager
                    hasMore={pages.hasMore}
                    loading={pages.loadingMore}
                    error={pages.moreError}
                    shown={rows.length}
                    onLoadMore={pages.loadMore}
                    listRootRef={listRootRef}
                  />
                  <WhatCounts log={log} />
                </>
              ) : (
                <>
                  {variant === "window" ? <WindowTiles log={log} /> : <PanelCountCard log={log} />}
                  <EscapeCards rows={variant === "panel" ? rows.slice(0, PANEL_CARDS) : rows} onOpen={open} />
                  <small style={{ color: "var(--color-muted)", fontSize: "11.5px" }}>
                    {variant === "panel"
                      ? `Showing ${count(Math.min(rows.length, PANEL_CARDS))} of ${count(total)}. The table, the timeline of an escape and its check are behind Open in Crew.`
                      : `Showing ${count(rows.length)} of ${count(total)} · newest found first`}
                  </small>
                  {variant === "window" ? (
                    <EscapeLogPager
                      hasMore={pages.hasMore}
                      loading={pages.loadingMore}
                      error={pages.moreError}
                      shown={rows.length}
                      onLoadMore={pages.loadMore}
                      listRootRef={listRootRef}
                    />
                  ) : null}
                </>
              )}
            </>
          ) : null}
        </div>
      </div>
    </Frame>
  );
}
