import "../../shared/design.css";
import "./review.css";
import { plural } from "../../../../lib/format";
import { CrewFrame } from "./CrewFrame";
import { Box, EmptyState, RiskChip, Status, Tag, type StatusTone } from "./Parts";
import type { ForecastData, MergeQueueConflict, MergeQueueData, MergeQueueForecast, MergeQueueRow, RowState } from "./model";

const TONE: Record<RowState, StatusTone> = { merged: "ok", running: "info", waiting: "neutral", removed: "err" };

function ForecastBar({ forecast, reloading }: { forecast: MergeQueueForecast; reloading?: boolean }) {
  let detail: string;
  if (forecast.state === "conflicting") {
    const scope = forecast.partial
      ? `of ${forecast.checked} of ${forecast.candidates} candidates`
      : forecast.checked > 0
        ? `of ${plural(forecast.checked, "candidate", "candidates")}`
        : "";
    detail = `Provisional dry-run${scope ? ` ${scope}` : ""} — queue order and risk are unchanged.`;
  } else if (forecast.state === "clear") {
    const base = `${plural(forecast.checked, "candidate", "candidates")} dry-run checked`;
    detail = forecast.partial ? `${base} of ${forecast.candidates} candidates` : base;
  } else {
    detail = forecast.candidates === 0 ? "No queued candidates to check." : "No dry-run conflict check yet for queued candidates.";
  }
  return (
    <div className="crew-mq-fc" role="status">
      {forecast.state === "conflicting" ? (
        <Tag tone="am">
          {forecast.conflictCount > 0
            ? `Conflict forecast · ${plural(forecast.conflictCount, "conflict", "conflicts")}`
            : "Conflict forecast"}
        </Tag>
      ) : forecast.state === "clear" ? (
        <Status tone="ok">{forecast.partial ? "Forecast clear (partial)" : "Forecast clear"}</Status>
      ) : (
        <Tag tone="lo">Forecast unchecked</Tag>
      )}
      <span className="crew-mq-fc-text">{detail}</span>
      {reloading ? <Tag tone="lo">Refreshing…</Tag> : null}
    </div>
  );
}

function ConflictDetail({ conflict }: { conflict: MergeQueueConflict }) {
  const shown = conflict.paths.slice(0, 3);
  const extra = conflict.paths.length - shown.length;
  return (
    <span className="crew-mq-conflict">
      <Tag tone="am">Provisional conflict</Tag>
      {shown.length > 0 ? (
        <span className="crew-mq-paths">
          {shown.map((path, index) => (
            <code key={`${path}-${index}`} className="crew-mq-path">{path}</code>
          ))}
          {extra > 0 ? <span>+{extra} more</span> : null}
        </span>
      ) : (
        <span className="crew-mq-paths">Conflicting paths not reported</span>
      )}
    </span>
  );
}

function Row({ row }: { row: MergeQueueRow }) {
  return (
    <li className={`crew-mq${row.state === "running" ? " crew-mq-run" : ""}${row.state === "removed" ? " crew-mq-out" : ""}`}>
      <span className="crew-n" aria-label={`Position ${row.n}`}>
        {row.n}
      </span>
      <div>
        <b>{row.title}</b>
        <small>{row.detail}</small>
        {row.conflict ? <ConflictDetail conflict={row.conflict} /> : null}
      </div>
      <Status tone={TONE[row.state]} working={row.state === "running"}>
        {row.status}
      </Status>
      <RiskChip tier={row.tier} />
    </li>
  );
}

function CompactCard({ row, onOpenInCrew }: { row: MergeQueueRow; onOpenInCrew?(row?: MergeQueueRow): void }) {
  const className = `crew-mq-card${row.state === "running" ? " crew-mq-run" : ""}${row.state === "removed" ? " crew-mq-out" : ""}`;
  const content = (
    <>
      <span className="crew-panel-line">
        <span className="crew-n" aria-label={`Position ${row.n}`}>
          {row.n}
        </span>
        <Status tone={TONE[row.state]} working={row.state === "running"}>
          {row.status}
        </Status>
        <RiskChip tier={row.tier} />
      </span>
      <b>{row.title}</b>
      {row.detail ? <small>{row.detail}</small> : null}
      {row.conflict ? <ConflictDetail conflict={row.conflict} /> : null}
    </>
  );
  return (
    <li>
      {onOpenInCrew ? (
        <button type="button" className={className} onClick={() => onOpenInCrew(row)}>
          {content}
        </button>
      ) : (
        <div className={className}>{content}</div>
      )}
    </li>
  );
}

export function MergeQueueList({
  data,
  compact,
  reloading,
  onOpenInCrew,
}: {
  data: MergeQueueData;
  compact?: boolean;
  reloading?: boolean;
  onOpenInCrew?(row?: MergeQueueRow): void;
}) {
  if (compact) {
    return (
      <section className="crew-mq-compact" aria-label={data.heading}>
        <div className="crew-mq-compact-head">
          <span>{data.summary}</span>
        </div>
        {data.forecast ? <ForecastBar forecast={data.forecast} reloading={reloading} /> : null}
        <ol className="crew-mq-cards" aria-label={data.heading}>
          {data.rows.map((row) => (
            <CompactCard key={row.n} row={row} onOpenInCrew={onOpenInCrew} />
          ))}
        </ol>
      </section>
    );
  }
  return (
    <div className="crew-rpg">
      <div className="crew-pm">
        <section className="crew-clist" aria-label={data.heading}>
          <div className="crew-lh">
            <b>{data.heading}</b>
            <span>{data.summary}</span>
          </div>
          {data.forecast ? <ForecastBar forecast={data.forecast} reloading={reloading} /> : null}
          <ol>
            {data.rows.map((row) => (
              <Row key={row.n} row={row} />
            ))}
          </ol>
        </section>
      </div>
      <div className="crew-ps">
        {data.notes.map((note) => (
          <section key={note.heading} className="crew-nv" aria-label={note.heading}>
            <h6>{note.heading}</h6>
            {note.items ? (
              <ul>
                {note.items.map((line) => (
                  <li key={line}>{line}</li>
                ))}
              </ul>
            ) : null}
            {note.text ? <span className="crew-cmn">{note.text}</span> : null}
          </section>
        ))}
      </div>
    </div>
  );
}

const HEALTH = "Main is healthy · watched since 09:00";

export function MergeQueueScreen({ data }: { data: MergeQueueData }) {
  return (
    <CrewFrame tab="Review" tool="merge" reviewCount={7} mergeCount={data.rows.length || undefined} health={HEALTH}>
      <MergeQueueList data={data} />
    </CrewFrame>
  );
}

export function MergeQueueEmptyScreen() {
  return (
    <CrewFrame tab="Review" tool="merge" reviewCount={7} health={HEALTH}>
      <EmptyState heading="Nothing in the merge queue" text="Verified work joins here, in order. Each candidate is checked again on the combined state before main moves." />
    </CrewFrame>
  );
}

/** The conflict forecast before work starts: which two tasks overlap, why, and what the router did about it. */
export function ForecastScreen({ data }: { data: ForecastData }) {
  return (
    <CrewFrame tab="Review" tool="merge" reviewCount={7} mergeCount={3} health={HEALTH}>
      <div className="crew-pad crew-stack">
        <section className="crew-pos" aria-label={data.headline}>
          <div className="crew-phd">
            <b>{data.headline}</b>
            <span className="crew-tag">Before work starts</span>
            <span className="crew-pv crew-pv-planned" title="Planned: the service finds a conflict when a merge is tried; it has no forecast from the dependency graph yet">Planned</span>
          </div>
          <p className="crew-cl">{data.conflict}</p>
          <Box>
            <dl className="crew-kv crew-kv-wide">
              {data.facts.map((fact) => (
                <div key={fact.label}>
                  <dt>{fact.label}</dt>
                  <dd>{fact.value}</dd>
                </div>
              ))}
            </dl>
          </Box>
        </section>
        <section className="crew-clist" aria-label="Planned order">
          <div className="crew-lh">
            <b>Planned order</b>
            <span>{data.order.length} tasks</span>
          </div>
          <ol>
            {data.order.map((row) => (
              <li key={row.n} className="crew-mq crew-mq-forecast">
                <span className="crew-n">{row.n}</span>
                <div>
                  <b>{row.title}</b>
                  <small>{row.detail}</small>
                </div>
                <Status tone={row.running ? "info" : "neutral"} working={row.running}>
                  {row.status}
                </Status>
              </li>
            ))}
          </ol>
        </section>
        <Box heading={data.why.heading}>
          <p>{data.why.text}</p>
        </Box>
      </div>
    </CrewFrame>
  );
}
