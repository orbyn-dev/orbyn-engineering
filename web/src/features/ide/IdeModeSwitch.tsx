import { Maximize2 } from "lucide-react";
import { effectiveMode, useIdeMode } from "./ideModeStore";
import "./ideMode.css";

/** Top-chrome ADE | IDE mode switch and native docked expand button. */
export function IdeModeSwitch() {
  const status = useIdeMode((state) => state.status);
  const mode = useIdeMode(effectiveMode);
  const busy = useIdeMode((state) => state.busy);
  const setMode = useIdeMode((state) => state.setMode);

  const inIde = mode === "ide";
  const nativeDocked = Boolean(status?.available && status.mode === "ide" && status.dock === "docked");

  return (
    <>
      {nativeDocked ? (
        <button
          type="button"
          className="ide-expand-btn"
          title="Expand to ADE"
          disabled={busy}
          onClick={() => void setMode("ade")}
        >
          <Maximize2 size={12} aria-hidden />
          <span>Expand to ADE</span>
        </button>
      ) : null}
      <div className="ide-mode-switch" role="group" aria-label="Workspace mode">
        <button
          type="button"
          className="ide-mode-btn"
          aria-pressed={!inIde}
          data-active={!inIde || undefined}
          title="Switch workspace mode"
          disabled={busy}
          onClick={() => void setMode("ade")}
        >
          ADE
        </button>
        <button
          type="button"
          className="ide-mode-btn"
          aria-pressed={inIde}
          data-active={inIde || undefined}
          title="Switch workspace mode"
          disabled={busy}
          onClick={() => void setMode("ide")}
        >
          IDE
        </button>
      </div>
    </>
  );
}
