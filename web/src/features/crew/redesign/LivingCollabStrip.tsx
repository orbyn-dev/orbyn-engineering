import { Fragment, type JSX } from "react";
import { StatusPill, type StatusPillTone } from "../../../ui/native";
import { BotFace } from "../bot-faces";
import {
  isActiveBotState,
  shortRoleOwnerLabel,
  type ResolvedCrewRoleCard,
} from "./crewRedesignModel";

export interface LivingCollabStripProps {
  cards: readonly ResolvedCrewRoleCard[];
  selectedRoleId: string | null;
  animated: boolean;
  onSelectRole(roleId: string): void;
}

function summarizeStripStatus(
  cards: readonly ResolvedCrewRoleCard[],
): { tone: StatusPillTone; label: string } {
  if (cards.some((card) => card.tone === "failed")) {
    return { tone: "failed", label: "Needs attention" };
  }
  if (cards.some((card) => card.state === "waiting")) {
    return { tone: "waiting", label: "Waiting on you" };
  }
  const activeCount = cards.filter((card) => isActiveBotState(card.state)).length;
  if (activeCount > 0) {
    return {
      tone: "working",
      label: activeCount > 1 ? `${activeCount} collaborating` : "Active handoff",
    };
  }
  return { tone: "preview", label: "Standby" };
}

/**
 * Signature Living Team Collaboration Strip: compact 20px BotFace avatars linked by
 * GPU-only handoff connectors, borderless StatusPill badges, and click-to-peek selection.
 */
export function LivingCollabStrip({
  cards,
  selectedRoleId,
  animated,
  onSelectRole,
}: LivingCollabStripProps): JSX.Element | null {
  if (cards.length === 0) return null;
  const summary = summarizeStripStatus(cards);

  return (
    <section
      className="cr-collab-strip"
      role="region"
      aria-label="Team collaboration"
    >
      <div className="cr-collab-meta">
        <span className="cr-collab-eyebrow">Live handoff</span>
        <StatusPill tone={summary.tone} label={summary.label} />
      </div>

      <div className="cr-collab-pipeline" role="group" aria-label="Collaboration pipeline">
        {cards.map((card, index) => {
          const selected = card.role.id === selectedRoleId;
          const next = cards[index + 1];
          const connectorActive =
            Boolean(next) &&
            (isActiveBotState(card.state) || isActiveBotState(next!.state));
          const shortName = shortRoleOwnerLabel(card.canonical, card.role.name);

          return (
            <Fragment key={card.role.id}>
              <button
                type="button"
                className="cr-collab-node"
                aria-pressed={selected}
                aria-label={`Peek ${card.role.name} (${card.pillLabel})`}
                data-selected={selected ? "true" : "false"}
                data-role={card.canonical}
                data-active={isActiveBotState(card.state) ? "true" : "false"}
                onClick={() => onSelectRole(card.role.id)}
              >
                <BotFace
                  role={card.canonical}
                  faceStyle={card.role.faceStyle}
                  state={card.state}
                  size={24}
                  halo={false}
                  animated={animated && !card.unavailable}
                  phaseSeed={card.role.id}
                  className="cr-collab-face"
                />
                <span className="cr-collab-name">{shortName}</span>
                <StatusPill
                  tone={card.tone}
                  label={card.pillLabel}
                  className="cr-collab-pill"
                />
              </button>

              {index < cards.length - 1 ? (
                <span
                  className="cr-collab-connector"
                  aria-hidden="true"
                  data-active={connectorActive && animated ? "true" : "false"}
                >
                  <span className="cr-collab-track" />
                  <span className="cr-collab-pulse" />
                  <span className="cr-collab-arrow">›</span>
                </span>
              ) : null}
            </Fragment>
          );
        })}
      </div>
    </section>
  );
}
