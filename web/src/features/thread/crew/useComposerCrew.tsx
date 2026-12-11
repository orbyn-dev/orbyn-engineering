import { X } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { create } from "zustand";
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

export interface CrewReplyTarget {
  taskId: string;
  botId: string;
  botName: string;
}

export const useCrewReplyTargets = create<{
  byThread: Record<string, CrewReplyTarget | undefined>;
  setReplyTarget: (threadId: string, target: CrewReplyTarget) => void;
  clearReplyTarget: (threadId: string) => void;
}>((set) => ({
  byThread: {},
  setReplyTarget(threadId, target) {
    set((state) => ({
      byThread: { ...state.byThread, [threadId]: target },
    }));
  },
  clearReplyTarget(threadId) {
    set((state) => {
      if (!(threadId in state.byThread)) return state;
      const next = { ...state.byThread };
      delete next[threadId];
      return { byThread: next };
    });
  },
}));

export type ChannelRouteOutcome = "admit" | "dispatched" | "blocked";

/** Carries a user's Team/Solo mode chosen in DraftView onto the newly created thread. */
const initialThreadModes = new Map<string, { mode: CrewThreadMode; soloOnce: boolean }>();

export function hasBotMentionInText(
  text: string,
  bots: readonly { id: string; name: string }[],
): boolean {
  const tokens = new Set<string>(["everyone"]);
  const names: string[] = [];
  for (const bot of bots) {
    if (bot.id.trim()) tokens.add(bot.id.trim().toLowerCase());
    const trimmedName = bot.name.trim();
    if (trimmedName) names.push(trimmedName.toLowerCase());
    const firstWord = trimmedName.split(/\s+/)[0];
    if (firstWord) tokens.add(firstWord.toLowerCase());
    const compact = trimmedName.replace(/\s+/g, "").toLowerCase();
    if (compact) tokens.add(compact);
  }
  const quoted = /(?:^|\s)@["']([^"']+)["']/g;
  for (const match of text.matchAll(quoted)) {
    const candidate = match[1]?.trim().toLowerCase();
    if (!candidate) continue;
    const compactCandidate = candidate.replace(/\s+/g, "");
    if (tokens.has(candidate) || tokens.has(compactCandidate) || names.includes(candidate)) {
      return true;
    }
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
}

export function clearInitialThreadModes(): void {
  initialThreadModes.clear();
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
  const replyTarget = useCrewReplyTargets((state) => state.byThread[thread.id]);
  const clearReplyTarget = useCrewReplyTargets((state) => state.clearReplyTarget);

  const [modeOverride, setModeOverride] = useState<CrewThreadMode | null>(
    () => initialThreadModes.get(thread.id)?.mode ?? null,
  );
  const [soloOnce, setSoloOnce] = useState(false);
  const lastThreadIdRef = useRef(thread.id);

  useEffect(() => {
    if (lastThreadIdRef.current !== thread.id) {
      lastThreadIdRef.current = thread.id;
      const remembered = initialThreadModes.get(thread.id);
      if (remembered) {
        initialThreadModes.delete(thread.id);
        setModeOverride(remembered.mode);
      } else {
        setModeOverride(null);
      }
      setSoloOnce(false);
    } else if (initialThreadModes.has(thread.id)) {
      const remembered = initialThreadModes.get(thread.id)!;
      initialThreadModes.delete(thread.id);
      setModeOverride(remembered.mode);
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
    profileStatus !== "ready";

  const modeToggle: ReactNode = crewEnabled ? (
    <ThreadModeToggle
      mode={mode}
      disabled={busy}
      onChange={(next) => {
        setModeOverride(next);
        setSoloOnce(false);
      }}
    />
  ) : null;

  const setupBanner: ReactNode = showSetupBanner ? (
    <SetupTeamBanner
      projectId={thread.project_id}
      status={profileStatus}
      staleReasons={storedProfile?.staleReasons}
      onRunSoloOnce={() => {
        setSoloOnce(true);
        setModeOverride("solo");
        setError(null);
      }}
    />
  ) : null;

  const replyBanner: ReactNode =
    crewEnabled && replyTarget ? (
      <div className="crew-reply-bar" role="status" aria-label={`Replying to ${replyTarget.botName}`}>
        <span className="crew-reply-bar-copy">
          Replying to <strong>{replyTarget.botName}</strong>
          <span className="crew-rtask">{replyTarget.taskId}</span>
        </span>
        <button
          type="button"
          className="crew-reply-bar-dismiss"
          aria-label="Clear task reply"
          onClick={() => clearReplyTarget(thread.id)}
        >
          <X size={12} aria-hidden="true" />
        </button>
      </div>
    ) : null;

  /**
   * Routes through `POST /api/crew/threads/{id}/channel/post` in Team mode.
   * Enforces SetupGate and NoSilentModelSwap for Stale, Proposed, and Probing projects
   * and explicit `@Bot` mentions / task replies, while letting plain prompts on Unconfigured
   * projects run directly alongside the non-blocking "Set up team" banner.
   */
  const routeChannelPost = async (
    text: string,
    hasAttachments = false,
  ): Promise<ChannelRouteOutcome> => {
    if (!crewEnabled) return "admit";
    const enabledBots = roles.filter((entry) => entry.enabled && entry.role !== "chief");
    const hasMention = hasBotMentionInText(text, enabledBots);
    const activeReplyTaskId = replyTarget?.taskId ?? null;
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
      }
      return "admit";
    }

    if (profileStatus === "unconfigured" && !hasMention && !activeReplyTaskId) {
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
        reply_to_task_id: activeReplyTaskId,
        run_solo_once: false,
        estimated_files: null,
        requires_new_test: false,
      });
      switch (decision.target.kind) {
        case "setup_gate": {
          applySetupGate(thread.project_id, decision.stale_reasons);
          const latestStatus =
            useCrewProfiles.getState().projects[thread.project_id]?.status ?? profileStatus;
          if (
            decision.stale_reasons.length > 0 ||
            hasMention ||
            Boolean(activeReplyTaskId) ||
            latestStatus === "proposed" ||
            latestStatus === "probing"
          ) {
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
          if (activeReplyTaskId) clearReplyTarget(thread.id);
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
          profileStatus === "stale" ||
          profileStatus === "proposed" ||
          profileStatus === "probing" ||
          (profileStatus === "unconfigured" && (hasMention || Boolean(activeReplyTaskId)))
        ) {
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
    replyBanner,
    routeChannelPost,
  };
}
