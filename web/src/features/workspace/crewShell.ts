import { useSyncExternalStore, type ComponentType } from "react";
import type { AccountView } from "../../generated/AccountView";
import { create } from "zustand";
import type { BotSessionState } from "../../generated/BotSessionState";
import type { FlowCrewRow } from "../../generated/FlowCrewRow";
import type {
  BotFaceProps,
  BotFaceStyle,
  BotReaction,
  BotRole,
  BotSessionFocusStore,
  BotState,
  BotStatusInput,
  ConfiguredBotAvatar,
  CrewGlobalDefaults,
  CrewRosterEntryLike,
  ProjectCrewProfile,
  ResolvedCrewSubagentBot,
  ThreadBotsReadResult,
} from "../crew";

export interface CrewShell {
  BotFace: ComponentType<BotFaceProps>;
  useBotStateReaction(
    seedId: string,
    state: BotState,
    options?: { lastRunState?: string | null; activeRunId?: string | null; verified?: boolean },
  ): BotReaction | undefined;
  useBotSessionFocus: {
    <T>(selector: (state: BotSessionFocusStore) => T): T;
    getState(): BotSessionFocusStore;
    subscribe(listener: () => void): () => void;
  };
  useCrewProfiles: {
    <T>(selector: (state: { global: CrewGlobalDefaults; projects: Record<string, ProjectCrewProfile> }) => T): T;
    getState(): { global: CrewGlobalDefaults; projects: Record<string, ProjectCrewProfile> };
    subscribe(listener: () => void): () => void;
  };
  useCloseLead: {
    getState(): { pending: unknown };
    subscribe(listener: () => void): () => void;
  };
  resolveConfiguredBotAvatar(
    global: CrewGlobalDefaults,
    project: ProjectCrewProfile | undefined,
    role: BotRole,
    botId?: string,
  ): ConfiguredBotAvatar;
  resolveConfiguredFaceStyle(
    global: CrewGlobalDefaults,
    project: ProjectCrewProfile | undefined,
    role: BotRole,
    botId?: string,
  ): BotFaceStyle;
  resolveEffectiveRoles(
    global: CrewGlobalDefaults,
    project?: ProjectCrewProfile,
  ): readonly CrewRosterEntryLike[];
  parseCrewSubagentMention(title: string): string | null;
  resolveCrewSubagentBot(
    title: string,
    roster?: readonly CrewRosterEntryLike[],
  ): ResolvedCrewSubagentBot | null;
  readCrewFlowCrewsSafe(signal?: AbortSignal): Promise<FlowCrewRow[]>;
  readCrewThreadBotsSafe(threadId: string, signal?: AbortSignal): Promise<ThreadBotsReadResult>;
  resolveBotFaceState(bot: BotStatusInput | BotSessionState): BotState;
  isBotFaceStyle(value: unknown): value is BotFaceStyle;
  DEFAULT_BOT_STATUS_LABEL: Record<BotState, string>;
}

const DEFAULT_FALLBACK_AVATAR: ConfiguredBotAvatar = {
  faceStyle: "mochi",
  shape: "squircle",
  silhouetteShape: "squircle",
  color: "lavender",
  colorHex: "#8b7cf6",
  eyeInk: "#18181B",
  sunglasses: false,
};

const FALLBACK_CREW_GLOBAL_DEFAULTS: CrewGlobalDefaults = {
  defaultThreadMode: "team",
  chiefCommsMode: "standard",
  autoSetupProjects: true,
  botAnimations: "subtle",
  defaultFaceStyle: "mochi",
  maxParallelBots: 3,
  turnLimit: 40,
  worktreeCleanup: "on_archive",
  roles: [],
};

const useFallbackCrewProfiles = create<{
  global: CrewGlobalDefaults;
  projects: Record<string, ProjectCrewProfile>;
}>(() => ({
  global: FALLBACK_CREW_GLOBAL_DEFAULTS,
  projects: {},
}));

const useFallbackBotFocus = create<BotSessionFocusStore>(() => ({
  focused: null,
  focus: () => undefined,
  clear: () => undefined,
}));

export interface AccountSyncShell {
  SyncFooter: ComponentType<{ view: AccountView; reload(): void; settingsCurrent: boolean }>;
  useSignedInAccount(): { view: AccountView; reload(): void } | null;
}

interface SubscribableStore<S> {
  getState(): S;
  subscribe(listener: () => void): () => void;
}

function createSwappableStoreSubscription<S>(initial: SubscribableStore<S>) {
  const listeners = new Set<() => void>();
  let store: SubscribableStore<S> = initial;
  let unsub: (() => void) | undefined;
  const notify = () => { for (const l of listeners) l(); };
  const attach = () => {
    if (!unsub && listeners.size > 0) unsub = store.subscribe(notify);
  };
  return {
    subscribe(listener: () => void): () => void {
      listeners.add(listener);
      attach();
      return () => {
        listeners.delete(listener);
        if (listeners.size === 0) { unsub?.(); unsub = undefined; }
      };
    },
    swap(next: SubscribableStore<S>) {
      unsub?.();
      unsub = undefined;
      store = next;
      attach();
      notify();
    },
  };
}

const useFallbackCloseLead = create<{ pending: unknown }>(() => ({ pending: null }));
const profileSub = createSwappableStoreSubscription<{ global: CrewGlobalDefaults; projects: Record<string, ProjectCrewProfile> }>(useFallbackCrewProfiles);
const closeLeadSub = createSwappableStoreSubscription<{ pending: unknown }>(useFallbackCloseLead);
const focusSub = createSwappableStoreSubscription<BotSessionFocusStore>(useFallbackBotFocus);

let installedCrewShell: CrewShell | null = null;
let installedAccountSync: AccountSyncShell | null = null;
let crewShellLoader: (() => Promise<CrewShell>) | null = null;
let crewShellLoadPromise: Promise<CrewShell | null> | null = null;
let transcriptHostLoader: (() => Promise<unknown>) | null = null;
let transcriptHostLoaded = false;
const crewListeners = new Set<() => void>();
const subscribeCrewShell = (listener: () => void): (() => void) => {
  crewListeners.add(listener);
  return () => { crewListeners.delete(listener); };
};
export function registerCrewShellLoader(loader: (() => Promise<CrewShell>) | null): void {
  crewShellLoader = loader;
}
export function loadCrewShell(): Promise<CrewShell | null> {
  if (installedCrewShell) return Promise.resolve(installedCrewShell);
  if (!crewShellLoader) return Promise.resolve(null);
  crewShellLoadPromise ??= crewShellLoader()
    .then((mod) => {
      if (!installedCrewShell) installCrewShell(mod);
      return installedCrewShell ?? mod;
    })
    .catch(() => null)
    .finally(() => { crewShellLoadPromise = null; });
  return crewShellLoadPromise;
}
export function registerTranscriptHostLoader(loader: (() => Promise<unknown>) | null): void {
  transcriptHostLoader = loader;
}
export const hasTranscriptHostLoader = (): boolean => transcriptHostLoader !== null;
export const isTranscriptHostLoaded = (): boolean => transcriptHostLoaded;
export function ensureTranscriptHost(): Promise<boolean> {
  if (transcriptHostLoaded) return Promise.resolve(true);
  if (!transcriptHostLoader) return Promise.resolve(false);
  return transcriptHostLoader().then(() => { transcriptHostLoaded = true; return true; }).catch(() => false);
}
export function installCrewShell(next: CrewShell | null): void {
  installedCrewShell = next;
  profileSub.swap(next?.useCrewProfiles ?? useFallbackCrewProfiles);
  closeLeadSub.swap(next?.useCloseLead ?? useFallbackCloseLead);
  focusSub.swap(next?.useBotSessionFocus ?? useFallbackBotFocus);
  for (const listener of crewListeners) listener();
}
export function installAccountSync(next: AccountSyncShell | null): void {
  installedAccountSync = next;
}
export const getCrewShell = (): CrewShell | null => installedCrewShell;
export const useCrewShell = (): CrewShell | null =>
  useSyncExternalStore(subscribeCrewShell, getCrewShell, getCrewShell);
export const getAccountSync = (): AccountSyncShell | null => installedAccountSync;
export const useCrewProfilesSafe = <T,>(
  selector: (state: { global: CrewGlobalDefaults; projects: Record<string, ProjectCrewProfile> }) => T,
): T =>
  useSyncExternalStore(
    profileSub.subscribe,
    () => selector((installedCrewShell?.useCrewProfiles ?? useFallbackCrewProfiles).getState()),
  );
const getCloseLeadPending = (): boolean =>
  (installedCrewShell?.useCloseLead.getState().pending ?? null) !== null;
export const useCloseLeadPendingSafe = (): boolean =>
  useSyncExternalStore(closeLeadSub.subscribe, getCloseLeadPending);
const getFocusedThreadId = (): string | null =>
  (installedCrewShell?.useBotSessionFocus ?? useFallbackBotFocus).getState().focused?.threadId ?? null;
export const useBotSessionFocusedThreadId = (): string | null =>
  useSyncExternalStore(focusSub.subscribe, getFocusedThreadId);
export const getBotSessionFocusStore = () => installedCrewShell?.useBotSessionFocus ?? useFallbackBotFocus;
export const resolveConfiguredBotAvatarSafe = (
  global: CrewGlobalDefaults,
  project: ProjectCrewProfile | undefined,
  role: BotRole,
  botId?: string,
): ConfiguredBotAvatar =>
  installedCrewShell?.resolveConfiguredBotAvatar(global, project, role, botId) ?? DEFAULT_FALLBACK_AVATAR;

export const CREW_MENTION_FALLBACK_RE = /^crew\s+@([\w-]+)$/i;
export function readPersistedProfilesFallback(): { global?: CrewGlobalDefaults; projects?: Record<string, ProjectCrewProfile> } | null {
  try {
    const raw = window.localStorage.getItem("orbyn.crew.profiles.v1");
    if (!raw) return null;
    const parsed = JSON.parse(raw) as { state?: { global?: CrewGlobalDefaults; projects?: Record<string, ProjectCrewProfile> } };
    return parsed?.state ?? null;
  } catch {
    return null;
  }
}
