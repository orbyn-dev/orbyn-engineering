import type { JSX } from "react";
import { LinkButton } from "../../../../ui/controls";
import { BotFace } from "../../bot-faces";
import { resolveConfiguredBotAvatar, useCrewProfiles } from "../crewProfileStore";
import type { ActivityRunRow } from "./activityRunRowsModel";
import "./activityRunRows.css";

function RunRow({ row }: { row: ActivityRunRow }): JSX.Element {
  const global = useCrewProfiles((state) => state.global);
  const role = row.botRole ?? "custom";
  const avatar = resolveConfiguredBotAvatar(global, undefined, role);
  return (
    <article className="ch-run-row" role="listitem" data-run-row={row.kind} data-run-tone={row.tone}>
      <BotFace role={role} faceStyle={avatar.faceStyle} shape={avatar.silhouetteShape} color={avatar.color} sunglasses={avatar.sunglasses} phaseSeed={row.id} state={row.tone === "warn" ? "waiting" : "idle"} size={28} halo animated={false} />
      <div className="ch-run-main">
        <div className="ch-run-line">
          <strong>{row.title}</strong>
          <span className="ch-run-pill" data-tone={row.tone}>{row.pill}</span>
        </div>
        <p className="ch-run-meta">{row.meta}</p>
      </div>
      <LinkButton small tone="quiet" href={row.href}>Inspect</LinkButton>
    </article>
  );
}

/** Activity run rows: stale/unknown absent facts produce no row. */
export function ActivityRunRows({ rows }: { rows: readonly ActivityRunRow[] }): JSX.Element | null {
  if (rows.length === 0) return null;
  return (
    <div className="ch-run-wrap">
      <div className="ch-run-list" role="list" aria-label="Run state">
        {rows.map((row) => <RunRow key={row.id} row={row} />)}
      </div>
    </div>
  );
}

/** Return Briefing run-state block; ledger data and Run proof stay separate. */
export function ReturnBriefingRunRows({ rows }: { rows: readonly ActivityRunRow[] }): JSX.Element | null {
  if (rows.length === 0) return null;
  return (
    <div className="cng-card cng-card-surface ch-run-card" role="group" aria-label="Run state">
      <div className="cng-line">
        <h3 className="cng-title">Run state</h3>
      </div>
      <div className="ch-run-list" role="list" aria-label="Run state rows">
        {rows.map((row) => <RunRow key={row.id} row={row} />)}
      </div>
    </div>
  );
}
