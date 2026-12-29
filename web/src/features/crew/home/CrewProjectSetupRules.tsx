import { X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type JSX, type KeyboardEvent } from "react";
import type { ChiefCommsMode } from "../../../generated/ChiefCommsMode";
import { NativeButton, NativeSelect, type NativeSelectOption } from "../../../ui/native";
import { projectPolicyView } from "./execution/crewExecutionPolicy";
import type {
  CrewGlobalDefaults,
  CrewThreadMode,
  CrewWorkMode,
  ProjectCrewProfile,
  WorktreeCleanup,
} from "./crewProfileStore";

const SETUP_WORKTREE_CLEANUP_OPTIONS: readonly NativeSelectOption[] = [
  { value: "on_archive", label: "When thread is archived" },
  { value: "on_complete", label: "When task finishes" },
  { value: "manual", label: "Manually" },
];

export interface SetupRulesCardProps {
  draft: ProjectCrewProfile;
  global: CrewGlobalDefaults;
  onWorkMode(workMode: CrewWorkMode): void;
  onStepParallelBots(delta: number): void;
  onAddCheck(command: string): void;
  onRemoveCheck(command: string): void;
  onDefaultThreadMode(mode: CrewThreadMode | null): void;
  onChiefCommsMode(mode: ChiefCommsMode | null): void;
  onChiefWakeCeiling(next: number): void;
  onWorktreeCleanup(cleanup: WorktreeCleanup): void;
}

export function SetupRulesCard({
  draft,
  global,
  onWorkMode,
  onStepParallelBots,
  onAddCheck,
  onRemoveCheck,
  onDefaultThreadMode,
  onChiefCommsMode,
  onChiefWakeCeiling,
  onWorktreeCleanup,
}: SetupRulesCardProps): JSX.Element {
  const [addingCheck, setAddingCheck] = useState(false);
  const [checkDraft, setCheckDraft] = useState("");
  const workModeRef = useRef<HTMLDivElement>(null);
  const threadModeRef = useRef<HTMLDivElement>(null);
  const commsModeRef = useRef<HTMLDivElement>(null);
  const addCheckBtnRef = useRef<HTMLButtonElement>(null);
  const checkInputRef = useRef<HTMLInputElement>(null);
  const pendingFocusRef = useRef<"add-check" | "check-input" | "thread-mode" | "comms-mode" | null>(null);
  const rafRef = useRef<number | null>(null);

  const activeThreadMode: CrewThreadMode = draft.defaultThreadMode ?? global.defaultThreadMode;
  const threadModeOverridden = draft.defaultThreadMode != null;
  const activeCommsMode: ChiefCommsMode = draft.chiefCommsMode ?? global.chiefCommsMode;
  const commsOverridden = draft.chiefCommsMode != null;
  const globalCommsLabel = global.chiefCommsMode === "tool_only" ? "Comms only" : "Standard";
  const activeTurnLimit = draft.turnLimit ?? global.turnLimit;
  const { legacyCeiling, wakeCeiling } = projectPolicyView(draft, activeTurnLimit);
  const activeWorktreeCleanup: WorktreeCleanup = draft.worktreeCleanup ?? global.worktreeCleanup;

  useEffect(() => () => {
    if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
  }, []);

  useLayoutEffect(() => {
    const target = pendingFocusRef.current;
    if (!target) return;
    if (target === "add-check" && addingCheck) return;
    if (target === "thread-mode" && threadModeOverridden) return;
    if (target === "comms-mode" && commsOverridden) return;
    pendingFocusRef.current = null;
    const active = document.activeElement;
    if (active !== null && active !== document.body) return;
    if (target === "add-check") {
      addCheckBtnRef.current?.focus({ preventScroll: true });
    } else if (target === "check-input") {
      checkInputRef.current?.focus({ preventScroll: true });
    } else if (target === "thread-mode") {
      threadModeRef.current?.querySelector<HTMLElement>('[role="radio"][aria-checked="true"]')?.focus({ preventScroll: true });
    } else if (target === "comms-mode") {
      commsModeRef.current?.querySelector<HTMLElement>('[role="radio"][aria-checked="true"]')?.focus({ preventScroll: true });
    }
  }, [draft.checks, addingCheck, threadModeOverridden, commsOverridden]);

  const toggleRadioKeyDown = <T extends string>(
    event: KeyboardEvent<HTMLDivElement>,
    container: React.RefObject<HTMLDivElement | null>,
    current: T,
    first: T,
    second: T,
    onSelect: (next: T) => void,
  ) => {
    if (
      event.key !== "ArrowLeft"
      && event.key !== "ArrowRight"
      && event.key !== "ArrowUp"
      && event.key !== "ArrowDown"
    ) {
      return;
    }
    event.preventDefault();
    const next: T = current === first ? second : first;
    onSelect(next);
    if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      container.current?.querySelector<HTMLElement>(`[data-mode="${next}"]`)?.focus();
    });
  };

  const onWorkModeKeyDown = (event: KeyboardEvent<HTMLDivElement>) =>
    toggleRadioKeyDown(event, workModeRef, draft.workMode, "isolated", "parallel", onWorkMode);

  const submitCheck = () => {
    const trimmed = checkDraft.trim();
    if (trimmed && !draft.checks.includes(trimmed)) {
      onAddCheck(trimmed);
    }
    pendingFocusRef.current = "add-check";
    setCheckDraft("");
    setAddingCheck(false);
  };

  return (
    <section
      className="ch-section-card cr-setup-card"
      aria-label="Workspace rules"
    >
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
                  onClick={() => {
                    pendingFocusRef.current = addingCheck ? "check-input" : "add-check";
                    onRemoveCheck(check);
                  }}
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
                  ref={checkInputRef}
                  type="text"
                  className="ch-check-input"
                  aria-label="New check command"
                  placeholder="e.g. npm run lint"
                  value={checkDraft}
                  onChange={(event) => setCheckDraft(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Escape") {
                      pendingFocusRef.current = "add-check";
                      setCheckDraft("");
                      setAddingCheck(false);
                    }
                  }}
                  autoFocus
                />
                <NativeButton type="submit" variant="secondary" size="sm">
                  Add
                </NativeButton>
              </form>
            ) : (
              <NativeButton
                ref={addCheckBtnRef}
                variant="ghost"
                size="sm"
                onClick={() => setAddingCheck(true)}
              >
                + Add check
              </NativeButton>
            )}
          </div>
        </div>

        <div className="ch-rule-row" id="crew-default-new-thread-mode" tabIndex={-1}>
          <div className="ch-rule-copy">
            <b>Default mode for new threads</b>
            <small>
              New threads start with Crew or a single model.{" "}
              {threadModeOverridden ? "Project override" : "Inherited from global defaults"}.
            </small>
          </div>
          <div className="ch-rule-controls">
            {threadModeOverridden ? (
              <NativeButton
                variant="ghost"
                size="sm"
                onClick={() => {
                  pendingFocusRef.current = "thread-mode";
                  onDefaultThreadMode(null);
                }}
              >
                Use inherited value
              </NativeButton>
            ) : null}
            <div
              ref={threadModeRef}
              className="segmented"
              role="radiogroup"
              aria-label="Default mode for new threads"
              onKeyDown={(event) =>
                toggleRadioKeyDown(event, threadModeRef, activeThreadMode, "team", "solo", onDefaultThreadMode)
              }
            >
              <button
                type="button"
                role="radio"
                data-mode="team"
                aria-checked={activeThreadMode === "team"}
                tabIndex={activeThreadMode === "team" ? 0 : -1}
                onClick={() => onDefaultThreadMode("team")}
              >
                Chief of Staff (Team)
              </button>
              <button
                type="button"
                role="radio"
                data-mode="solo"
                aria-checked={activeThreadMode === "solo"}
                tabIndex={activeThreadMode === "solo" ? 0 : -1}
                onClick={() => onDefaultThreadMode("solo")}
              >
                Solo
              </button>
            </div>
          </div>
        </div>

        <div className="ch-rule-row" id="crew-chief-communication" tabIndex={-1}>
          <div className="ch-rule-copy">
            <b>Chief communication</b>
            <small>
              Keep Chief&apos;s steps in Activity and show only clear updates in chat.{" "}
              {commsOverridden ? "Project override" : `Inherited (${globalCommsLabel})`}.
            </small>
          </div>
          <div className="ch-rule-controls">
            {commsOverridden ? (
              <NativeButton
                variant="ghost"
                size="sm"
                onClick={() => {
                  pendingFocusRef.current = "comms-mode";
                  onChiefCommsMode(null);
                }}
              >
                Inherit ({globalCommsLabel})
              </NativeButton>
            ) : null}
            <div
              ref={commsModeRef}
              className="segmented"
              role="radiogroup"
              aria-label="Chief communication"
              onKeyDown={(event) =>
                toggleRadioKeyDown(event, commsModeRef, activeCommsMode, "standard", "tool_only", onChiefCommsMode)
              }
            >
              <button
                type="button"
                role="radio"
                data-mode="standard"
                aria-checked={activeCommsMode === "standard"}
                tabIndex={activeCommsMode === "standard" ? 0 : -1}
                onClick={() => onChiefCommsMode("standard")}
              >
                Standard
              </button>
              <button
                type="button"
                role="radio"
                data-mode="tool_only"
                aria-checked={activeCommsMode === "tool_only"}
                tabIndex={activeCommsMode === "tool_only" ? 0 : -1}
                onClick={() => onChiefCommsMode("tool_only")}
              >
                Comms only
              </button>
            </div>
          </div>
        </div>

        <div className="ch-rule-row">
          <div className="ch-rule-copy">
            <b>Chief wake ceiling</b>
            <small>
              {legacyCeiling
                ? `Automatic Chief-of-Staff wakes in a row before pausing (kept at ${wakeCeiling} until you save).`
                : "Automatic Chief-of-Staff wakes in a row before pausing."}
            </small>
          </div>
          <div className="ch-rule-controls">
            <div className="ch-stepper" role="group" aria-label="Chief wake ceiling">
              <button
                type="button"
                className="ch-stepper-btn"
                aria-label="Decrease Chief wake ceiling"
                disabled={wakeCeiling <= 1}
                onClick={() => onChiefWakeCeiling(Math.max(1, wakeCeiling - 1))}
              >
                −
              </button>
              <span className="ch-stepper-val" aria-live="polite">{wakeCeiling}</span>
              <button
                type="button"
                className="ch-stepper-btn"
                aria-label="Increase Chief wake ceiling"
                onClick={() => onChiefWakeCeiling(wakeCeiling + 1)}
              >
                +
              </button>
            </div>
            <span className="ch-rule-unit">wakes</span>
          </div>
        </div>

        <div className="ch-rule-row">
          <div className="ch-rule-copy">
            <b>Clean up bot worktrees</b>
            <small>Remove temporary worktree folders automatically after work finishes.</small>
          </div>
          <NativeSelect
            ariaLabel="Clean up bot worktrees"
            options={SETUP_WORKTREE_CLEANUP_OPTIONS}
            value={activeWorktreeCleanup}
            onChange={(value) => onWorktreeCleanup(value as WorktreeCleanup)}
          />
        </div>
      </div>
    </section>
  );
}
