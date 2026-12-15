/**
 * Quick launcher runtime store: reads desktop-shell state, keeps the user's shortcut synced,
 * and handles navigation events emitted by the menubar popover and quick launcher windows.
 */
import { create } from "zustand";
import { DRAFT_KEY, hasNewDraft } from "../../product/state/draftStore";
import { goToHash, navigate } from "../../product/state/route";
import { useUi } from "../../product/state/ui";
import { readQuickLauncherGate, type LauncherClient } from "./shell";
import type { MenubarAction, QuickLauncherSettings, QuickLauncherState } from "./types";

interface QuickLauncherRuntimeState {
  status: "idle" | "hidden" | "ready";
  client: LauncherClient | null;
  state: QuickLauncherState | null;
  errorMessage: string | null;
  start(options?: { configure?: boolean }): Promise<void>;
  refreshState(): Promise<void>;
  configureNow(): Promise<void>;
  retryShortcut(): Promise<void>;
  openQuickLauncher(): Promise<void>;
  hideQuickLauncher(): Promise<void>;
  runAction(action: MenubarAction): Promise<void>;
}

let started: Promise<void> | null = null;
let unlisten: (() => void)[] = [];
let unsubscribePrefs: (() => void) | null = null;
let sentShortcut = "";
let requestSeq = 0;

const settingsNow = (): QuickLauncherSettings => ({
  quick_launcher_shortcut: { ...useUi.getState().quickLauncherShortcut },
});

const serialized = () => JSON.stringify(settingsNow());

export const useQuickLauncher = create<QuickLauncherRuntimeState>((set, get) => ({
  status: "idle",
  client: null,
  state: null,
  errorMessage: null,

  async start(options) {
    if (started) return started;
    const shouldConfigure = options?.configure !== false;
    started = (async () => {
      if (get().status !== "idle") return;
      const gate = await readQuickLauncherGate();
      if (!gate) {
        set({ status: "hidden" });
        return;
      }
      set({ status: "ready", client: gate.client, state: gate.state, errorMessage: null });
      const stops: (() => void)[] = [];
      try {
        stops.push(await gate.client.on("quick_launcher://state_changed", () => void get().refreshState()));
        if (shouldConfigure) {
          stops.push(await gate.client.on("launcher://navigate", (payload) => {
            const href = (payload as { href?: unknown } | null)?.href;
            if (typeof href === "string" && href.startsWith("#/")) goToHash(href.slice(1));
          }));
          stops.push(await gate.client.on("launcher://new-thread", (payload) => {
            const data = (payload as { project_id?: unknown; draft?: unknown } | null) ?? {};
            const projectId = typeof data.project_id === "string" && data.project_id ? data.project_id : null;
            const draft = typeof data.draft === "string" && data.draft.trim() ? data.draft.trim() : null;
            openLauncherDraft(projectId, draft);
          }));
        }
      } catch {
        // Commands still work even if event listeners fail to attach.
      }
      unlisten = stops;
      if (shouldConfigure) {
        unsubscribePrefs = useUi.subscribe(() => {
          if (get().status !== "ready") return;
          const next = serialized();
          if (next === sentShortcut) return;
          sentShortcut = next;
          void get().configureNow();
        });
        sentShortcut = serialized();
        await get().configureNow();
      }
    })();
    return started;
  },

  async refreshState() {
    const { client, status } = get();
    if (!client || status !== "ready") return;
    const seq = ++requestSeq;
    try {
      const state = await client.state();
      if (seq !== requestSeq) return;
      set({ state, status: state.supported ? "ready" : "hidden" });
    } catch {
      // Keep last known state if refresh fails.
    }
  },

  async configureNow() {
    const { client, status } = get();
    if (!client || status !== "ready") return;
    const seq = ++requestSeq;
    try {
      const state = await client.configure(settingsNow());
      if (seq !== requestSeq) return;
      set({ state, status: state.supported ? "ready" : "hidden", errorMessage: null });
    } catch (error) {
      if (seq !== requestSeq) return;
      const message = typeof error === "string" && error
        ? error
        : error instanceof Error && error.message
          ? error.message
          : "That shortcut could not be saved.";
      set({ errorMessage: message });
      await get().refreshState();
    }
  },

  async retryShortcut() {
    const { client, status } = get();
    if (!client || status !== "ready") return;
    const seq = ++requestSeq;
    try {
      const state = await client.setup("retry_shortcut");
      if (seq !== requestSeq) return;
      set({ state, status: state.supported ? "ready" : "hidden", errorMessage: null });
    } catch (error) {
      if (seq !== requestSeq) return;
      const message = typeof error === "string" && error
        ? error
        : error instanceof Error && error.message
          ? error.message
          : "Could not retry shortcut registration.";
      set({ errorMessage: message });
    }
  },

  async openQuickLauncher() {
    const { client } = get();
    if (client) await client.openLauncher();
  },

  async hideQuickLauncher() {
    const { client } = get();
    if (client) await client.hideLauncher();
  },

  async runAction(action) {
    const { client } = get();
    if (client) await client.menubarAction(action);
  },
}));

export function resetQuickLauncherRuntimeForTests(): void {
  unlisten.forEach((stop) => stop());
  unlisten = [];
  unsubscribePrefs?.();
  unsubscribePrefs = null;
  started = null;
  sentShortcut = "";
  requestSeq = 0;
  useQuickLauncher.setState(useQuickLauncher.getInitialState(), true);
}

/** A launcher handoff must never replace a draft or combine new text with old attachments. */
export function openLauncherDraft(projectId: string | null, draft: string | null) {
  const ui = useUi.getState();
  if (hasNewDraft(ui.drafts[DRAFT_KEY])) {
    ui.pushToast("Opened your existing draft. Finish or discard it before starting another.", "needs");
    navigate({ name: "new", projectId: ui.draftProject });
    return;
  }
  if (draft) {
    ui.setPrefs({ draftProject: projectId });
    ui.setDraft(DRAFT_KEY, draft);
  }
  navigate({ name: "new", projectId });
}
