import { routeHref } from "../../../product/state/route";
import { costText, mergesOf, rate, type AreaRow, type DashModel, type EngineRow } from "./model";

const GRID_ENGINE = "minmax(0,1.3fr) minmax(0,1.3fr) minmax(0,1fr) minmax(0,1.1fr)";
const GRID_ENGINE_NO_COST = "minmax(0,1.3fr) minmax(0,1.2fr) minmax(0,1fr)";
const GRID_AREA = "minmax(0,1.3fr) minmax(0,1.6fr) minmax(0,1fr)";

function OpenTrust() {
  return (
    <a className="cx-t10r" href={routeHref({ name: "crew", tab: "trust" })} style={{ color: "inherit" }}>
      Open Trust
    </a>
  );
}

/** "76% merged without you · 16 of 21", or "3 of 5 merged without you · too few for a rate"; `null` shows the merge count only. */
function autonomyCell(row: { merges: number; unaided: number | null }, minRate: number) {
  if (row.unaided === null) return <b>{mergesOf(row.merges)}</b>;
  const r = rate(row.unaided, row.merges, minRate);
  return <><b>{mergesOf(row.merges)}</b><small>{r.pct ? `${r.pct} merged without you · ${r.of}` : `${r.of} merged without you · ${r.few}`}</small></>;
}

function revertCell(row: { merges: number; reverted: number }, minRate: number) {
  const r = rate(row.reverted, row.merges, minRate);
  return <><b>{r.of}</b><small>{r.pct ? `reverted · ${r.pct}` : r.few}</small></>;
}

function EngineLine({ row, minRate, showCost }: { row: EngineRow; minRate: number; showCost: boolean }) {
  return (
    <>
      <div><b>{row.model ? `${row.name} · ${row.model}` : row.name}</b></div>
      <div>{autonomyCell(row, minRate)}</div>
      <div>{revertCell(row, minRate)}</div>
      {showCost ? (
        <div>
          {row.cost ? <><b>{costText(row.cost)}</b><small>{row.name}’s own unit</small></> : <small>No cost reported</small>}
        </div>
      ) : null}
    </>
  );
}

/** Merges, autonomy, reverts and cost by engine. Cost is in each engine's own unit and is never added into one figure. */
export function EngineTable({ model }: { model: DashModel }) {
  if (model.engines.length === 0) return null;
  const hasAutonomy = model.engines.some((row) => row.unaided !== null);
  const showCost = model.source !== "trust";
  const headers = ["Engine", hasAutonomy ? "Autonomy" : "Merges", "Reverts", ...(showCost ? ["Cost"] : [])];
  return (
    <>
      <h5 className="cx-t10h5" aria-level={3}>By engine<OpenTrust /></h5>
      <div className="cx-aptb" style={{ gridTemplateColumns: showCost ? GRID_ENGINE : GRID_ENGINE_NO_COST }}>
        {headers.map((name) => <div key={name} className="cx-h">{name}</div>)}
        {model.engines.map((row, at) => <EngineLine key={`${row.name}-${at}`} row={row} minRate={model.minRate} showCost={showCost} />)}
      </div>
    </>
  );
}

function AreaLine({ row, minRate }: { row: AreaRow; minRate: number }) {
  return (
    <>
      <div><b>{row.name}</b></div>
      <div>{autonomyCell(row, minRate)}</div>
      <div>{revertCell(row, minRate)}</div>
    </>
  );
}

/** Merges and reverts by area. Cost is not split by area: one area's work can use engines counted in different units. */
export function AreaTable({ model }: { model: DashModel }) {
  if (model.areas.length === 0) return null;
  const hasAutonomy = model.areas.some((row) => row.unaided !== null);
  return (
    <>
      <h5 className="cx-t10h5" aria-level={3}>By area<OpenTrust /></h5>
      <div className="cx-aptb" style={{ gridTemplateColumns: GRID_AREA }}>
        {["Area", hasAutonomy ? "Autonomy" : "Merges", "Reverts"].map((name) => <div key={name} className="cx-h">{name}</div>)}
        {model.areas.map((row, at) => <AreaLine key={`${row.name}-${at}`} row={row} minRate={model.minRate} />)}
      </div>
      {model.truncated ? <small className="cx-t10f">More rows exist than are listed.</small> : null}
    </>
  );
}
