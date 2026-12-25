import { lazy } from "react";
import "../../styles/toolcalls.css";
import "../../styles/pages.css";

// Front door: the only module other features and app import from memory.
export { AddMemoryDialog } from "./AddMemoryDialog";
export { MemoryPage, MemoryView, type MemoryScopeFilter, type MemoryViewProps } from "./MemoryPage";
export { MemoryDrawer, ThreadMemoryButton } from "./MemoryDrawer";
export { ProjectMemoryPanel } from "./ProjectMemoryPanel";
export { MEMORY_FRAMES, memoryPreviewRoute, type MemoryFrameId } from "./previews";
export {
  approveMemory,
  createMemory,
  forgetMemory,
  getMemory,
  listMemories,
  restoreMemory,
  updateMemory,
  type MemoryQuery,
} from "./api";

/** Dev-only: `#/preview/memory/<frame>`. Production builds set `__ORBYN_PREVIEWS__` false so the chunk is omitted. */
export const MemoryPreview = __ORBYN_PREVIEWS__ ? lazy(() => import("./MemoryPreview")) : null;
