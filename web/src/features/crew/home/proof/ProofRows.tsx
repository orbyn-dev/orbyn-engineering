import type { JSX } from "react";
import { LinkButton } from "../../../../ui/controls";
import { BotFace } from "../../bot-faces";
import { resolveConfiguredBotAvatar, useCrewProfiles } from "../crewProfileStore";
import type { ProofRow } from "./proofRowsModel";
import "./proofRows.css";

/** Freshness/receipt pills. Green is reserved for device-verified Run proof; these rows never claim it. */
function ProofPills({ row }: { row: ProofRow }): JSX.Element {
  return (
    <span className="ch-proof-pills">
      <span className="ch-proof-pill" data-tone={row.pillTone}>{row.statusLabel}</span>
      {row.historical ? <span className="ch-proof-pill" data-tone="historical">Historical</span> : null}
    </span>
  );
}

/** Activity proof rows: `Proof · <task>`, meta, `Open proof` -> the Run-page Run tab. */
export function ActivityProofRows({ rows }: { rows: readonly ProofRow[] }): JSX.Element | null {
  const global = useCrewProfiles((state) => state.global);
  if (rows.length === 0) return null;
  return (
    <div className="ch-pv-list ch-proof-list" role="list" aria-label="Run proof">
      {rows.map((row) => {
        const role = row.botRole ?? "custom";
        const avatar = resolveConfiguredBotAvatar(global, undefined, role);
        return (
          <article
            key={row.id}
            className="ch-pv-row ch-proof-row"
            role="listitem"
            data-proof-state={row.state}
            data-proof-claim={row.passClaim}
          >
            <BotFace role={role} faceStyle={avatar.faceStyle} shape={avatar.silhouetteShape} color={avatar.color} sunglasses={avatar.sunglasses} phaseSeed={row.taskId} state={row.state === "stale" ? "waiting" : "idle"} size={28} halo animated={false} />
          <div className="ch-pv-main">
            <div className="ch-pv-title">
              <b>{row.title}</b>
              <ProofPills row={row} />
            </div>
            <span className="ch-pv-meta">{row.activityMeta}</span>
          </div>
          <div className="ch-pv-actions">
            <LinkButton small tone="secondary" href={row.href}>Open proof</LinkButton>
          </div>
          </article>
        );
      })}
    </div>
  );
}

/** Return Briefing task-receipt rows under their own `Run proof` block (separate from the ledger card). */
export function ReturnBriefingProofRows({ rows }: { rows: readonly ProofRow[] }): JSX.Element | null {
  if (rows.length === 0) return null;
  return (
    <div className="cng-proof" role="group" aria-label="Run proof">
      <div className="cng-line">
        <strong>Run proof</strong>
      </div>
      <ul className="cng-proof-list">
        {rows.map((row) => (
          <li
            key={row.id}
            className="cng-proof-row"
            data-proof-state={row.state}
            data-proof-claim={row.passClaim}
          >
            <div className="cng-proof-main">
              <div className="cng-line">
                <strong>{row.briefingLabel}</strong>
                <ProofPills row={row} />
              </div>
              <p className="cng-muted">{row.briefingMeta}</p>
            </div>
            <LinkButton small tone="secondary" href={row.href}>Open proof</LinkButton>
          </li>
        ))}
      </ul>
    </div>
  );
}
