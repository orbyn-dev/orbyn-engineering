import { useEffect, useMemo, useState } from "react";
import { readPreferences } from "../api";
import { useDraftStore } from "../../../product/state/draftStore";
import { routeHref } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import {
  BotFace,
  chiefUnavailable as unavailable,
  postThreadChannel,
  readDraftCrewState,
  resolveConfiguredBotAvatar,
  useBotStateReaction,
  useCrewFlag,
  useCrewProfiles,
  type CrewThreadMode,
  type DraftCrewState,
} from "../../crew";
import { rememberInitialThreadMode, ThreadModeToggle, type ChannelRouteOutcome } from "../../thread";

const changed = "Chief of Staff settings changed. Review the updated draft and send again.";

export type DraftCrewControls = ReturnType<typeof useDraftCrewControls>;

export function useDraftCrewControls(projectId: string | null, busy: boolean) {
  const enabled = useCrewFlag();
  const crewEnabled = enabled && projectId !== null;
  const revision = useUi((state) => state.preferencesRevision);
  const global = useCrewProfiles((state) => state.global);
  const profile = useCrewProfiles((state) => projectId ? state.projects[projectId] : undefined);
  const [attempt, setAttempt] = useState(0);
  // A settings edit invalidates both the displayed choice and any in-flight preflight.
  const scope = useMemo(() => ({ projectId, crewEnabled, revision, profile, global, attempt }),
    [projectId, crewEnabled, revision, profile, global, attempt]);
  const [result, setResult] = useState<{ scope: typeof scope; signal: AbortSignal; state: DraftCrewState; error?: string }>();
  const [modeOverride, setModeOverride] = useState<{ scope: typeof scope; mode: CrewThreadMode } | null>(null);
  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    if (crewEnabled) {
      void readDraftCrewState(projectId, signal).then((state) => {
        if (!signal.aborted) setResult({ scope, signal, state });
      }).catch(() => {
        if (!signal.aborted) setResult({ scope, signal, state: { status: "unconfigured", chief: null }, error: unavailable });
      });
    } else {
      setResult({ scope, signal, state: { status: "unconfigured", chief: null } });
    }
    return () => controller.abort();
  }, [scope, projectId, crewEnabled]);

  const current = result?.scope === scope ? result : null;
  const crewState = current?.state ?? null;
  const chief = crewState?.chief ?? null;
  const status = crewState?.status ?? "unconfigured";
  const teamAvailable = Boolean(chief);
  const keepSolo = useDraftStore((draft) => projectId !== null && draft.soloSetupProject === projectId);
  const mode: CrewThreadMode = !chief || keepSolo ? "solo"
    : modeOverride?.scope === scope ? modeOverride.mode : chief.mode;
  const loading = crewEnabled && !current;
  const reason = loading ? "Checking Chief of Staff…" : current?.error ?? null;
  const preflightCheck = async (_text: string, _attachments: boolean, selectedEngine?: string) => {
    if (reason || !crewEnabled) return reason;
    if (!current || current.signal.aborted) return changed;
    try {
      const [fresh, preferences] = await Promise.all([
        readDraftCrewState(projectId, current.signal),
        chief ? readPreferences(projectId, current.signal) : null,
      ]);
      if (current.signal.aborted) return changed;
      if (JSON.stringify(fresh.chief) !== JSON.stringify(chief)) {
        setResult({ ...current, state: fresh });
        return changed;
      }
      const activeEngine = selectedEngine ?? fresh.chief?.engine ?? chief?.engine;
      const disabled = preferences?.find(({ key }) => key === "disabled_engines")?.value;
      if (preferences && activeEngine && (!Array.isArray(disabled) || disabled.includes(activeEngine))) {
        throw new Error(unavailable);
      }
      if (fresh.status !== status) {
        setResult({ ...current, state: fresh });
      }
      return null;
    } catch {
      if (!current.signal.aborted) {
        setResult({ ...current, state: { status: "unconfigured", chief: null }, error: unavailable });
      }
      return unavailable;
    }
  };

  const routeChannelPost = async (
    threadId: string, text: string, _attachments: boolean, setError: (message: string | null) => void,
  ): Promise<ChannelRouteOutcome> => {
    if (!crewEnabled) return "admit";
    try {
      const decision = await postThreadChannel(threadId, {
        project_id: projectId, text, mode, run_solo_once: false,
        estimated_files: null, requires_new_test: false,
      });
      if (decision.target.kind === "cos_direct") return "admit";
      if (decision.target.kind === "setup_gate") useCrewProfiles.getState().applySetupGate(projectId, decision.stale_reasons);
    } catch {
      // Never fall through to a second send when the routing outcome is unknown.
    }
    setError(unavailable);
    return "blocked";
  };

  const chiefAvatar = resolveConfiguredBotAvatar(global, profile, "chief_of_staff");
  const chiefState = busy ? "working" : loading ? "thinking" : current?.error ? "failed" : "idle";
  const chiefReaction = useBotStateReaction(`draft:${projectId ?? "none"}`, chiefState);

  return {
    crewEnabled, chief, status, mode, loading,
    setupBlocked: !!reason, blockedMessage: reason ?? unavailable,
    modeToggle: crewEnabled ? (
      <>
        <span title="Chief of Staff" className="composer-chief">
          <BotFace
            role="chief_of_staff"
            faceStyle={chiefAvatar.faceStyle}
            shape={chiefAvatar.silhouetteShape}
            color={chiefAvatar.colorHex}
            phaseSeed={projectId ?? "draft-chief"}
            size={28}
            label="Chief of Staff"
            state={chiefState}
            reaction={chiefReaction}
          />
        </span>
        {!loading && !current?.error ? (
          <ThreadModeToggle
            mode={mode}
            disabled={busy}
            teamDisabled={!teamAvailable}
            teamTitle={
              status === "stale" || status === "proposed" || status === "probing"
                ? "Finish Crew setup for this project to use Team mode"
                : status === "ready"
                  ? "Configure Chief of Staff for this project to use Team mode"
                  : "Set up Crew for this project to use Team mode"
            }
            onChange={(next) => {
              if (keepSolo && next === "team") useDraftStore.setState({ soloSetupProject: null });
              setModeOverride({ scope, mode: next });
            }}
          />
        ) : null}
      </>
    ) : null,
    setupBanner: reason ? (
      <div className={current?.error ? "draft-crew-banner draft-crew-banner-error" : "draft-crew-banner"} role="status">
        <span>{reason}</span>
        {current?.error ? <Button small onClick={() => setAttempt((value) => value + 1)}>Retry</Button> : null}
      </div>
    ) : crewEnabled && !busy && !teamAvailable ? (
      <a className="btn btn-quiet btn-small" href={routeHref({ name: "crew", tab: "setup", repo: projectId })}
        onClick={() => useDraftStore.setState({ soloSetupProject: projectId })}>Team setup</a>
    ) : null,
    isBlockedFor: (_text: string) => !!reason,
    preflightCheck,
    rememberForThread: (threadId: string) => {
      if (crewEnabled) rememberInitialThreadMode(threadId, mode);
      if (keepSolo) useDraftStore.setState({ soloSetupProject: null });
    },
    routeChannelPost,
  };
}
