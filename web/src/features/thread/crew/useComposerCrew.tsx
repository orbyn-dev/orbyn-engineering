import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { ApiFailure } from "../../../api/client";
import type { Thread } from "../../../api/types";
import {
  postThreadChannel,
  useCrewFlag,
  useCrewProfiles,
  type BotRole,
  type CrewThreadMode,
  type ProjectSetupStatus,
} from "../../crew";
import { SetupTeamBanner } from "./SetupTeamBanner";
import { ThreadModeToggle } from "./ThreadModeToggle";

export interface CrewMentionBot {
  id: string;
  name: string;
  role: BotRole;
  statusLabel: string;
}

export type ChannelRouteOutcome = "admit" | "dispatched" | "blocked";

export const CREW_THREAD_MODES_STORAGE_KEY = "orbyn.crew.threadModes.v1";
const MAX_PERSISTED_THREAD_MODES = 200;

/** In-memory fallback used only when `window.localStorage` is unavailable. */
const memoryThreadModes = new Map<string, CrewThreadMode>();

function readPersistedThreadModes(): Map<string, CrewThreadMode> {
  try {
    const raw = window.localStorage.getItem(CREW_THREAD_MODES_STORAGE_KEY);
    if (!raw) return new Map();
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
      return new Map();
    }
    const map = new Map<string, CrewThreadMode>();
    for (const [id, mode] of Object.entries(parsed as Record<string, unknown>)) {
      if (mode === "team" || mode === "solo") map.set(id, mode);
    }
    return map;
  } catch {
    return new Map(memoryThreadModes);
  }
}

function writePersistedThreadModes(map: Map<string, CrewThreadMode>): void {
  while (map.size > MAX_PERSISTED_THREAD_MODES) {
    const oldest = map.keys().next().value;
    if (oldest === undefined) break;
    map.delete(oldest);
  }
  try {
    window.localStorage.setItem(
      CREW_THREAD_MODES_STORAGE_KEY,
      JSON.stringify(Object.fromEntries(map)),
    );
  } catch {
    memoryThreadModes.clear();
    for (const [k, v] of map) memoryThreadModes.set(k, v);
  }
}

/** Live per-thread mode selection shared between Composer and banner retries. */
const activeThreadModes = new Map<string, { mode: CrewThreadMode | null; soloOnce: boolean }>();
const modeListeners = new Set<(threadId: string) => void>();

function notifyModeListeners(threadId: string): void {
  for (const listener of modeListeners) listener(threadId);
}

export function hasBotMentionInText(
  text: string,
  bots: readonly { id: string; name: string }[],
): boolean {
  const tokens = new Set<string>(["everyone"]);
  for (const bot of bots) {
    if (bot.id.trim()) tokens.add(bot.id.trim().toLowerCase());
    const firstWord = bot.name.trim().split(/\s+/)[0];
    if (firstWord) tokens.add(firstWord.toLowerCase());
    const compact = bot.name.trim().replace(/\s+/g, "").toLowerCase();
    if (compact) tokens.add(compact);
  }
  const re = /(?:^|\s)@([A-Za-z0-9_-]+)(?![./A-Za-z0-9_-])/g;
  for (const match of text.matchAll(re)) {
    const token = match[1]?.toLowerCase();
    if (token && tokens.has(token)) return true;
  }
  return false;
}

export function getRememberedThreadMode(threadId: string): CrewThreadMode | null {
  return readPersistedThreadModes().get(threadId) ?? null;
}

export function rememberInitialThreadMode(
  threadId: string,
  mode: CrewThreadMode,
): void {
  const map = readPersistedThreadModes();
  map.delete(threadId);
  map.set(threadId, mode);
  writePersistedThreadModes(map);
}

export function forgetInitialThreadMode(threadId: string): void {
  const map = readPersistedThreadModes();
  if (map.delete(threadId)) writePersistedThreadModes(map);
  activeThreadModes.delete(threadId);
}

export function clearInitialThreadModes(): void {
  memoryThreadModes.clear();
  try {
    window.localStorage.removeItem(CREW_THREAD_MODES_STORAGE_KEY);
  } catch {
    // Storage disabled.
  }
  activeThreadModes.clear();
}

const DISPATCHED_ATTACHMENT_WARNING =
  "Message routed to a Crew bot without forwarding attachments. Your attachments were kept so you can send them to Chief of Staff.";

function setupGateMessage(
  staleReasons?: readonly string[],
  status?: ProjectSetupStatus,
): string {
  if (staleReasons && staleReasons.length > 0) {
    return `Team setup needs attention: ${staleReasons.join(" · ")}. Use Set up team or Run Solo once.`;
  }
  if (status === "proposed") {
    return "Review and confirm your proposed team setup before sending in Team mode, or choose Run Solo once.";
  }
  if (status === "probing") {
    return "Team setup scan is still in progress. Finish setup before sending in Team mode, or choose Run Solo once.";
  }
  return "Set up your project team before sending in Team mode, or choose Run Solo once.";
}

/**
 * Encapsulates Crew Team/Solo mode, SetupTeamBanner, `@Bot` mention candidates,
 * and channel routing (enforcing SetupGate & NoSilentModelSwap) for `Composer.tsx`.
 */
export function useComposerCrew(
  thread: Thread,
  side: boolean,
  busy: boolean,
  setError: (message: string | null) => void,
) {
  const crewEnabled = useCrewFlag() && !side;
  const globalMode = useCrewProfiles((state) => state.global.defaultThreadMode);
  const globalRoles = useCrewProfiles((state) => state.global.roles);
  const storedProfile = useCrewProfiles((state) => state.projects[thread.project_id]);
  const hydrateProject = useCrewProfiles((state) => state.hydrateProject);
  const applySetupGate = useCrewProfiles((state) => state.applySetupGate);

  const [modeOverride, setModeOverride] = useState<CrewThreadMode | null>(
    () => activeThreadModes.get(thread.id)?.mode ?? getRememberedThreadMode(thread.id),
  );
  const [soloOnce, setSoloOnce] = useState(
    () => activeThreadModes.get(thread.id)?.soloOnce ?? false,
  );
  const lastThreadIdRef = useRef(thread.id);

  useEffect(() => {
    const sync = (changedThreadId: string) => {
      if (changedThreadId !== thread.id) return;
      const entry = activeThreadModes.get(thread.id);
      setModeOverride(entry?.mode ?? null);
      setSoloOnce(entry?.soloOnce ?? false);
    };
    modeListeners.add(sync);
    return () => {
      modeListeners.delete(sync);
    };
  }, [thread.id]);

  useEffect(() => {
    if (lastThreadIdRef.current !== thread.id) {
      lastThreadIdRef.current = thread.id;
      const active = activeThreadModes.get(thread.id);
      if (active) {
        setModeOverride(active.mode);
        setSoloOnce(active.soloOnce);
      } else {
        setModeOverride(getRememberedThreadMode(thread.id));
        setSoloOnce(false);
      }
    } else {
      const active = activeThreadModes.get(thread.id);
      if (active) {
        setModeOverride(active.mode);
        setSoloOnce(active.soloOnce);
      } else {
        const remembered = getRememberedThreadMode(thread.id);
        if (remembered !== null && modeOverride === null && !soloOnce) {
          setModeOverride(remembered);
        }
      }
    }
  }, [thread.id, modeOverride, soloOnce]);

  useEffect(() => {
    if (!crewEnabled || !thread.project_id) return;
    const abort = new AbortController();
    void hydrateProject(thread.project_id, abort.signal);
    return () => abort.abort();
  }, [crewEnabled, thread.project_id, hydrateProject]);

  const mode: CrewThreadMode = soloOnce
    ? "solo"
    : (modeOverride ?? storedProfile?.defaultThreadMode ?? globalMode);
  const profileStatus = storedProfile?.status ?? "unconfigured";
  const roles = storedProfile?.roles ?? globalRoles;

  const mentionBots = useMemo<CrewMentionBot[]>(() => {
    if (!crewEnabled || mode !== "team") return [];
    const roleMap: Record<string, BotRole> = {
      chief: "chief_of_staff",
      chief_of_staff: "chief_of_staff",
      build: "builder",
      builder: "builder",
      review: "reviewer",
      reviewer: "reviewer",
      research: "researcher",
      researcher: "researcher",
      design: "designer",
      designer: "designer",
      qa: "qa",
      tester: "qa",
      custom: "custom",
    };
    return roles
      .filter((entry) => entry.enabled && entry.role !== "chief")
      .map((entry) => ({
        id: entry.id,
        name: entry.name,
        role: roleMap[entry.role] ?? "builder",
        statusLabel: entry.isolatedWorktree ? "Isolated" : "Ready",
      }));
  }, [crewEnabled, mode, roles]);

  const showSetupBanner =
    crewEnabled
    && mode === "team"
    && !soloOnce
    && profileStatus !== "ready";

  const modeToggle: ReactNode = crewEnabled ? (
    <ThreadModeToggle
      mode={mode}
      disabled={busy}
      onChange={(next) => {
        activeThreadModes.set(thread.id, { mode: next, soloOnce: false });
        setModeOverride(next);
        setSoloOnce(false);
        rememberInitialThreadMode(thread.id, next);
        notifyModeListeners(thread.id);
      }}
    />
  ) : null;

  const setupBanner: ReactNode = showSetupBanner ? (
    <SetupTeamBanner
      projectId={thread.project_id}
      status={profileStatus}
      staleReasons={storedProfile?.staleReasons}
      onRunSoloOnce={() => {
        activeThreadModes.set(thread.id, { mode: "solo", soloOnce: true });
        setSoloOnce(true);
        setModeOverride("solo");
        notifyModeListeners(thread.id);
        setError(null);
      }}
    />
  ) : null;

  /**
   * Routes through `POST /api/crew/threads/{id}/channel/post` in both Team and Solo modes.
   * Explicit Solo sends `{ mode: "solo", run_solo_once: false }` so backend `ThreadChannelService`
   * records `last_mode = Some(Solo)` and disables `<chief_of_staff_coordinator>` & Team guardrails.
   * Enforces SetupGate and NoSilentModelSwap for Stale/Proposed/Probing projects and explicit `@Bot`
   * mentions, while letting plain prompts on Unconfigured projects run directly alongside the banner.
   */
  const routeChannelPost = async (
    text: string,
    hasAttachments = false,
  ): Promise<ChannelRouteOutcome> => {
    if (!crewEnabled) return "admit";
    const enabledBots = roles.filter((entry) => entry.enabled && entry.role !== "chief");
    const hasMention = hasBotMentionInText(text, enabledBots);
    if (mode === "solo" || soloOnce) {
      const wasSoloOnce = soloOnce;
      try {
        await postThreadChannel(thread.id, {
          project_id: thread.project_id,
          text,
          mode: "solo",
          reply_to_task_id: null,
          run_solo_once: wasSoloOnce,
          estimated_files: null,
          requires_new_test: false,
        });
      } catch {
        // Solo fallback proceeds directly when channel route is offline/404.
      }
      if (wasSoloOnce) {
        activeThreadModes.delete(thread.id);
        notifyModeListeners(thread.id);
      }
      if (wasSoloOnce && lastThreadIdRef.current === thread.id) {
        setSoloOnce(false);
        setModeOverride(null);
      }
      return "admit";
    }

    if (profileStatus === "unconfigured" && !hasMention) {
      return "admit";
    }
    if (hasMention && hasAttachments) {
      setError(
        "Direct @bot mentions do not forward attachments yet. Remove attachments or send to Chief of Staff without @mention.",
      );
      return "blocked";
    }

    try {
      const decision = await postThreadChannel(thread.id, {
        project_id: thread.project_id,
        text,
        mode: "team",
        reply_to_task_id: null,
        run_solo_once: false,
        estimated_files: null,
        requires_new_test: false,
      });
      switch (decision.target.kind) {
        case "setup_gate": {
          applySetupGate(thread.project_id, decision.stale_reasons);
          const isGatedStatus =
            profileStatus === "stale"
            || profileStatus === "proposed"
            || profileStatus === "probing";
          if (decision.stale_reasons.length > 0 || hasMention || isGatedStatus) {
            setError(setupGateMessage(decision.stale_reasons, profileStatus));
            return "blocked";
          }
          return "admit";
        }
        case "direct_bot":
        case "direct_bots":
        case "everyone":
        case "reply_to_task":
        case "continue":
          if (hasAttachments) {
            setError(DISPATCHED_ATTACHMENT_WARNING);
          }
          return "dispatched";
        case "cos_direct":
        case "cos_plan":
        default:
          return "admit";
      }
    } catch (failure) {
      const offlineOrLegacy =
        failure instanceof ApiFailure
          ? failure.status === 0 || failure.status === 404 || failure.status === 501
          : true;
      if (offlineOrLegacy) {
        if (
          profileStatus === "stale"
          || profileStatus === "proposed"
          || profileStatus === "probing"
          || (profileStatus === "unconfigured" && hasMention)
        ) {
          setError(setupGateMessage(storedProfile?.staleReasons, profileStatus));
          return "blocked";
        }
        return "admit";
      }
      setError(failure instanceof ApiFailure ? failure.message : "Couldn't route message through Crew channel.");
      return "blocked";
    }
  };

  return {
    crewEnabled,
    mode,
    mentionBots,
    modeToggle,
    setupBanner,
    routeChannelPost,
  };
}
