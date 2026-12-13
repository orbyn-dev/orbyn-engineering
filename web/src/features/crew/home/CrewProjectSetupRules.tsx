import { X } from "lucide-react";
import { useRef, useState, type JSX, type KeyboardEvent } from "react";
import { Button } from "../../../ui/controls";
import type { CrewWorkMode, ProjectCrewProfile } from "./crewProfileStore";

export interface SetupRulesCardProps {
  draft: ProjectCrewProfile;
  onWorkMode(workMode: CrewWorkMode): void;
  onStepParallelBots(delta: number): void;
  onAddCheck(command: string): void;
  onRemoveCheck(command: string): void;
}

export function SetupRulesCard({
  draft,
  onWorkMode,
  onStepParallelBots,
  onAddCheck,
  onRemoveCheck,
}: SetupRulesCardProps): JSX.Element {
  const [addingCheck, setAddingCheck] = useState(false);
  const [checkDraft, setCheckDraft] = useState("");
  const workModeRef = useRef<HTMLDivElement>(null);

  const onWorkModeKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (
      event.key !== "ArrowLeft"
      && event.key !== "ArrowRight"
      && event.key !== "ArrowUp"
      && event.key !== "ArrowDown"
    ) {
      return;
    }
    event.preventDefault();
    const next: CrewWorkMode =
      draft.workMode === "isolated" ? "parallel" : "isolated";
    onWorkMode(next);
    requestAnimationFrame(() => {
      workModeRef.current
        ?.querySelector<HTMLElement>(`[data-mode="${next}"]`)
        ?.focus();
    });
  };

  const submitCheck = () => {
    const trimmed = checkDraft.trim();
    if (trimmed && !draft.checks.includes(trimmed)) {
      onAddCheck(trimmed);
    }
    setCheckDraft("");
    setAddingCheck(false);
  };

  return (
    <section className="ch-section-card" aria-label="Workspace rules">
      <div className="ch-rules-list">
        <div className="ch-rule-row">
          <div className="ch-rule-copy">
            <b>Work mode</b>
            <small>
              Parallel lets the lead add temporary Builders for independent tasks.
            </small>
          </div>
          <div
            ref={workModeRef}
            className="segmented"
            role="radiogroup"
            aria-label="Work mode"
            onKeyDown={onWorkModeKeyDown}
          >
            <button
              type="button"
              role="radio"
              data-mode="isolated"
              aria-checked={draft.workMode === "isolated"}
              tabIndex={draft.workMode === "isolated" ? 0 : -1}
              onClick={() => onWorkMode("isolated")}
            >
              Isolated
            </button>
            <button
              type="button"
              role="radio"
              data-mode="parallel"
              aria-checked={draft.workMode === "parallel"}
              tabIndex={draft.workMode === "parallel" ? 0 : -1}
              onClick={() => onWorkMode("parallel")}
            >
              Parallel
            </button>
          </div>
        </div>

        <div className="ch-rule-row">
          <div className="ch-rule-copy">
            <b>Max parallel bots</b>
            <small>Includes Builders, reviewers and other active bots.</small>
          </div>
          <div className="ch-stepper" role="group" aria-label="Max parallel bots">
            <button
              type="button"
              className="ch-stepper-btn"
              aria-label="Decrease max parallel bots"
              disabled={draft.maxParallelBots <= 1}
              onClick={() => onStepParallelBots(-1)}
            >
              −
            </button>
            <span className="ch-stepper-val">{draft.maxParallelBots}</span>
            <button
              type="button"
              className="ch-stepper-btn"
              aria-label="Increase max parallel bots"
              disabled={draft.maxParallelBots >= 8}
              onClick={() => onStepParallelBots(1)}
            >
              +
            </button>
          </div>
        </div>

        <div className="ch-rule-row">
          <div className="ch-rule-copy">
            <b>Checks before closing</b>
            <small>Commands bots must pass before finishing</small>
          </div>
          <div className="ch-checks-wrap">
            {draft.checks.map((check) => (
              <span key={check} className="ch-check-pill">
                <span>{check}</span>
                <button
                  type="button"
                  className="ch-check-remove"
                  aria-label={`Remove ${check}`}
                  onClick={() => onRemoveCheck(check)}
                >
                  <X size={12} aria-hidden="true" />
                </button>
              </span>
            ))}
            {addingCheck ? (
              <form
                className="ch-check-form"
                onSubmit={(event) => {
                  event.preventDefault();
                  submitCheck();
                }}
              >
                <input
                  type="text"
                  className="ch-check-input"
                  aria-label="New check command"
                  placeholder="e.g. npm run lint"
                  value={checkDraft}
                  onChange={(event) => setCheckDraft(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Escape") {
                      setCheckDraft("");
                      setAddingCheck(false);
                    }
                  }}
                  autoFocus
                />
                <Button type="submit" tone="secondary" small>
                  Add
                </Button>
              </form>
            ) : (
              <Button
                tone="quiet"
                small
                onClick={() => setAddingCheck(true)}
              >
                + Add check
              </Button>
            )}
          </div>
        </div>
      </div>
    </section>
  );
}
