import { Maximize2 } from "lucide-react";
import { NativeButton } from "../../ui/native";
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
        <NativeButton
          variant="secondary"
          size="sm"
          className="ide-expand-btn"
          icon={<Maximize2 size={12} aria-hidden />}
          title="Expand to ADE"
          disabled={busy}
          onClick={() => void setMode("ade")}
        >
          Expand to ADE
        </NativeButton>
      ) : null}
      <div className="ide-mode-switch" role="group" aria-label="Workspace mode">
        <NativeButton
          variant="ghost"
          size="sm"
          className="ide-mode-btn"
          aria-pressed={!inIde}
          data-active={!inIde || undefined}
          title="Switch workspace mode"
          disabled={busy}
          onClick={() => void setMode("ade")}
        >
          ADE
        </NativeButton>
        <NativeButton
          variant="ghost"
          size="sm"
          className="ide-mode-btn"
          aria-pressed={inIde}
          data-active={inIde || undefined}
          title="Switch workspace mode"
          disabled={busy}
          onClick={() => void setMode("ide")}
        >
          IDE
        </NativeButton>
      </div>
    </>
  );
}
