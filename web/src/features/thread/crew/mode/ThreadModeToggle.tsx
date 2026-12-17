import { useRef, type KeyboardEvent } from "react";
import type { CrewThreadMode } from "../../../crew";
import "../crewThread.css";

export interface ThreadModeToggleProps {
  mode: CrewThreadMode;
  disabled?: boolean;
  teamDisabled?: boolean;
  teamTitle?: string;
  onChange: (next: CrewThreadMode) => void;
}

/** Segmented Team | Solo selector paired with the Chief of Staff icon in a composer bar. */
export function ThreadModeToggle({
  mode,
  disabled = false,
  teamDisabled = false,
  teamTitle,
  onChange,
}: ThreadModeToggleProps) {
  const teamRef = useRef<HTMLButtonElement>(null);
  const soloRef = useRef<HTMLButtonElement>(null);
  const teamOff = disabled || teamDisabled;
  const resolvedTeamTitle = teamDisabled
    ? (teamTitle ?? "Set up Crew for this project to use Team mode")
    : "Chief of Staff with Project Crew delegation";

  const handleKeyDown = (current: CrewThreadMode, event: KeyboardEvent<HTMLButtonElement>) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    if (disabled) return;
    const next: CrewThreadMode = current === "team" ? "solo" : "team";
    if (next === "team" && teamDisabled) return;
    (next === "team" ? teamRef : soloRef).current?.focus();
    onChange(next);
  };

  const teamTabIndex = !teamOff && mode === "team" ? 0 : -1;
  const soloTabIndex = !disabled && (teamDisabled || mode === "solo") ? 0 : -1;

  return (
    <div className="crew-tseg" role="tablist" aria-label="Reply scope">
      <button
        ref={teamRef}
        type="button"
        role="tab"
        className={mode === "team" ? "crew-tseg-btn is-active" : "crew-tseg-btn"}
        aria-selected={mode === "team"}
        tabIndex={teamTabIndex}
        disabled={teamOff}
        title={resolvedTeamTitle}
        onClick={() => {
          if (!teamOff && mode !== "team") onChange("team");
        }}
        onKeyDown={(event) => handleKeyDown("team", event)}
      >
        Team
      </button>
      <button
        ref={soloRef}
        type="button"
        role="tab"
        className={mode === "solo" ? "crew-tseg-btn is-active" : "crew-tseg-btn"}
        aria-selected={mode === "solo"}
        tabIndex={soloTabIndex}
        disabled={disabled}
        title="Direct chat with Chief of Staff only"
        onClick={() => {
          if (!disabled && mode !== "solo") onChange("solo");
        }}
        onKeyDown={(event) => handleKeyDown("solo", event)}
      >
        Solo
      </button>
    </div>
  );
}
