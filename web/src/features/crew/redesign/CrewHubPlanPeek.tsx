import { Check, Circle, Pause, Play } from "lucide-react";
import { useState, type FormEvent, type JSX } from "react";
import { useModelStore } from "../../../product/state/modelStore";
import { NativeButton, StatusPill, type StatusPillTone } from "../../../ui/native";
import { BotFace, type BotRole } from "../bot-faces";
import { when } from "../flow/live/model";
import { toWireProvider } from "../home/crewProfileCodec";
import { formatCrewModelLabel } from "../home/crewProfileStore";
import { friendlyTaskTitle } from "../home/crewFormat";
import type { TeamSnapshot } from "../home/useCrewTeamPresence";
import type { NeedsState } from "../needsyou/useNeedsYou";
import {
  isActiveBotState,
  shortRoleOwnerLabel,
  standbyPlanStepLabel,
  type ResolvedCrewRoleCard,
} from "./crewRedesignModel";

export interface CrewHubPlanPeekProps {
  cards: readonly ResolvedCrewRoleCard[];
  selectedRoleId: string | null;
  team: TeamSnapshot;
  needs: NeedsState | undefined;
  animated: boolean;
  onSteerBot?(roleId: string, message: string): void;
}

type PlanStepStatus = "done" | "working" | "waiting" | "failed" | "pending";

interface PlanStep {
  id: string;
  label: string;
  owner: string;
  canonical: BotRole;
  status: PlanStepStatus;
}

function buildPlanSteps(
  cards: readonly ResolvedCrewRoleCard[],
  team: TeamSnapshot,
): PlanStep[] {
  return cards.map((card) => {
    const latestResult = team.results.find((result) => result.role === card.canonical);
    let status: PlanStepStatus = "pending";
    if (card.state === "failed") {
      status = "failed";
    } else if (card.state === "waiting") {
      status = "waiting";
    } else if (isActiveBotState(card.state)) {
      status = "working";
    } else if (latestResult && latestResult.label === "Done") {
      status = "done";
    }

    const label =
      card.sessions.length > 0
        ? friendlyTaskTitle(card.sessions[0]!.threadTitle, card.taskLine)
        : latestResult
          ? latestResult.title
          : standbyPlanStepLabel(card.canonical, card.role.responsibility);

    return {
      id: card.role.id,
      label,
      owner: shortRoleOwnerLabel(card.canonical, card.role.name),
      canonical: card.canonical,
      status,
    };
  });
}

function buildSinceYouLeftSummary(
  needs: NeedsState | undefined,
  doneCount: number,
  activeCount: number,
): string {
  const waitingNeeds = needs?.status === "ready" ? needs.items.length : 0;
  const parts: string[] = [];
  if (doneCount > 0) parts.push(`${doneCount} completed`);
  if (activeCount > 0) parts.push(`${activeCount} running`);
  if (waitingNeeds > 0) parts.push(`${waitingNeeds} waiting on you`);
  if (parts.length === 0) {
    return "Crew is on standby — start a thread to sync a live plan.";
  }
  return parts.join(" · ");
}

/**
 * 2-column airy hairline section below the Collaboration Strip:
 * Left: Auto Session Plan with progress bar, role-owned checklist, and Since you left footer.
 * Right: Live Bot Session Peek with Pause/Resume control and Steer input.
 */
export function CrewHubPlanPeek({
  cards,
  selectedRoleId,
  team,
  needs,
  animated,
  onSteerBot,
}: CrewHubPlanPeekProps): JSX.Element | null {
  const byEngine = useModelStore((state) => state.byEngine);
  const [pausedRoles, setPausedRoles] = useState<Record<string, boolean>>({});
  const [steerDraft, setSteerDraft] = useState("");
  const [steerLog, setSteerLog] = useState<Record<string, string[]>>({});

  if (cards.length === 0) return null;

  const selectedCard =
    cards.find((card) => card.role.id === selectedRoleId) ?? cards[0]!;
  const isPaused = Boolean(pausedRoles[selectedCard.role.id]);
  const notes = steerLog[selectedCard.role.id] ?? [];

  const steps = buildPlanSteps(cards, team);
  const doneCount = steps.filter((step) => step.status === "done").length;
  const activeCount = steps.filter((step) => step.status === "working").length;
  const progressPct =
    steps.length === 0
      ? 0
      : Math.round(((doneCount + activeCount * 0.5) / steps.length) * 100);
  const revision = Math.max(1, team.sessions.length + team.results.length + 1);
  const sinceYouLeft = buildSinceYouLeftSummary(needs, doneCount, activeCount);

  const peekState = isPaused ? "waiting" : selectedCard.state;
  const peekTone: StatusPillTone = isPaused ? "waiting" : selectedCard.tone;
  const peekLabel = isPaused ? "Paused" : selectedCard.pillLabel;
  const primarySession = selectedCard.sessions[0] ?? null;
  const modelLabel = formatCrewModelLabel(
    selectedCard.role.model,
    byEngine[toWireProvider(selectedCard.role.provider)]?.models,
  );

  const togglePause = () => {
    setPausedRoles((prev) => ({
      ...prev,
      [selectedCard.role.id]: !prev[selectedCard.role.id],
    }));
  };

  const handleSteerSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const trimmed = steerDraft.trim();
    if (!trimmed) return;
    setSteerLog((prev) => ({
      ...prev,
      [selectedCard.role.id]: [...(prev[selectedCard.role.id] ?? []).slice(-2), trimmed],
    }));
    setSteerDraft("");
    onSteerBot?.(selectedCard.role.id, trimmed);
  };

  return (
    <section
      className="cr-plan-peek"
      aria-label="Session plan and live bot peek"
    >
      <article className="cr-panel cr-plan-panel" aria-label="Auto session plan">
        <div className="cr-panel-head">
          <div className="cr-panel-title-group">
            <h2 className="cr-panel-title">Session plan</h2>
            <StatusPill
              tone={activeCount > 0 ? "working" : "preview"}
              label={`Rev ${revision} · Auto-synced`}
            />
          </div>
          <span className="cr-progress-count">
            {doneCount} / {steps.length}
          </span>
        </div>

        <div className="cr-progress-row">
          <div
            className="cr-progress-track"
            role="progressbar"
            aria-label="Session plan progress"
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={progressPct}
          >
            <div
              className="cr-progress-fill"
              style={{ transform: `scaleX(${progressPct / 100})` }}
            />
          </div>
        </div>

        <ul className="cr-plan-list">
          {steps.map((step) => (
            <li
              key={step.id}
              className="cr-plan-item"
              data-status={step.status}
            >
              <span className="cr-plan-check" aria-hidden="true">
                {step.status === "done" ? (
                  <Check size={12} strokeWidth={1.5} />
                ) : (
                  <Circle size={10} strokeWidth={1.5} />
                )}
              </span>
              <span className="cr-plan-step-label">{step.label}</span>
              <span
                className="cr-role-pill"
                data-role={step.canonical}
              >
                {step.owner}
              </span>
            </li>
          ))}
        </ul>

        <footer className="cr-plan-footer">
          <span className="cr-plan-footer-label">Since you left</span>
          <span className="cr-plan-footer-copy">{sinceYouLeft}</span>
        </footer>
      </article>

      <article
        className="cr-panel cr-peek-panel"
        aria-label={`Live peek: ${selectedCard.role.name}`}
      >
        <div className="cr-panel-head">
          <div className="cr-peek-identity">
            <BotFace
              role={selectedCard.canonical}
              faceStyle={selectedCard.role.faceStyle}
              state={peekState}
              size={28}
              halo
              animated={animated && !isPaused && !selectedCard.unavailable}
              phaseSeed={selectedCard.role.id}
            />
            <div className="cr-peek-titles">
              <h2 className="cr-panel-title">{selectedCard.role.name}</h2>
              <span className="cr-peek-meta">
                {selectedCard.role.provider} · {modelLabel}
              </span>
            </div>
          </div>

          <div className="cr-peek-controls">
            <StatusPill tone={peekTone} label={peekLabel} />
            <NativeButton
              variant="secondary"
              size="sm"
              className="cr-pill-btn"
              icon={
                isPaused ? (
                  <Play size={12} strokeWidth={1.5} />
                ) : (
                  <Pause size={12} strokeWidth={1.5} />
                )
              }
              onClick={togglePause}
            >
              {isPaused ? "Resume" : "Pause"}
            </NativeButton>
          </div>
        </div>

        <div className="cr-peek-activity">
          {isPaused ? (
            <p className="cr-peek-line">
              Peek updates are paused for {selectedCard.role.name}. Click Resume to
              continue live monitoring.
            </p>
          ) : primarySession ? (
            <>
              <p className="cr-peek-line cr-peek-line-primary">
                {friendlyTaskTitle(primarySession.threadTitle, "Active session")}
              </p>
              <p className="cr-peek-line">
                {primarySession.label} · Updated{" "}
                <time dateTime={primarySession.updatedAt}>
                  {when(primarySession.updatedAt)}
                </time>
              </p>
            </>
          ) : (
            <>
              <p className="cr-peek-line cr-peek-line-primary">
                {selectedCard.taskLine}
              </p>
              <p className="cr-peek-line">
                Standing by — select another bot above or send a steer note below.
              </p>
            </>
          )}

          {notes.length > 0 ? (
            <ul className="cr-steer-log" aria-label="Queued steer notes">
              {notes.map((note, idx) => (
                <li key={`${idx}-${note}`} className="cr-steer-note">
                  <span className="cr-steer-tag">Steer</span>
                  <span>{note}</span>
                </li>
              ))}
            </ul>
          ) : null}
        </div>

        <form className="cr-steer-form" onSubmit={handleSteerSubmit}>
          <input
            type="text"
            className="cr-steer-input"
            aria-label={`Steer ${selectedCard.role.name}`}
            placeholder={`Steer ${selectedCard.role.name}…`}
            value={steerDraft}
            onChange={(event) => setSteerDraft(event.target.value)}
          />
          <NativeButton
            type="submit"
            variant="primary"
            size="sm"
            className="cr-pill-btn"
            disabled={!steerDraft.trim()}
          >
            Send
          </NativeButton>
        </form>
      </article>
    </section>
  );
}
