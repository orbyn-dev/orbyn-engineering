import { useEffect, useMemo, useState, type ReactNode } from "react";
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

export function rememberInitialThreadMode(
  threadId: string,
  mode: CrewThreadMode,
  soloOnce = false,
): void {
  initialThreadModes.set(threadId, { mode, soloOnce });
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

  const [modeOverride, setModeOverride] = useState<CrewThreadMode | null>(
    () => initialThreadModes.get(thread.id)?.mode ?? null,
  );
  const [soloOnce, setSoloOnce] = useState(
    () => initialThreadModes.get(thread.id)?.soloOnce ?? false,
  );

  useEffect(() => {
    const remembered = initialThreadModes.get(thread.id);
    if (remembered) {
      initialThreadModes.delete(thread.id);
      setModeOverride(remembered.mode);
      setSoloOnce(remembered.soloOnce);
    } else {
      setModeOverride(null);
      setSoloOnce(false);
    }
    if (!crewEnabled || !thread.project_id) return;
    const abort = new AbortController();
    void hydrateProject(thread.project_id, abort.signal);
    return () => abort.abort();
  }, [crewEnabled, thread.id, thread.project_id, hydrateProject]);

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
    const hasMention = /(^|\s)@[A-Za-z0-9_-]+/.test(text);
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
