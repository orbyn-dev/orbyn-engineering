import { useEffect, useMemo, useState } from "react";
import { readPreferences } from "../api";
import { useUi } from "../../../product/state/ui";
import { BotFace, getCrewSettings, getProjectCrewProfile, postThreadChannel, useCrewFlag, useCrewProfiles } from "../../crew";
import { rememberInitialThreadMode, toolbarEffort, toolbarModel, type ChannelRouteOutcome } from "../../thread";

const unavailable = "Chief of Staff is unavailable. Check your project’s Crew settings.";
const changed = "Chief of Staff settings changed. Review the updated draft and send again.";

export async function readChief(projectId: string, signal?: AbortSignal) {
  const profile = await getProjectCrewProfile(projectId, signal);
  if (profile.project_id !== projectId) throw new Error(unavailable);
  if (profile.state === "unconfigured") return null;
  const mode = profile.default_thread_mode ?? (await getCrewSettings(signal)).default_thread_mode;
  const bot = profile.roster.find((entry) => entry.id.toLowerCase() === "chief" && entry.enabled);
  if (profile.state !== "ready" || !bot?.provider.trim()) throw new Error(unavailable);
  return {
    mode, engine: bot.provider,
    model: /^(default|antigravity-default)?$/i.test(bot.model.trim()) ? null : bot.model.trim(),
    effort: bot.effort === "default" ? null : bot.effort,
  };
}

type Chief = Awaited<ReturnType<typeof readChief>>;
export type DraftCrewControls = ReturnType<typeof useDraftCrewControls>;

export function chiefSelectionLabel(provider: string, model?: string | null, effort?: string | null) {
  const name = toolbarModel(model || "Default");
  const qualified = name.toLowerCase().endsWith(` · ${provider.toLowerCase()}`);
  return [name, qualified ? null : provider, toolbarEffort(effort || "Default")].filter(Boolean).join(" · ");
}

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
  const [result, setResult] = useState<{ scope: typeof scope; signal: AbortSignal; chief: Chief; error?: string }>();
  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    if (crewEnabled) {
      void readChief(projectId, signal).then((chief) => {
        if (!signal.aborted) setResult({ scope, signal, chief });
      }).catch(() => {
        if (!signal.aborted) setResult({ scope, signal, chief: null, error: unavailable });
      });
    } else {
      setResult({ scope, signal, chief: null });
    }
    return () => controller.abort();
  }, [scope, projectId, crewEnabled]);

  const current = result?.scope === scope ? result : null;
  const chief = current?.chief ?? null;
  const mode = chief?.mode ?? "solo";
  const loading = crewEnabled && !current;
  const reason = loading ? "Checking Chief of Staff…" : current?.error ?? null;
  const preflightCheck = async (_text: string, _attachments: boolean) => {
    if (reason || !crewEnabled) return reason;
    if (!current || current.signal.aborted) return changed;
    try {
      const [fresh, preferences] = await Promise.all([
        readChief(projectId, current.signal),
        chief ? readPreferences(projectId, current.signal) : null,
      ]);
      if (current.signal.aborted) return changed;
      const disabled = preferences?.find(({ key }) => key === "disabled_engines")?.value;
      if (chief && (!Array.isArray(disabled) || disabled.includes(chief.engine))) throw new Error(unavailable);
      if (JSON.stringify(fresh) !== JSON.stringify(chief)) {
        setResult({ ...current, chief: fresh });
        return changed;
      }
      return null;
    } catch {
      if (!current.signal.aborted) setResult({ ...current, chief: null, error: unavailable });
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

  return {
    crewEnabled, chief, mode, loading,
    setupBlocked: !!reason, blockedMessage: reason ?? unavailable,
    modeToggle: (
      <span title="Chief of Staff" className="composer-chief">
        <BotFace role="chief_of_staff" size={28} label="Chief of Staff" state={busy ? "working" : loading ? "thinking" : current?.error ? "failed" : "idle"} />
      </span>
    ),
    setupBanner: reason ? <div role="status">{reason} {current?.error ? <button type="button" onClick={() => setAttempt((value) => value + 1)}>Retry</button> : null}</div> : null,
    isBlockedFor: (_text: string) => !!reason,
    preLaunchBlockReason: (_text: string, _attachments: boolean) => reason,
    preflightCheck,
    rememberForThread: (threadId: string) => {
      if (crewEnabled) rememberInitialThreadMode(threadId, mode);
    },
    routeChannelPost,
  };
}
