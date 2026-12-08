import { useRef, type KeyboardEvent } from "react";
import type { CrewThreadMode } from "../../crew";
import "./crewThread.css";

/** Compact segmented Team | Solo toggle mounted in thread & draft composers when Crew Preview is active. */
export function ThreadModeToggle({
  mode,
  disabled,
  onChange,
}: {
  mode: CrewThreadMode;
  disabled?: boolean;
  onChange: (next: CrewThreadMode) => void;
}) {
  const teamRef = useRef<HTMLButtonElement>(null);
  const soloRef = useRef<HTMLButtonElement>(null);

  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (disabled) return;
    if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
      event.preventDefault();
      const next: CrewThreadMode = mode === "team" ? "solo" : "team";
      onChange(next);
      (next === "team" ? teamRef : soloRef).current?.focus();
    }
  };

  return (
    <div className="crew-tseg" role="tablist" aria-label="Reply scope">
      <button
        ref={teamRef}
        type="button"
        role="tab"
        tabIndex={mode === "team" ? 0 : -1}
        aria-selected={mode === "team"}
        disabled={disabled}
        className={mode === "team" ? "crew-tseg-btn is-active" : "crew-tseg-btn"}
        onClick={() => onChange("team")}
        onKeyDown={onKeyDown}
      >
        Team
      </button>
      <button
        ref={soloRef}
        type="button"
        role="tab"
        tabIndex={mode === "solo" ? 0 : -1}
        aria-selected={mode === "solo"}
        disabled={disabled}
        className={mode === "solo" ? "crew-tseg-btn is-active" : "crew-tseg-btn"}
        onClick={() => onChange("solo")}
        onKeyDown={onKeyDown}
      >
        Solo
      </button>
    </div>
  );
}
