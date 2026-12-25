import { GitBranch, SquareTerminal } from "lucide-react";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { languageLabelForPath } from "../editor/extraGrammars";
import type { Document, Point, Tool } from "../session/codeSession";

interface FileStats {
  indentLabel: string;
  eolLabel: string;
}

interface CodeStatusBarProps {
  git: boolean;
  row: ExplorerWorktree;
  dirtyCount: number;
  locked: boolean;
  topBarHosted: boolean;
  narrow: boolean;
  blocked: boolean;
  browserReadOnly: boolean;
  terminalVisible: boolean;
  current: Document | undefined;
  currentEditable: boolean;
  fileStats: FileStats | null;
  point: Point;
  wordWrap: boolean;
  onPickTool(tool: Tool): void;
  onToggleTerminal(): void;
  onGoToLine(): void;
}

export function CodeStatusBar({
  git,
  row,
  dirtyCount,
  locked,
  topBarHosted,
  narrow,
  blocked,
  browserReadOnly,
  terminalVisible,
  current,
  currentEditable,
  fileStats,
  point,
  wordWrap,
  onPickTool,
  onToggleTerminal,
  onGoToLine,
}: CodeStatusBarProps) {
  return (
    <div className="code-status" inert={blocked}>
      {git && (
        <Button small tone="quiet" icon={<GitBranch size={13} />} onClick={() => onPickTool("Source Control")}>
          {row.branch || row.head}{dirtyCount ? "*" : ""}
        </Button>
      )}
      {(locked || current?.file.read_only) && <span>Read only</span>}
      <div className="code-space" />
      {!topBarHosted && !narrow && (
        <Button
          small
          tone="quiet"
          icon={<SquareTerminal size={14} />}
          disabled={browserReadOnly}
          title={browserReadOnly ? "Terminals require the Orbyn desktop app." : undefined}
          aria-pressed={terminalVisible}
          onClick={onToggleTerminal}
        >
          Terminal
        </Button>
      )}
      {currentEditable && current && fileStats && (
        <>
          <button type="button" className="code-status-pos" onClick={onGoToLine}>
            Ln {point.line}, Col {point.column}
          </button>
          <button
            type="button"
            className="code-wide code-status-toggle"
            aria-pressed={wordWrap}
            title="Toggle word wrap"
            onClick={() => useUi.getState().setPrefs({ wordWrap: !wordWrap })}
          >
            Wrap
          </button>
          <span className="code-wide">{fileStats.indentLabel}</span>
          <span className="code-wide">{fileStats.eolLabel}</span>
          <span className="code-wide">UTF-8</span>
          <span>{languageLabelForPath(current.file.path)}</span>
        </>
      )}
    </div>
  );
}
