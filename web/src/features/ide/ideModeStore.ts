import { create } from "zustand";
import { ideApi } from "./api";
import type { IdeDockState, IdeMode, IdeOpenFileRequest, IdeSelectionHandoff, IdeStatus, ShellEvent } from "../../api/types";
import { chipId, languageForPath, type FileChip } from "../../product/composer/composerContext";
import { useComposerChips } from "../../product/state/composerChipStore";
import { parseRoute } from "../../product/state/route";

interface IdeModeState {
  status: IdeStatus | null;
  fallbackOpen: boolean;
  busy: boolean;
  load(signal?: AbortSignal): Promise<IdeStatus | null>;
  setMode(mode: IdeMode, dock?: IdeDockState): Promise<void>;
  toggleMode(): Promise<void>;
  toggleDock(): boolean;
  openInIde(req: IdeOpenFileRequest): Promise<void>;
  dismissFallback(): void;
  applyEvent(event: ShellEvent): void;
}

function buildHandoffChip(handoff: IdeSelectionHandoff): FileChip {
  const parts: string[] = [];
  const diagnostic = handoff.diagnostic?.trim();
  if (diagnostic) parts.push(`[Diagnostic] ${diagnostic}`);
  const rawExcerpt = handoff.excerpt?.trim() ? handoff.excerpt : null;
  if (rawExcerpt) parts.push(rawExcerpt);
  const prompt = handoff.prompt?.trim();
  if (prompt) parts.push(`[Prompt] ${prompt}`);
  const excerpt = parts.length > 0 ? parts.join("\n") : null;
  return {
    id: chipId(),
    kind: "file",
    path: handoff.path,
    line: handoff.line,
    ...(handoff.end_line != null && handoff.end_line !== handoff.line ? { endLine: handoff.end_line } : {}),
    excerpt,
    language: handoff.language ?? languageForPath(handoff.path),
  };
}

function activeThreadId(explicit: string | null): string | null {
  if (explicit && explicit.trim() !== "") return explicit;
  if (typeof window === "undefined") return null;
  const route = parseRoute(window.location.hash);
  return route.name === "thread" ? route.id : null;
}

export const useIdeMode = create<IdeModeState>((set, get) => ({
  status: null,
  fallbackOpen: false,
  busy: false,

  async load(signal) {
    try {
      const status = await ideApi.status(signal);
      set((state) => ({
        status,
        fallbackOpen: status.available ? false : state.fallbackOpen,
      }));
      return status;
    } catch {
      return null;
    }
  },

  dismissFallback() {
    set({ fallbackOpen: false });
  },

  async setMode(mode, dock) {
    const current = get().status;
    if (mode === "ide" && !current?.available) {
      set({ fallbackOpen: true });
      return;
    }
    if (mode === "ade") {
      set({ fallbackOpen: false });
      if (current?.mode !== "ide" && dock === undefined) return;
    }
    set({ busy: true, fallbackOpen: false });
    try {
      const next = await ideApi.setMode({ mode, dock: dock ?? null });
      set({ status: next, fallbackOpen: false });
    } catch {
      // Leave current mode intact when the service rejects or drops the request.
    } finally {
      set({ busy: false });
    }
  },

  async toggleMode() {
    const { status, fallbackOpen, setMode } = get();
    if (fallbackOpen) {
      set({ fallbackOpen: false });
      return;
    }
    await setMode(status?.mode === "ide" ? "ade" : "ide");
  },

  toggleDock() {
    const { status, setMode } = get();
    if (!status?.available || status.mode !== "ide") return false;
    const composer = typeof document !== "undefined" ? document.querySelector<HTMLTextAreaElement>(".composer textarea") : null;
    if (status.dock === "hidden") {
      void setMode("ide", "docked").then(() => {
        const input = typeof document !== "undefined" ? document.querySelector<HTMLTextAreaElement>(".composer textarea") : null;
        input?.focus();
      });
      return true;
    }
    if (composer && document.activeElement !== composer) {
      composer.focus();
      return true;
    }
    void setMode("ide", "hidden");
    return true;
  },

  async openInIde(req) {
    const current = get().status;
    if (!current?.available) {
      set({ fallbackOpen: true });
      return;
    }
    set({ busy: true, fallbackOpen: false });
    try {
      const next = await ideApi.openFile(req);
      set({ status: next, fallbackOpen: false });
    } catch {
      // Leave current mode intact when the service rejects or drops the request.
    } finally {
      set({ busy: false });
    }
  },

  applyEvent(event) {
    if (event.type === "ide_mode_changed") {
      set((state) => ({
        status: event.status,
        fallbackOpen: event.status.mode === "ade" ? false : state.fallbackOpen,
      }));
      return;
    }
    if (event.type === "ide_selection_handoff") {
      const threadId = activeThreadId(event.handoff.thread_id);
      if (!threadId) return;
      useComposerChips.getState().add(threadId, buildHandoffChip(event.handoff));
    }
  },
}));
