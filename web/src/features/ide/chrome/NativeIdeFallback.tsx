import { Code2, Monitor } from "lucide-react";
import "../../../styles/thread-panels.css";
import "../../../styles/panels/panel-surface.css";
import "../../../styles/rich-content.css";
import type { IdeStatus } from "../../../api/types";
import { NativeButton } from "../../../ui/native";
import { useIdeMode } from "../ideModeStore";
import "./ideDock.css";

interface NativeIdeFallbackProps {
  status: IdeStatus | null;
  narrow: boolean;
}

export function NativeIdeFallback({ status, narrow }: NativeIdeFallbackProps) {
  const busy = useIdeMode((state) => state.busy);
  const returnToChat = () => void useIdeMode.getState().setMode("ade");

  if (narrow) {
    return (
      <main className="standalone">
        <section
          id="ide-mode-unavailable-narrow"
          className="standalone-card ide-native-card"
          data-variant="narrow-unavailable"
          aria-labelledby="ide-narrow-heading"
        >
          <span className="ide-native-badge">
            <Monitor size={13} aria-hidden />
            <span>Desktop IDE</span>
          </span>
          <h1 id="ide-narrow-heading">Code needs a wider window</h1>
          <p className="standalone-lede">
            Widen the window to view the desktop IDE, or stay in Chat here.
          </p>
          <div className="ide-native-actions">
            <NativeButton variant="primary" size="md" disabled={busy} onClick={returnToChat}>
              Return to Chat
            </NativeButton>
          </div>
        </section>
      </main>
    );
  }

  const activeFile = status?.active_file;
  const contextMeta = activeFile
    ? activeFile.line != null
      ? `${activeFile.path}:${activeFile.line}`
      : activeFile.path
    : status?.worktree_path || null;

  return (
    <main className="standalone">
      <section
        className="standalone-card ide-native-card"
        data-variant="external-active"
        aria-labelledby="ide-native-heading"
      >
        <span className="ide-native-badge">
          <Code2 size={13} aria-hidden />
          <span>{status?.host ?? "Desktop IDE"}</span>
        </span>
        <h1 id="ide-native-heading">Code is open in the desktop IDE</h1>
        <p className="standalone-lede">
          Switch back to Chat anytime to continue working with your threads.
        </p>
        {contextMeta ? <p className="ide-native-meta mono">{contextMeta}</p> : null}
        <div className="ide-native-actions">
          <NativeButton variant="primary" size="md" disabled={busy} onClick={returnToChat}>
            Return to Chat
          </NativeButton>
        </div>
      </section>
    </main>
  );
}
