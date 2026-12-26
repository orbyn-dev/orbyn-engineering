import { useEffect, useMemo, useState } from "react";
import { ApiFailure } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { routeHref } from "../../../product/state/route";
import {
  CounterexamplesAction,
  FuturesAction,
  postThreadChannel,
  useCrewFlag,
  useCrewProfiles,
  type BotRole,
  type CrewThreadMode,
} from "../../crew";
import { verifySnapshotMode } from "../../snapshot";
import { isHistoricalRecord } from "./AskChief";
import { ThreadModeToggle } from "./mode/ThreadModeToggle";
import { SetupTeamBanner } from "./SetupTeamBanner";

export interface CrewMentionBot {
  id: string;
  name: string;
  role: BotRole;
  statusLabel: string;
}

export type ChannelRouteOutcome = "admit" | "blocked";

export const CREW_THREAD_MODES_STORAGE_KEY = "orbyn.crew.threadModes.v1";
const MAX_PERSISTED_THREAD_MODES = 200;

/** In-memory fallback used only when `window.localStorage` is unavailable. */
const memoryThreadModes = new Map<string, CrewThreadMode>();
const modeListeners = new Set<() => void>();

function notifyModeListeners(): void {
  for (const listener of modeListeners) listener();
}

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

export function getRememberedThreadMode(threadId: string): CrewThreadMode | null {
  return readPersistedThreadModes().get(threadId) ?? null;
}

export function subscribeThreadMode(listener: () => void): () => void {
  modeListeners.add(listener);
  return () => {
    modeListeners.delete(listener);
  };
}

export function rememberInitialThreadMode(
  threadId: string,
  mode: CrewThreadMode,
): void {
  const map = readPersistedThreadModes();
  map.delete(threadId);
  map.set(threadId, mode);
  writePersistedThreadModes(map);
  notifyModeListeners();
}

export function forgetInitialThreadMode(threadId: string): void {
  const map = readPersistedThreadModes();
  if (map.delete(threadId)) {
    writePersistedThreadModes(map);
    notifyModeListeners();
  }
}

export function clearInitialThreadModes(): void {
  memoryThreadModes.clear();
  try {
    window.localStorage.removeItem(CREW_THREAD_MODES_STORAGE_KEY);
  } catch {
    // Storage disabled.
  }
  notifyModeListeners();
}

export function useComposerCrew(
  thread: Thread,
  side: boolean,
  busy: boolean,
  setError: (message: string | null) => void,
) {
  const crewEnabled = useCrewFlag() && !side;
  const globalRoles = useCrewProfiles((state) => state.global.roles);
  const storedProfile = useCrewProfiles((state) => state.projects[thread.project_id]);
  const hydrateProject = useCrewProfiles((state) => state.hydrateProject);
  const applySetupGate = useCrewProfiles((state) => state.applySetupGate);
  const [, setModeVersion] = useState(0);
  useEffect(() => {
    const listener = () => setModeVersion((value) => value + 1);
    modeListeners.add(listener);
    return () => {
      modeListeners.delete(listener);
    };
  }, []);
  useEffect(() => {
    if (!crewEnabled || !thread.project_id) return;
    const abort = new AbortController();
    void hydrateProject(thread.project_id, abort.signal);
    return () => abort.abort();
  }, [crewEnabled, thread.project_id, hydrateProject]);

  const profileStatus = storedProfile?.status ?? "unconfigured";
  const defaultMode = useCrewProfiles((state) => state.global.defaultThreadMode);
  const teamReady = crewEnabled && profileStatus === "ready";
  const gated = profileStatus === "stale" || profileStatus === "proposed" || profileStatus === "probing";
  const rememberedMode = getRememberedThreadMode(thread.id);
  const defaultForProject: CrewThreadMode = profileStatus === "unconfigured"
    ? "solo"
    : (storedProfile?.defaultThreadMode ?? defaultMode);
  const rawMode = rememberedMode ?? defaultForProject;
  const mode: CrewThreadMode = teamReady ? rawMode : (rawMode === "solo" ? "solo" : (gated ? "team" : "solo"));
  const setMode = (next: CrewThreadMode) => {
    if (next === "team" && !teamReady) return;
    rememberInitialThreadMode(thread.id, next);
  };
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

  const crewControls = crewEnabled && thread.project_id && !thread.scratch && !thread.project_removed && !thread.lifecycle?.archived_at;
  const setupBanner = crewControls && gated && mode === "team" ? (
    <SetupTeamBanner projectId={thread.project_id} status={profileStatus} staleReasons={storedProfile?.staleReasons} />
  ) : crewControls && storedProfile && !busy && !teamReady ? (
    <a className="btn btn-quiet btn-small" href={routeHref({ name: "crew", tab: "setup", repo: thread.project_id })}
      onClick={() => setMode("solo")}>Team setup</a>
  ) : null;
  const modeToggle = crewControls ? (
    <ThreadModeToggle
      mode={mode}
      disabled={busy}
      teamDisabled={!teamReady}
      teamTitle={gated ? "Finish Crew setup for this project to use Team mode" : "Set up Crew for this project to use Team mode"}
      onChange={setMode}
    />
  ) : null;
  const crewActions = crewControls ? (
    <>
      <FuturesAction key={thread.id} projectId={thread.project_id} threadId={thread.id} menu />
      <CounterexamplesAction key={`counterexamples-${thread.id}`} projectId={thread.project_id} threadId={thread.id} menu />
    </>
  ) : null;

  // Posting changes the saved mode. Existing captures must check their audience without writing it.
  const routeChannelPost = async (text: string, capture?: { mode: CrewThreadMode; pinned: boolean }): Promise<ChannelRouteOutcome> => {
    if (isHistoricalRecord(thread)) return "blocked";
    if (side) return thread.lifecycle?.relation === "side_chat" ? "admit" : "blocked";
    if (!thread.project_id || thread.scratch) return "admit";
    try {
      if (capture && (crewEnabled || capture.pinned)) {
        if (capture.mode === "team" && !teamReady) {
          setError("Check Crew setup before sending this capture. Your draft is kept.");
          return "blocked";
        }
        await verifySnapshotMode(thread.project_id, thread.id, capture.mode, capture.pinned);
        return "admit";
      }
      if (!crewEnabled) return "admit";
      const decision = await postThreadChannel(thread.id, {
        project_id: thread.project_id, text, mode, run_solo_once: false, requires_new_test: false,
      });
      if (decision.target.kind === "cos_direct") return "admit";
      if (decision.target.kind === "setup_gate") {
        applySetupGate(thread.project_id, decision.stale_reasons);
        setError(decision.stale_reasons.join(" · ") || "Check Chief of Staff settings before sending.");
      } else {
        setError("The service did not confirm Chief of Staff routing. Your draft is kept.");
      }
    } catch (failure) {
      setError(failure instanceof ApiFailure ? failure.message : "Couldn’t reach Chief of Staff. Your draft is kept.");
    }
    return "blocked";
  };

  return { crewEnabled, mode, mentionBots, modeToggle, crewActions, teamReady,
    setupBanner, routeChannelPost };
}
