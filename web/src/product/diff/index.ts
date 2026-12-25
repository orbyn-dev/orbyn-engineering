import "./diffPatch.css";
import "./semDiff.css";
export {
  LARGE_DIFF_BYTES,
  LARGE_DIFF_LINES,
  LINE_LIMIT,
  LOCK_COLLAPSE,
  changeOf,
  diffCommentRange,
  extractHeaderMeta,
  findHits,
  gutterNumber,
  hunkLabel,
  isBinaryPatch,
  isLockFile,
  markers,
  measurePatch,
  numberRows,
  parseDiffLinesSafe,
  parsePatch,
  previewSlice,
  renameOf,
  shownLimit,
  splitRows,
  targetEditorLine,
  withoutWhitespaceChanges,
  type DiffLine,
  type PatchHeaderMeta,
  type Row,
  type SplitPair,
} from "./diffModel";
export {
  HUNK_HELD,
  canRevert,
  changedLines,
  editedContent,
  heldReason,
  hunkPatch,
  hunksOf,
  patchHeader,
  revertedContent,
  singleHunkPatch,
  type Hunk,
} from "./hunkModel";
export {
  OVERSCAN,
  ROW_HEIGHT_ESTIMATE,
  VIRTUALIZE_THRESHOLD,
  buildHunkLookup,
  buildSplitIndex,
  findScrollParent,
  useOneShotFocus,
  usePatchWindow,
  type HunkLookup,
  type PatchWindow,
} from "./patchWindow";
export {
  useDiffSyntaxHighlights,
  type DiffHighlightToken,
  type DiffHighlighter,
} from "./diffHighlights";
export { Patch, Patch as DiffPatch } from "./DiffPatch";
export { PatchHunkHeader, UNSTAGE_EDIT_TIP, type PatchActions } from "./PatchHunkHeader";
export {
  SemDiffModeBar,
  SemDiffModeToggle,
  SemDiffView,
  buildSemDiffParams,
  type DiffSource,
  type DiffViewMode,
  type SemDiffModeBarProps,
  type SemDiffViewProps,
} from "./SemDiffView";
