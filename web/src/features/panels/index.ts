// Front door: the only module other features import from panels.
import "../../styles/thread-ask.css";
import "../../styles/thread-panels.css";
import "../../styles/documents.css";
import "../../styles/panels/panel-surface.css";
import "../../styles/rich-content.css";
import "../../styles/diff.css";
import "../../styles/toolcalls.css";
import "../../styles/detailsCard.css";
import "../../styles/panelTabs.css";
import "../../styles/terminalInput.css";
import "../../styles/commandBlocks.css";
import "../../styles/terminalAttention.css";
import "../../styles/panelStrip.css";
import "../../styles/review.css";
import "../../styles/explorer.css";
import "../../styles/editor.css";
import "../../styles/pages.css";
import "./inspection.css";
import "./diff/styles/changes-diff.css";
import "./diff/styles/changes-actions.css";
export { GitActionDialog, PublishDialog, useGitAvailable } from "./diff/GitActionDialog";
export { Patch as DiffPatch, type PatchActions } from "./diff/DiffPatch";
export {
  changeOf,
  hunkLabel,
  isBinaryPatch,
  numberRows,
  parsePatch,
  renameOf,
  splitRows,
  type DiffLine,
  type Row,
} from "./diff/diffModel";
export {
  canRevert,
  hunkPatch,
  hunksOf,
  revertedContent,
  singleHunkPatch,
  type Hunk,
} from "./diff/hunkModel";
export { RestoreFilesDialog } from "./diff/RestoreFilesDialog";
export { useWorktreeEdits } from "./editor/worktreeEdits";
export { PanelHost } from "./PanelHost";
export { FileTab } from "./files/FileTab";
export { WithFilePanel } from "./FilePanel";
export { TerminalBar, TerminalDrawerBody } from "./terminal/TerminalDrawerBody";
export { terminalTheme, terminalSearchMarks } from "./terminal/TerminalPanel";
export { TerminalSearch, type TerminalSearchControls } from "./terminal/TerminalSearch";
export { linkProvider, type TerminalLink } from "./terminal/terminalLinks";
export { readingKey } from "./terminal/terminalKeys";
export { formatTerminalCwd } from "./terminal/terminalCwd";
export { detectLoopbackServerUrls } from "./terminal/browser/localhostDetector";
export { LocalhostPreviewPill } from "./terminal/browser/LocalhostPreviewPill";
export { previewWindowRoute } from "./browser/browserPanels";
export { PreviewFloat } from "./preview/PreviewFloat";
export { PreviewWindow } from "./preview/PreviewWindow";
export { checkSearchAddress, customSearchUrl, SEARCH_PREVIEW_WORDS } from "./browser/searchAddress";
export { CommandBlocksPreview, commandBlocksPreviewRoute } from "./terminal/blocks/previews";
export { AttentionPreview, attentionPreviewRoute } from "./terminal/attention/previews";
export { TerminalAttention } from "./terminal/attention/TerminalAttention";
export { openAttentionTerminal, useTerminalAttention } from "./terminal/attention/useAttention";
export { CheckpointEvidence, type CheckpointFailure } from "./activity/CheckpointEvidence";
export { skillReceipts, trustedReceiptThread, type SkillEvidence } from "./activity/skillEvidence";
export { clearWorkLogTarget, openActivityAt, openActivityDetails, openActivityWorkLog, useWorkLogTarget, type WorkLogTarget } from "./activity/activityTarget";
export { RedactionLedger } from "./activity/RedactionLedger";
export { GateHistoryPage, GatePanel, TaskGateBar, gateApi, notifyGateChanged, setGateApi, useGateHistory, useGateOffered, useThreadGate } from "./gate";
export type {
  GateDiffHunk,
  GateFinding,
  GateFindingSeverity,
  GateHistoryCounts,
  GateHistoryEntry,
  GateHistoryOutcome,
  GateHistorySummary,
  GatePassedCheck,
  GateStep,
  GateStepStatus,
  ThreadGateApi,
  ThreadGateState,
} from "./gate";
