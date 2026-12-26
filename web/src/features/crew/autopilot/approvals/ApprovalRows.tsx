import { askedBy, ResultChip } from "./parts";
import type { ApprovalRow } from "./model";

/** The 320 px side panel: each request is a small card. Selecting one opens its chain in Crew. */
export function ApprovalCards({ rows, onSelect }: { rows: ApprovalRow[]; onSelect(id: string): void }) {
  return (
    <ul className="ap-cards" aria-label="Approval log">
      {rows.map((row) => (
        <li key={row.id}>
          <button type="button" className="ap-card" onClick={() => onSelect(row.id)}>
            <span className="ap-card-top">
              <span className="ap-num">{row.time}</span>
              <ResultChip result={row.result} />
            </span>
            <b>{row.title}</b>
            <small>{askedBy(row)}</small>
          </button>
        </li>
      ))}
    </ul>
  );
}
