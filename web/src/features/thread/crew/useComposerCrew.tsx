import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { ApiFailure } from "../../../api/client";
import type { Thread } from "../../../api/types";
import {
  postThreadChannel,
  useCrewFlag,
  useCrewProfiles,
  type BotRole,
  type CrewThreadMode,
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

/** Carries a user's Team/Solo mode chosen in DraftView onto the newly created thread. */
const initialThreadModes = new Map<string, { mode: CrewThreadMode; soloOnce: boolean }>();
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

export function rememberInitialThreadMode(
  threadId: string,
  mode: CrewThreadMode,
): void {
  initialThreadModes.set(threadId, { mode, soloOnce: false });
}

export function forgetInitialThreadMode(threadId: string): void {
  initialThreadModes.delete(threadId);
  activeThreadModes.delete(threadId);
}

export function clearInitialThreadModes(): void {
  initialThreadModes.clear();
  activeThreadModes.clear();
}

function setupGateMessage(staleReasons?: readonly string[]): string {
  if (staleReasons && staleReasons.length > 0) {
    return `Team setup needs attention: ${staleReasons.join(" · ")}. Use Set up team or Run Solo once.`;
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
    () => activeThreadModes.get(thread.id)?.mode ?? initialThreadModes.get(thread.id)?.mode ?? null,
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
      const remembered = initialThreadModes.get(thread.id);
      if (remembered) {
        initialThreadModes.delete(thread.id);
        activeThreadModes.set(thread.id, { mode: remembered.mode, soloOnce: false });
        setModeOverride(remembered.mode);
        setSoloOnce(false);
        notifyModeListeners(thread.id);
      } else {
        const active = activeThreadModes.get(thread.id);
        setModeOverride(active?.mode ?? null);
        setSoloOnce(active?.soloOnce ?? false);
      }
    } else if (initialThreadModes.has(thread.id)) {
      const remembered = initialThreadModes.get(thread.id)!;
      initialThreadModes.delete(thread.id);
      activeThreadModes.set(thread.id, { mode: remembered.mode, soloOnce: false });
      setModeOverride(remembered.mode);
      setSoloOnce(false);
      notifyModeListeners(thread.id);
    }
  }, [thread.id]);

  useEffect(() => {
    if (!crewEnabled || !thread.project_id) return;
    const abort = new AbortController();
    void hydrateProject(thread.project_id, abort.signal);
    return () => abort.abort();
  }, [crewEnabled, thread.project_id, hydrateProject]);

  const mode: CrewThreadMode =
    modeOverride ?? storedProfile?.defaultThreadMode ?? globalMode;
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
    crewEnabled &&
    mode === "team" &&
    !soloOnce &&
    (profileStatus === "unconfigured" || profileStatus === "stale");

  const modeToggle: ReactNode = crewEnabled ? (
    <ThreadModeToggle
      mode={mode}
      disabled={busy}
      onChange={(next) => {
        activeThreadModes.set(thread.id, { mode: next, soloOnce: false });
        setModeOverride(next);
        setSoloOnce(false);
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
   * Routes through `POST /api/crew/threads/{id}/channel/post` in Team mode.
   * Enforces SetupGate and NoSilentModelSwap for Stale projects and explicit `@Bot`
   * mentions, while letting plain prompts on Unconfigured projects run directly
   * alongside the non-blocking "Set up team" banner.
   */
  const routeChannelPost = async (
    text: string,
    hasAttachments = false,
  ): Promise<ChannelRouteOutcome> => {
    if (!crewEnabled) return "admit";
    const enabledBots = roles.filter((entry) => entry.enabled && entry.role !== "chief");
    const hasMention = hasBotMentionInText(text, enabledBots);
    if (mode === "solo" || soloOnce) {
      if (soloOnce) {
        try {
          await postThreadChannel(thread.id, {
            project_id: thread.project_id,
            text,
            mode: "solo",
            reply_to_task_id: null,
            run_solo_once: true,
            estimated_files: null,
            requires_new_test: false,
          });
        } catch {
          // Solo-once fallback proceeds directly when channel route is offline/404.
        }
        if (activeThreadModes.get(thread.id)?.soloOnce) {
          activeThreadModes.delete(thread.id);
          notifyModeListeners(thread.id);
        }
        if (lastThreadIdRef.current === thread.id) {
          setSoloOnce(false);
          setModeOverride(null);
        }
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
          if (decision.stale_reasons.length > 0 || hasMention) {
            setError(setupGateMessage(decision.stale_reasons));
            return "blocked";
          }
          return "admit";
        }
        case "direct_bot":
        case "direct_bots":
        case "everyone":
        case "reply_to_task":
        case "continue":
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
        if (profileStatus === "stale" || (profileStatus === "unconfigured" && hasMention)) {
          setError(setupGateMessage(storedProfile?.staleReasons));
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
