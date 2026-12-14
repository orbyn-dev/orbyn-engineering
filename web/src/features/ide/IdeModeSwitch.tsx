import { Maximize2 } from "lucide-react";
import { useIdeMode } from "../../product/state/ideMode";
import "./ideMode.css";

const DEFAULT_UNAVAILABLE_NOTICE =
  "IDE mode needs the Orbyn desktop IDE shell. Your ADE workspace stays ready here.";

/** Top-chrome ADE | IDE mode switch, docked expand button, and unavailable fallback notice. */
export function IdeModeSwitch() {
  const status = useIdeMode((state) => state.status);
  const fallbackOpen = useIdeMode((state) => state.fallbackOpen);
  const busy = useIdeMode((state) => state.busy);
  const setMode = useIdeMode((state) => state.setMode);
  const dismissFallback = useIdeMode((state) => state.dismissFallback);

  const inIde = Boolean(status?.available && status.mode === "ide");
  const docked = Boolean(inIde && status?.dock === "docked");
  const notice = status?.reason || DEFAULT_UNAVAILABLE_NOTICE;

  return (
    <>
      {docked ? (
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
      {fallbackOpen ? (
        <div className="ide-fallback-notice" role="status">
          <p className="ide-fallback-text">{notice}</p>
          <button
            type="button"
            className="ide-fallback-action"
            onClick={dismissFallback}
          >
            Return to ADE
          </button>
        </div>
      ) : null}
    </>
  );
}
