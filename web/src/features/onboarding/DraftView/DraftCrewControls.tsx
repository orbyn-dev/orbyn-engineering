import { useEffect, useState, type ReactNode } from "react";
import { ApiFailure } from "../../../api/client";
import {
  postThreadChannel,
  useCrewFlag,
  useCrewProfiles,
  type CrewThreadMode,
} from "../../crew";
import {
  forgetInitialThreadMode,
  hasBotMentionInText,
  rememberInitialThreadMode,
  SetupTeamBanner,
  ThreadModeToggle,
  type ChannelRouteOutcome,
} from "../../thread";

/**
 * Provides the Team | Solo mode toggle, inline "Set up team" prompt, SetupGate guard,
 * and Team-mode channel routing for `DraftView` when Crew Preview is active.
 */
export function useDraftCrewControls(projectId: string | null, busy: boolean): {
  mode: CrewThreadMode;
  setupBlocked: boolean;
  blockedMessage: string;
  modeToggle: ReactNode;
  setupBanner: ReactNode;
  isBlockedFor: (text: string) => boolean;
  preLaunchBlockReason: (text: string, hasAttachments: boolean) => string | null;
  rememberForThread: (threadId: string) => void;
  routeChannelPost: (
    threadId: string,
    text: string,
    hasAttachments: boolean,
    setError: (message: string | null) => void,
  ) => Promise<ChannelRouteOutcome>;
} {
  const crewEnabled = useCrewFlag();
  const globalMode = useCrewProfiles((state) => state.global.defaultThreadMode);
  const globalRoles = useCrewProfiles((state) => state.global.roles);
  const storedProfile = useCrewProfiles((state) =>
    projectId ? state.projects[projectId] : undefined,
  );
  const hydrateProject = useCrewProfiles((state) => state.hydrateProject);
  const applySetupGate = useCrewProfiles((state) => state.applySetupGate);
  const [modeOverride, setModeOverride] = useState<CrewThreadMode | null>(null);
  const [soloOnce, setSoloOnce] = useState(false);

  useEffect(() => {
    setModeOverride(null);
    setSoloOnce(false);
    if (!crewEnabled || !projectId) return;
    const abort = new AbortController();
    void hydrateProject(projectId, abort.signal);
    return () => abort.abort();
  }, [crewEnabled, projectId, hydrateProject]);

  const mode: CrewThreadMode =
    modeOverride ?? storedProfile?.defaultThreadMode ?? globalMode;
  const profileStatus = storedProfile?.status ?? "unconfigured";
  const enabledBots = (storedProfile?.roles ?? globalRoles).filter(
    (entry) => entry.enabled && entry.role !== "chief",
  );

  const modeToggle: ReactNode =
    crewEnabled && projectId !== null ? (
      <ThreadModeToggle
        mode={mode}
        disabled={busy}
        onChange={(next) => {
          setModeOverride(next);
          setSoloOnce(false);
        }}
      />
    ) : null;

  const setupBlocked =
    crewEnabled &&
    projectId !== null &&
    mode === "team" &&
    !soloOnce &&
    profileStatus !== "ready";

  const blockedMessage =
    profileStatus === "stale" && storedProfile?.staleReasons && storedProfile.staleReasons.length > 0
      ? `Team setup needs attention: ${storedProfile.staleReasons.join(" · ")}. Use Set up team or Run Solo once.`
      : "Set up your project team before starting in Team mode, or choose Run Solo once.";

  const setupBanner: ReactNode = setupBlocked ? (
    <SetupTeamBanner
      projectId={projectId}
      status={profileStatus}
      staleReasons={storedProfile?.staleReasons}
      onRunSoloOnce={() => {
        setSoloOnce(true);
        setModeOverride("solo");
      }}
    />
  ) : null;

  const isBlockedFor = (text: string): boolean => {
    if (!crewEnabled || projectId === null || mode === "solo" || soloOnce) return false;
    if (profileStatus === "stale" || profileStatus === "proposed" || profileStatus === "probing") {
      return true;
    }
    return profileStatus === "unconfigured" && hasBotMentionInText(text, enabledBots);
  };

  const preLaunchBlockReason = (text: string, hasAttachments: boolean): string | null => {
    if (isBlockedFor(text)) return blockedMessage;
    if (
      crewEnabled &&
      projectId !== null &&
      mode === "team" &&
      !soloOnce &&
      hasAttachments &&
      hasBotMentionInText(text, enabledBots)
    ) {
      return "Direct @bot mentions do not forward attachments yet. Remove attachments or send to Chief of Staff without @mention.";
    }
    return null;
  };

  const rememberForThread = (threadId: string) => {
    if (!crewEnabled || projectId === null) return;
    // Only carry an explicit Solo/Team toggle onto the opened thread; Run Solo once is spent on this initial turn.
    if (modeOverride !== null && !soloOnce) {
      rememberInitialThreadMode(threadId, mode);
    }
  };

  const routeChannelPost = async (
    threadId: string,
    text: string,
    hasAttachments: boolean,
    setError: (message: string | null) => void,
  ): Promise<ChannelRouteOutcome> => {
    if (!crewEnabled || projectId === null) return "admit";
    const hasMention = hasBotMentionInText(text, enabledBots);
    if (mode === "solo" || soloOnce) {
      if (soloOnce) {
        try {
          await postThreadChannel(threadId, {
            project_id: projectId,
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
      forgetInitialThreadMode(threadId);
      setError(
        "Direct @bot mentions do not forward attachments yet. Remove attachments or send to Chief of Staff without @mention.",
      );
      return "blocked";
    }
    try {
      const decision = await postThreadChannel(threadId, {
        project_id: projectId,
        text,
        mode: "team",
        reply_to_task_id: null,
        run_solo_once: false,
        estimated_files: null,
        requires_new_test: false,
      });
      switch (decision.target.kind) {
        case "setup_gate": {
          applySetupGate(projectId, decision.stale_reasons);
          const latestStatus =
            useCrewProfiles.getState().projects[projectId]?.status ?? profileStatus;
          if (
            decision.stale_reasons.length > 0 ||
            hasMention ||
            latestStatus === "proposed" ||
            latestStatus === "probing"
          ) {
            forgetInitialThreadMode(threadId);
            setError(
              decision.stale_reasons.length > 0
                ? `Team setup needs attention: ${decision.stale_reasons.join(" · ")}. Use Set up team or Run Solo once.`
                : blockedMessage,
            );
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
        if (
          profileStatus === "stale" ||
          profileStatus === "proposed" ||
          profileStatus === "probing" ||
          (profileStatus === "unconfigured" && hasMention)
        ) {
          forgetInitialThreadMode(threadId);
          setError(blockedMessage);
          return "blocked";
        }
        return "admit";
      }
      forgetInitialThreadMode(threadId);
      setError(
        failure instanceof ApiFailure
          ? failure.message
          : "Couldn't route message through Crew channel.",
      );
      return "blocked";
    }
  };

  return {
    mode,
    setupBlocked,
    blockedMessage,
    modeToggle,
    setupBanner,
    isBlockedFor,
    preLaunchBlockReason,
    rememberForThread,
    routeChannelPost,
  };
}
