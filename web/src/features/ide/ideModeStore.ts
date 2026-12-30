import { previousMode, remember } from "./session/codeRecovery";
import { create } from "zustand";
import { ideApi } from "./api";
import type { IdeDockState, IdeMode, IdeSelectionHandoff, IdeStatus, ShellEvent } from "../../api/types";
import { chipId, languageForPath, type FileChip } from "../../product/composer/composerContext";
import { useComposerChips } from "../../product/state/composerChipStore";
import { parseRoute } from "../../product/state/route";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { stageDirectoryIntent } from "../../product/state/navigation/codeBufferBridge";
import {
  resolveChatContextForCode,
  type CodeChromeSnapshot,
  type InheritedChatContext,
} from "./chrome/chromeTypes";

import {
  normalizeCodeLocation,
  registerCodeNavigation,
  toIdeOpenFileRequest,
  type OpenCodeLocation,
} from "../../product/state/navigation/codeNavigation";
export type { OpenCodeLocation } from "../../product/state/navigation/codeNavigation";

const SAVED_DOCK_KEY = "orbyn:code-recovery:v2:dock";

function previousDock(): IdeDockState {
  try {
    const raw = sessionStorage.getItem(SAVED_DOCK_KEY);
    if (!raw) return "docked";
    return JSON.parse(raw) === "hidden" ? "hidden" : "docked";
  } catch {
    return "docked";
  }
}

export interface IdeModeState {
  location: OpenCodeLocation | null;
  projectName: string | null;
  chrome: CodeChromeSnapshot | null;
  chromeOwner: symbol | null;
  topBarHosted: boolean;
  backToChat: boolean;
  inheritedContext: InheritedChatContext | null;
  narrowThreadActive: boolean;
  status: IdeStatus | null;
  localMode: IdeMode;
  localDock: IdeDockState;
  busy: boolean;
  lastError: string | null;
  clearError(): void;
  setChrome(chrome: CodeChromeSnapshot | null, owner?: symbol): void;
  clearChrome(owner: symbol): void;
  setTopBarHosted(hosted: boolean): void;
  setThreadDock(dock: IdeDockState, options?: { persist?: boolean }): void;
  toggleThreadDock(): boolean;
  setNarrowThreadActive(active: boolean): void;
  clearInheritedContext(): void;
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
  chrome: null,
  chromeOwner: null,
  topBarHosted: false,
  backToChat: false,
  inheritedContext: null,
  narrowThreadActive: false,
  localMode: previousMode(),
  localDock: previousDock(),
  busy: false,
  lastError: null,

  clearError() {
    set({ lastError: null });
  },

  setChrome(chrome, owner) {
    set({ chrome, chromeOwner: chrome ? (owner ?? null) : null });
  },

  clearChrome(owner) {
    if (get().chromeOwner === owner) {
      set({ chrome: null, chromeOwner: null });
    }
  },

  setTopBarHosted(topBarHosted) {
    set({ topBarHosted });
  },

  setThreadDock(dock, options) {
    if (options?.persist !== false) remember("dock", dock);
    set({ localDock: dock });
  },

  toggleThreadDock() {
    const next: IdeDockState = get().localDock === "docked" ? "hidden" : "docked";
    remember("dock", next);
    set({ localDock: next });
    return next === "docked";
  },

  setNarrowThreadActive(narrowThreadActive) {
    set({ narrowThreadActive });
  },

  clearInheritedContext() {
    set({ inheritedContext: null });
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
      if (dock) remember("dock", dock);
      const enteringCode = mode === "ide" && get().localMode !== "ide";
      const inherited =
        enteringCode && typeof window !== "undefined" && !get().location
          ? resolveChatContextForCode(parseRoute(window.location.hash), useWorkspace.getState().threads)
          : null;
      set((state) => ({
        localMode: mode,
        localDock: dock ?? state.localDock,
        ...(mode === "ade"
          ? { backToChat: false, inheritedContext: null, narrowThreadActive: false }
          : enteringCode
            ? { inheritedContext: inherited, narrowThreadActive: false }
            : {}),
        lastError: null,
      }));
      return;
    }
    if (mode === "ade" && current.mode !== "ide" && dock === undefined) return;
    set({ busy: true, lastError: null });
    try {
      const next = await ideApi.setMode({ mode, dock: mode === "ide" ? "hidden" : dock ?? null });
      set({ status: next, lastError: null, ...(mode === "ade" ? { backToChat: false, inheritedContext: null } : {}) });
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
      set({
        localMode: "ide",
        location: normalized,
        backToChat: true,
        inheritedContext: null,
        narrowThreadActive: false,
        lastError: null,
      });
      return;
    }
    set({ busy: true, lastError: null });
    try {
      const next = await ideApi.openFile(toIdeOpenFileRequest(normalized));
      set({ status: next, backToChat: true, lastError: null });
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
