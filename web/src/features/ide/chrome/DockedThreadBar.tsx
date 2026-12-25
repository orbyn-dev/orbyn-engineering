import { FileCode, Sparkles, X } from "lucide-react";
import "../../../styles/composer.css";
import "../../../styles/composer/composer-git.css";
import "../../../styles/thread-panels.css";
import "../../../styles/panels/panel-surface.css";
import { useWorkspace } from "../../../product/state/workspace";
import { useIdeMode } from "../ideModeStore";
import { useChatDropOffer } from "../tools/chatDrop";
import { sendSelectionToThread } from "../tools/useFileHandoff";
import { formatFileContextLabel } from "./chromeTypes";
import "./ideDock.css";

interface DockedThreadBarProps {
  threadId: string | null;
  narrow?: boolean;
  onClose(): void;
}

export function DockedThreadBar({ threadId, narrow = false, onClose }: DockedThreadBarProps) {
  const chrome = useIdeMode((state) => state.chrome);
  const thread = useWorkspace((state) => (threadId ? state.threads[threadId] : undefined));
  const dropHint = useChatDropOffer();
  const activeFile = chrome?.activeFile ?? null;
  const label = formatFileContextLabel(activeFile);

  const threadArchived = Boolean(thread?.lifecycle?.archived_at);
  const threadUsable = Boolean(thread && !thread.scratch && !thread.project_removed && !threadArchived);
  const projectMatches = !chrome?.projectId || !thread || thread.project_id === chrome.projectId;
  const canFix = Boolean(threadId && activeFile && threadUsable && projectMatches);

  const fixTitle = !threadId || !thread
    ? "Open a thread in this pane to attach code"
    : threadArchived
      ? "Archived threads can’t receive code"
      : !threadUsable
        ? "This thread can’t receive code"
        : !projectMatches
          ? "Open a thread in this project to attach code"
          : !activeFile
            ? "Open a file in Code first"
            : "Send active file or selection to this thread";

  const handleFixWithOrbyn = () => {
    if (!canFix || !threadId || !activeFile) return;
    const live = chrome?.readSelection();
    if (!live) return;
    sendSelectionToThread(threadId, {
      path: live.path,
      selection: live.selection,
      repoId: activeFile.repoId,
      repoName: activeFile.repoName,
      switchToChat: false,
    });
    requestAnimationFrame(() => {
      document.querySelector<HTMLTextAreaElement>(".ide-thread-pane .composer textarea")?.focus();
    });
  };

  if (narrow && !activeFile) return null;

  return (
    <div className="ide-dock-bar" aria-label="Docked thread context">
      {dropHint.active ? (
        <div className="ide-dock-drop-hint" role="status">
          {dropHint.label}
        </div>
      ) : null}
      <div className="ide-dock-context">
        {label && activeFile ? (
          <span
            className="ide-dock-chip"
            title={activeFile.line != null ? `${activeFile.path}:${activeFile.line}` : activeFile.path}
          >
            <FileCode size={13} aria-hidden />
            <span className="ide-dock-chip-text">{label}</span>
          </span>
        ) : (
          <span className="ide-dock-chip-empty">No file open</span>
        )}
      </div>
      <div className="ide-dock-actions">
        <button
          type="button"
          className="ide-dock-fix"
          disabled={!canFix}
          title={fixTitle}
          onClick={handleFixWithOrbyn}
        >
          <Sparkles size={13} aria-hidden />
          <span>Fix with Orbyn</span>
        </button>
        {!narrow ? (
          <button
            type="button"
            className="ide-dock-close"
            aria-label="Hide Thread pane"
            title="Hide Thread pane"
            onClick={onClose}
          >
            <X size={14} aria-hidden />
          </button>
        ) : null}
      </div>
    </div>
  );
}
