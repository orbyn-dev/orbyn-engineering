import { create } from "zustand";
import { ideApi } from "./api";
import type { IdeDockState, IdeMode, IdeOpenFileRequest, IdeSelectionHandoff, IdeStatus, ShellEvent } from "../../api/types";
import { chipId, languageForPath, type FileChip } from "../../product/composer/composerContext";
import { useComposerChips } from "../../product/state/composerChipStore";
import { parseRoute } from "../../product/state/route";

export interface IdeModeState {
  status: IdeStatus | null;
  localMode: IdeMode;
  localDock: IdeDockState;
  busy: boolean;
  load(signal?: AbortSignal): Promise<IdeStatus | null>;
  setMode(mode: IdeMode, dock?: IdeDockState): Promise<void>;
  toggleMode(): Promise<void>;
  toggleDock(): boolean;
  openInIde(req: IdeOpenFileRequest): Promise<void>;
  applyEvent(event: ShellEvent): void;
}

/** Active workspace mode: native GPUI host when available, otherwise the built-in IDE workspace. */
export function effectiveMode(state: Pick<IdeModeState, "status" | "localMode">): IdeMode {
  return state.status?.available ? state.status.mode : state.localMode;
}

/** Active thread dock state: native GPUI host when available, otherwise the built-in IDE workspace. */
export function effectiveDock(state: Pick<IdeModeState, "status" | "localDock">): IdeDockState {
  return state.status?.available ? state.status.dock : state.localDock;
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
  localMode: "ade",
  localDock: "docked",
  busy: false,

  async load(signal) {
    try {
      const status = await ideApi.status(signal);
      set({ status });
      return status;
    } catch {
      return null;
    }
  },

  async setMode(mode, dock) {
    const current = get().status;
    if (!current?.available) {
      set((state) => ({
        localMode: mode,
        localDock: dock ?? state.localDock,
      }));
      return;
    }
    if (mode === "ade" && current.mode !== "ide" && dock === undefined) return;
    set({ busy: true });
    try {
      const next = await ideApi.setMode({ mode, dock: dock ?? null });
      set({ status: next });
    } catch {
      // Leave current mode intact when the service rejects or drops the request.
    } finally {
      set({ busy: false });
    }
  },

  async toggleMode() {
    const state = get();
    await state.setMode(effectiveMode(state) === "ide" ? "ade" : "ide");
  },

  toggleDock() {
    const { status, localMode, localDock, setMode } = get();
    if (!status?.available) {
      if (localMode !== "ide") return false;
      set({ localDock: localDock === "docked" ? "hidden" : "docked" });
      return true;
    }
    if (status.mode !== "ide") return false;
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
      set({ localMode: "ide" });
      return;
    }
    set({ busy: true });
    try {
      const next = await ideApi.openFile(req);
      set({ status: next });
    } catch {
      // Leave current mode intact when the service rejects or drops the request.
    } finally {
      set({ busy: false });
    }
  },

  applyEvent(event) {
    if (event.type === "ide_mode_changed") {
      set({ status: event.status });
      return;
    }
    if (event.type === "ide_selection_handoff") {
      const threadId = activeThreadId(event.handoff.thread_id);
      if (!threadId) return;
      useComposerChips.getState().add(threadId, buildHandoffChip(event.handoff));
    }
  },
}));
