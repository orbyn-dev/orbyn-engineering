import { previousMode, remember } from "./session/codeRecovery";
import { create } from "zustand";
import { ideApi } from "./api";
import type { IdeDockState, IdeMode, IdeSelectionHandoff, IdeStatus, ShellEvent } from "../../api/types";
import { chipId, languageForPath, type FileChip } from "../../product/composer/composerContext";
import { useComposerChips } from "../../product/state/composerChipStore";
import { parseRoute } from "../../product/state/route";
import { useUi } from "../../product/state/ui";
import { stageDirectoryIntent } from "../../product/state/navigation/codeBufferBridge";

import {
  normalizeCodeLocation,
  registerCodeNavigation,
  toIdeOpenFileRequest,
  type OpenCodeLocation,
} from "../../product/state/navigation/codeNavigation";
export type { OpenCodeLocation } from "../../product/state/navigation/codeNavigation";

export interface IdeModeState {
  location: OpenCodeLocation | null;
  projectName: string | null;
  status: IdeStatus | null;
  localMode: IdeMode;
  localDock: IdeDockState;
  busy: boolean;
  lastError: string | null;
  clearError(): void;
  load(signal?: AbortSignal): Promise<IdeStatus | null>;
  setMode(mode: IdeMode, dock?: IdeDockState): Promise<void>;
  toggleMode(): Promise<void>;
  toggleDock(): boolean;
  openInIde(req: OpenCodeLocation): Promise<void>;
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

function errorReason(error: unknown): string {
  if (error instanceof Error && error.message.trim()) return error.message.trim();
  if (typeof error === "object" && error !== null && "message" in error && typeof error.message === "string" && error.message.trim()) {
    return error.message.trim();
  }
  return "Check that the Code host is running and try again.";
}

export const useIdeMode = create<IdeModeState>((set, get) => ({
  status: null,
  location: null,
  projectName: null,
  localMode: previousMode(),
  localDock: "docked",
  busy: false,
  lastError: null,

  clearError() {
    set({ lastError: null });
  },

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
      remember("mode", mode);
      set((state) => ({
        localMode: mode,
        localDock: dock ?? state.localDock,
        lastError: null,
      }));
      return;
    }
    if (mode === "ade" && current.mode !== "ide" && dock === undefined) return;
    set({ busy: true, lastError: null });
    try {
      const next = await ideApi.setMode({ mode, dock: mode === "ide" ? "hidden" : dock ?? null });
      set({ status: next, lastError: null });
    } catch (error) {
      const message = `Couldn’t switch workspace mode. ${errorReason(error)}`;
      set({ lastError: message });
      useUi.getState().pushToast(message);
    } finally {
      set({ busy: false });
    }
  },

  async toggleMode() {
    const state = get();
    await state.setMode(effectiveMode(state) === "ide" ? "ade" : "ide");
  },

  // Older saved keymaps may still dispatch this retired command.
  toggleDock() {
    return false;
  },

  async openInIde(req) {
    const normalized = normalizeCodeLocation(req);
    const current = get().status;
    if (!current?.available) {
      if (normalized.directory) stageDirectoryIntent(normalized);
      remember("mode", "ide");
      set({ localMode: "ide", location: normalized, lastError: null });
      return;
    }
    set({ busy: true, lastError: null });
    try {
      const next = await ideApi.openFile(toIdeOpenFileRequest(normalized));
      set({ status: next, lastError: null });
    } catch (error) {
      const message = `Couldn’t open ${normalized.path} in Code. ${errorReason(error)}`;
      set({ lastError: message });
      useUi.getState().pushToast(message);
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

registerCodeNavigation((target) => useIdeMode.getState().openInIde(target));
