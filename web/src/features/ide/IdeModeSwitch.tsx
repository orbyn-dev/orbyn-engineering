import { NativeButton } from "../../ui/native";
import { effectiveMode, useIdeMode } from "./ideModeStore";
import { chatDrop } from "./tools/chatDrop";
import "./ideMode.css";

/** The bridge keeps its wire values. Both hosts use the same workspace labels. */
export function IdeModeSwitch() {
  const mode = useIdeMode(effectiveMode);
  const busy = useIdeMode((state) => state.busy);
  const setMode = useIdeMode((state) => state.setMode);

  const inIde = mode === "ide";
  return (
      <div className="ide-mode-switch" role="group" aria-label="Workspace mode">
        <NativeButton
          variant="ghost"
          size="sm"
          className="ide-mode-btn"
          aria-pressed={!inIde}
          data-active={!inIde || undefined}
          title="Switch to Chat"
          onDragOver={inIde && !busy ? chatDrop : undefined}
          onDrop={inIde && !busy ? chatDrop : undefined}
          disabled={busy}
          onClick={() => void setMode("ade")}
        >
          Chat
        </NativeButton>
        <NativeButton
          variant="ghost"
          size="sm"
          className="ide-mode-btn"
          aria-pressed={inIde}
          data-active={inIde || undefined}
          title="Switch to Code"
          disabled={busy}
          onClick={() => void setMode("ide")}
        >
          Code
        </NativeButton>
      </div>
  );
}
