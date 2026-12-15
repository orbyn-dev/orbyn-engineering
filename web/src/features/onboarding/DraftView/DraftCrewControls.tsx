import { useEffect, useState, type ReactNode } from "react";
import { ApiFailure } from "../../../api/client";
import {
  postThreadChannel,
  useCrewFlag,
  useCrewProfiles,
  type CrewThreadMode,
  type ProjectSetupStatus,
} from "../../crew";
import {
  forgetInitialThreadMode,
  hasBotMentionInText,
  rememberInitialThreadMode,
  SetupTeamBanner,
  ThreadModeToggle,
  type ChannelRouteOutcome,
} from "../../thread";

export const DRAFT_DISPATCHED_ATTACHMENT_WARNING =
  "Message routed to a Crew bot without forwarding attachments. Your attachments were kept in the draft.";

function blockedMessageFor(
  status: ProjectSetupStatus,
  staleReasons?: readonly string[],
): string {
  if (status === "stale" && staleReasons && staleReasons.length > 0) {
    return `Team setup needs attention: ${staleReasons.join(" · ")}. Use Set up team or Run Solo once.`;
  }
  if (status === "proposed") {
    return "Review and confirm your proposed team setup before starting in Team mode, or choose Run Solo once.";
  }
  if (status === "probing") {
    return "Team setup scan is still in progress. Finish setup before starting in Team mode, or choose Run Solo once.";
  }
  return "Set up your project team before starting in Team mode, or choose Run Solo once.";
}

function isGatedSetupStatus(status: ProjectSetupStatus): boolean {
  return status === "stale" || status === "proposed" || status === "probing";
}

export interface DraftCrewControls {
  crewEnabled: boolean;
  mode: CrewThreadMode;
  setupBlocked: boolean;
  blockedMessage: string;
  modeToggle: ReactNode;
  setupBanner: ReactNode;
  isBlockedFor: (text: string) => boolean;
  preLaunchBlockReason: (text: string, hasAttachments: boolean) => string | null;
  preflightCheck: (text: string, hasAttachments: boolean) => Promise<string | null>;
  rememberForThread: (threadId: string) => void;
  routeChannelPost: (
    threadId: string,
    text: string,
    hasAttachments: boolean,
    setError: (message: string | null) => void,
  ) => Promise<ChannelRouteOutcome>;
}

/**
 * Provides the Team | Solo mode toggle, inline "Set up team" prompt, SetupGate guard,
 * and Team/Solo channel routing for `DraftView` and `NewThreadDialog` when Crew Preview is active.
 */
export function useDraftCrewControls(projectId: string | null, busy: boolean, prompt?: string): DraftCrewControls {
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

  const profileStatus = storedProfile?.status ?? "unconfigured";
  const enabledBots = (storedProfile?.roles ?? globalRoles).filter(
    (entry) => entry.enabled && entry.role !== "chief",
  );

  // A fresh draft starts solo until Team can actually route it. A direct bot
  // mention still exposes setup, and an explicit mode choice always wins.
  const implicitSolo = prompt !== undefined && profileStatus === "unconfigured"
    && !hasBotMentionInText(prompt, enabledBots);
  const mode: CrewThreadMode = soloOnce ? "solo"
    : modeOverride ?? (implicitSolo ? "solo" : storedProfile?.defaultThreadMode ?? globalMode);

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
    crewEnabled
    && projectId !== null
    && mode === "team"
    && !soloOnce
    && profileStatus !== "ready";

  const blockedMessage = blockedMessageFor(profileStatus, storedProfile?.staleReasons);

  const setupBanner: ReactNode = setupBlocked ? (
    <SetupTeamBanner
      projectId={projectId}
      status={profileStatus}
      staleReasons={storedProfile?.staleReasons}
      onRunSoloOnce={() => {
        setSoloOnce(true);
      }}
    />
  ) : null;

  const isBlockedFor = (text: string): boolean => {
    if (!crewEnabled || projectId === null || mode === "solo" || soloOnce) return false;
    if (isGatedSetupStatus(profileStatus) || (profileStatus === "unconfigured" && modeOverride === "team")) return true;
    return profileStatus === "unconfigured" && hasBotMentionInText(text, enabledBots);
  };

  const preLaunchBlockReason = (text: string, hasAttachments: boolean): string | null => {
    if (isBlockedFor(text)) return blockedMessage;
    if (
      crewEnabled
      && projectId !== null
      && mode === "team"
      && !soloOnce
      && hasAttachments
      && hasBotMentionInText(text, enabledBots)
    ) {
      return "Direct @bot mentions do not forward attachments yet. Remove attachments or send to Chief of Staff without @mention.";
    }
    return null;
  };

  const preflightCheck = async (text: string, hasAttachments: boolean): Promise<string | null> => {
    const localReason = preLaunchBlockReason(text, hasAttachments);
    if (localReason) return localReason;
    if (!crewEnabled || projectId === null || mode === "solo" || soloOnce) return null;
    const fresh = await hydrateProject(projectId);
    const freshBots = fresh.roles.filter((entry) => entry.enabled && entry.role !== "chief");
    const freshMention = hasBotMentionInText(text, freshBots);
    if (isGatedSetupStatus(fresh.status)) {
      return blockedMessageFor(fresh.status, fresh.staleReasons);
    }
    if (fresh.status === "unconfigured" && (freshMention || modeOverride === "team")) {
      return blockedMessageFor("unconfigured");
    }
    if (freshMention && hasAttachments) {
      return "Direct @bot mentions do not forward attachments yet. Remove attachments or send to Chief of Staff without @mention.";
    }
    return null;
  };

  const rememberForThread = (threadId: string) => {
    if (!crewEnabled || projectId === null) return;
    // Only carry an explicit Solo/Team toggle onto the opened thread; Run Solo once is spent on this initial turn.
    if ((modeOverride !== null || implicitSolo) && !soloOnce) {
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
    const latestProfile = useCrewProfiles.getState().projects[projectId] ?? storedProfile;
    const latestStatus = latestProfile?.status ?? profileStatus;
    const latestBots = (latestProfile?.roles ?? globalRoles).filter(
      (entry) => entry.enabled && entry.role !== "chief",
    );
    const hasMention = hasBotMentionInText(text, latestBots);
    if (mode === "solo" || soloOnce) {
      const wasSoloOnce = soloOnce;
      try {
        await postThreadChannel(threadId, {
          project_id: projectId,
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
      if (wasSoloOnce) setSoloOnce(false);
      return "admit";
    }
    if (latestStatus === "unconfigured" && !hasMention) {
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
          if (decision.stale_reasons.length > 0 || hasMention || isGatedSetupStatus(latestStatus)) {
            forgetInitialThreadMode(threadId);
            setError(
              decision.stale_reasons.length > 0
                ? blockedMessageFor("stale", decision.stale_reasons)
                : blockedMessageFor(latestStatus, latestProfile?.staleReasons),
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
          if (hasAttachments) {
            setError(DRAFT_DISPATCHED_ATTACHMENT_WARNING);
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
        if (isGatedSetupStatus(latestStatus) || (latestStatus === "unconfigured" && hasMention)) {
          forgetInitialThreadMode(threadId);
          setError(blockedMessageFor(latestStatus, latestProfile?.staleReasons));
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
    crewEnabled,
    mode,
    setupBlocked,
    blockedMessage,
    modeToggle,
    setupBanner,
    isBlockedFor,
    preLaunchBlockReason,
    preflightCheck,
    rememberForThread,
    routeChannelPost,
  };
}
